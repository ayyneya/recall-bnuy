//! Follows Overwatch.log (Swift: OverwatchLogTail): reads it once, then only what is added. Never writes in the
//! game's folders.
//!
//! Swift: macOS tells Recall when the file or its folder changes, and Recall keeps the file open. Here the log is
//! looked at when asked (once a second). A look that finds nothing new is one question to the file system (its size,
//! time and identity); the file is opened only when those changed, only for reading and only for that look, so
//! nothing is held open in the game's folder.

use crate::event::PresenceEvent;
use std::fs::{self, File, Metadata};
use std::io::{ErrorKind, Read, Result, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The log's first line has its time, so its first bytes tell one run's log from another's: a log started over that
/// has already grown past the last read, or a new file given the old one's number.
const HEAD: usize = 256;

pub struct LogTail {
    path: PathBuf,
    /// The file followed: its identity and first bytes. None until one is read.
    file: Option<(Identity, Vec<u8>)>,
    offset: u64,
    partial: Vec<u8>,
    /// What the file looked like from outside at the last look that read all of it: the same again, nothing is new.
    seen: Option<Seen>,
    /// What is read into, kept from one read to the next.
    chunk: Vec<u8>,
}

/// Which file, how long, and when last written.
type Seen = (Identity, u64, Option<SystemTime>);
const CHUNK: usize = 65_536;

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
            seen: None,
            chunk: Vec::new(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What was added since the last look. A log gone, replaced or started over gives a Reset first. A read that
    /// fails (the game has the file locked, say) goes on from the same place at the next look.
    pub fn poll(&mut self) -> Vec<PresenceEvent> {
        let mut events = Vec::new();
        let meta = match fs::metadata(&self.path) {
            Ok(meta) => meta,
            Err(error) => {
                // Swift: whatever keeps the file from being asked about ends the following. Here only its being
                // gone does: a file the game has locked for a moment is still the same log.
                if error.kind() == ErrorKind::NotFound && self.file.is_some() {
                    self.start_over(&mut events);
                }
                return events;
            }
        };
        let seen = (identity(&meta), meta.len(), meta.modified().ok());
        if self.seen == Some(seen) {
            return events;
        }
        self.seen = None;
        if let Ok(mut file) = File::open(&self.path) {
            // Remembered only when all of it was read; a file changed since it was asked about differs again at
            // the next look.
            if self.read(&mut file, &mut events).is_ok() {
                self.seen = Some(seen);
            }
        }
        events
    }

    fn start_over(&mut self, events: &mut Vec<PresenceEvent>) {
        self.file = None;
        self.seen = None;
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
        if meta.len() == self.offset {
            return Ok(());
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut chunk = std::mem::take(&mut self.chunk);
        chunk.resize(CHUNK, 0);
        let read = self.read_on(file, &mut chunk, events);
        self.chunk = chunk;
        read
    }

    /// From where the file stands to its end.
    fn read_on(
        &mut self,
        file: &mut File,
        chunk: &mut [u8],
        events: &mut Vec<PresenceEvent>,
    ) -> Result<()> {
        loop {
            let count = match file.read(chunk) {
                Ok(0) => return Ok(()),
                Ok(count) => count,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            self.offset += count as u64;
            self.partial.extend_from_slice(&chunk[..count]);
            // Each whole line, then the read part is dropped at once; the rest waits for its end.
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
    /// A line that says nothing of where the player is.
    fn other(second: i64) -> String {
        line("prism: Info: GPU 0", second).replace("[VoiceChat]", "[Engine]")
    }
    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("owp-{name}-{}", crate::random_id()))
    }
    fn kinds(events: Vec<PresenceEvent>) -> Vec<String> {
        events.iter().map(PresenceEvent::summary).collect()
    }
    fn append(path: &Path, bytes: &[u8]) {
        let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
        file.write_all(bytes).unwrap();
    }

    /// Swift: DiscordPresenceTests.tail, but for what only a watch that is started and stopped has (this one is
    /// looked at, or not).
    #[test]
    fn follows_appends_truncation_and_replacement() {
        let dir = folder("tail");
        let log = dir.join("Documents/Overwatch/Logs/Overwatch.log");
        let mut tail = LogTail::new(log.clone());
        // Not there yet (the game's first run), its folders neither, however much later they are made.
        assert!(tail.poll().is_empty());
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("Documents")).unwrap();
        assert!(tail.poll().is_empty());
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        assert!(tail.poll().is_empty());
        // Opened in the middle of a game: what is already there is read first.
        fs::write(&log, other(0) + &line(READY, 0) + &line(JOIN, 1)).unwrap();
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
        fs::write(&log, other(300) + &line(READY, 300) + &line(JOIN, 301)).unwrap();
        assert_eq!(
            kinds(tail.poll()),
            ["Reset", "VoiceReady", "Channel(Some(Team))"]
        );
        // Gone is one reset, however long.
        fs::remove_file(&log).unwrap();
        assert_eq!(kinds(tail.poll()), ["Reset"]);
        assert!(tail.poll().is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A look at a log that has the same size, time and identity as at the last one reads nothing: it asks the file
    /// system once and leaves the file alone.
    #[test]
    fn nothing_new_is_one_question() {
        let dir = folder("quiet");
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("Overwatch.log");
        let first = line(READY, 0) + &line(JOIN, 1);
        fs::write(&log, &first).unwrap();
        let mut tail = LogTail::new(log.clone());
        assert_eq!(kinds(tail.poll()).len(), 2);
        assert!(tail.seen.is_some());
        // Other words of the same length, written at the same time as far as the file system tells: not looked at.
        let written = fs::metadata(&log).unwrap().modified().unwrap();
        let second = line(READY, 5) + &line(LEAVE, 6);
        assert_eq!(first.len(), second.len());
        let file = fs::OpenOptions::new().write(true).open(&log).unwrap();
        (&file).write_all(second.as_bytes()).unwrap();
        file.set_modified(written).unwrap();
        drop(file);
        assert!(tail.poll().is_empty());
        // Once it differs it is read again, and found to be another run's.
        append(&log, line(JOIN, 7).as_bytes());
        assert_eq!(
            kinds(tail.poll()),
            [
                "Reset",
                "VoiceReady",
                "Channel(None)",
                "Channel(Some(Team))"
            ]
        );
        // A change that adds nothing (only its time moved) is read once, and says nothing.
        let file = fs::OpenOptions::new().write(true).open(&log).unwrap();
        file.set_modified(written + std::time::Duration::from_secs(60))
            .unwrap();
        drop(file);
        assert!(tail.seen.is_some());
        assert!(tail.poll().is_empty());
        assert!(tail.seen.is_some());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A file that can't be read keeps its place: nothing is lost, nothing is told twice.
    #[cfg(unix)]
    #[test]
    fn a_log_that_cannot_be_read_is_asked_again() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("locked");
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("Overwatch.log");
        fs::write(&log, line(READY, 0)).unwrap();
        let mut tail = LogTail::new(log.clone());
        assert_eq!(kinds(tail.poll()), ["VoiceReady"]);
        append(&log, line(JOIN, 1).as_bytes());
        fs::set_permissions(&log, fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads whatever the permissions say: nothing to try then.
        if File::open(&log).is_err() {
            assert!(tail.poll().is_empty());
            assert!(tail.seen.is_none());
        }
        fs::set_permissions(&log, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(kinds(tail.poll()), ["Channel(Some(Team))"]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
