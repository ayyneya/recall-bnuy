//! Follows Overwatch.log (Swift: OverwatchLogTail): reads it once, then only what is added. The Swift is told of
//! changes by the system; this looks when asked (once a second), opening the file only for reading and only for the
//! look, so nothing is held open in the game's folder.

use crate::event::PresenceEvent;
use std::fs::{File, Metadata};
use std::io::{ErrorKind, Read, Result, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The log's first line has its time, so its first bytes tell one run's log from another's: a log started over that
/// has already grown past the last read, or a new file given the old one's number.
const HEAD: usize = 256;

pub struct LogTail {
    path: PathBuf,
    /// The file followed: its identity and first bytes. None until one is read.
    file: Option<(Identity, Vec<u8>)>,
    offset: u64,
    partial: Vec<u8>,
}

#[cfg(unix)]
type Identity = (u64, u64);
#[cfg(unix)]
fn identity(meta: &Metadata) -> Identity {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}
/// Stable Rust doesn't tell the file's index on Windows; its creation time and first bytes do instead.
#[cfg(windows)]
type Identity = u64;
#[cfg(windows)]
fn identity(meta: &Metadata) -> Identity {
    use std::os::windows::fs::MetadataExt;
    meta.creation_time()
}

impl LogTail {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            file: None,
            offset: 0,
            partial: Vec::new(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What was added since the last look. A log gone, replaced or started over gives a Reset first. A read that
    /// fails (the game has the file locked, say) goes on from the same place at the next look.
    pub fn poll(&mut self) -> Vec<PresenceEvent> {
        let mut events = Vec::new();
        match File::open(&self.path) {
            Ok(mut file) => {
                let _ = self.read(&mut file, &mut events);
            }
            Err(error) if error.kind() == ErrorKind::NotFound && self.file.is_some() => {
                self.start_over(&mut events)
            }
            Err(_) => {}
        }
        events
    }

    fn start_over(&mut self, events: &mut Vec<PresenceEvent>) {
        self.file = None;
        self.offset = 0;
        self.partial.clear();
        events.push(PresenceEvent::Reset);
    }

    fn read(&mut self, file: &mut File, events: &mut Vec<PresenceEvent>) -> Result<()> {
        let meta = file.metadata()?;
        let id = identity(&meta);
        let mut head = Vec::with_capacity(HEAD);
        file.by_ref().take(HEAD as u64).read_to_end(&mut head)?;
        let same = match &self.file {
            None => true,
            Some((was, first)) => {
                *was == id && meta.len() >= self.offset && head.starts_with(first)
            }
        };
        if !same {
            self.start_over(events);
        }
        // Only what this look also reads below is remembered: the head is never ahead of the offset.
        self.file = Some((id, head));
        file.seek(SeekFrom::Start(self.offset))?;
        let mut chunk = vec![0u8; 65_536];
        loop {
            let count = match file.read(&mut chunk) {
                Ok(0) => return Ok(()),
                Ok(count) => count,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            self.offset += count as u64;
            self.partial.extend_from_slice(&chunk[..count]);
            // Each whole line; the rest waits for its end.
            let mut start = 0;
            while let Some(length) = self.partial[start..].iter().position(|b| *b == b'\n') {
                let line = String::from_utf8_lossy(&self.partial[start..start + length]);
                events.extend(PresenceEvent::parse(&line));
                start += length + 1;
            }
            self.partial.drain(..start);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::stamp;
    use std::fs;
    use std::io::Write;

    const READY: &str = "#=[VC] Auto-Join Enabled Flags 0000 -> 0005";
    const JOIN: &str = "==[VC] Notified Lobby of Active channel NONE -> TEAM";
    const LEAVE: &str = "==[VC] Notified Lobby of Active channel TEAM -> NONE";

    fn line(message: &str, second: i64) -> String {
        format!(
            "[1752] [ALW] [VoiceChat] [External(0)] [External()] [{}]: {message}\r\n",
            stamp(1_792_000_000_000 + second * 1000)
        )
    }
    fn kinds(events: Vec<PresenceEvent>) -> Vec<String> {
        events.iter().map(PresenceEvent::summary).collect()
    }
    fn append(path: &Path, bytes: &[u8]) {
        let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
        file.write_all(bytes).unwrap();
    }

    #[test]
    fn follows_appends_truncation_and_replacement() {
        let dir = std::env::temp_dir().join(format!("owp-tail-{}", crate::random_id()));
        let log = dir.join("Logs/Overwatch.log");
        let mut tail = LogTail::new(log.clone());
        // Not there yet, its folder neither.
        assert!(tail.poll().is_empty());
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        fs::write(&log, line(READY, 0) + &line(JOIN, 1)).unwrap();
        assert_eq!(kinds(tail.poll()), ["VoiceReady", "Channel(Some(Team))"]);
        assert!(tail.poll().is_empty());
        // A line is told only when it is whole, and bytes that aren't UTF-8 stop nothing.
        append(&log, b"\xff\xfe broken\r\n");
        append(&log, line(LEAVE, 2).trim_end().as_bytes());
        assert!(tail.poll().is_empty());
        append(&log, b"\r\n");
        assert_eq!(kinds(tail.poll()), ["Channel(None)"]);
        // Started over: shorter, same file.
        fs::write(&log, line(READY, 100)).unwrap();
        assert_eq!(kinds(tail.poll()), ["Reset", "VoiceReady"]);
        // Started over and already longer than what was read.
        fs::write(&log, line(READY, 200) + &line(JOIN, 201)).unwrap();
        assert_eq!(
            kinds(tail.poll()),
            ["Reset", "VoiceReady", "Channel(Some(Team))"]
        );
        // Another file in its place.
        fs::remove_file(&log).unwrap();
        fs::write(
            &log,
            line(READY, 300) + &line(JOIN, 301) + &line(LEAVE, 302),
        )
        .unwrap();
        assert_eq!(kinds(tail.poll())[..2], ["Reset", "VoiceReady"]);
        // Gone is one reset, however long.
        fs::remove_file(&log).unwrap();
        assert_eq!(kinds(tail.poll()), ["Reset"]);
        assert!(tail.poll().is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }
}
