//! Discord's local protocol (Swift: DiscordFrame, DiscordFrameReader, DiscordIPC), on a thread of its own.
//!
//! Not ported: the account check and salted account hash, which only guard the career profile (Full).

use crate::random_id;
use crate::transport::Conn;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

pub const HANDSHAKE: u32 = 0;
pub const FRAME: u32 = 1;
pub const CLOSE: u32 = 2;
pub const PING: u32 = 3;
pub const PONG: u32 = 4;

/// A 4-byte opcode and a 4-byte length (little-endian), then the JSON.
pub fn encode(opcode: u32, payload: &Value) -> Vec<u8> {
    let body = payload.to_string();
    let mut data = Vec::with_capacity(8 + body.len());
    data.extend(opcode.to_le_bytes());
    data.extend((body.len() as u32).to_le_bytes());
    data.extend(body.as_bytes());
    data
}

/// Cuts the bytes read into frames; a frame can arrive in pieces or several at once.
#[derive(Default)]
pub struct FrameReader {
    bytes: Vec<u8>,
}

/// Discord's frames are small; a longer one is not Discord speaking.
#[derive(Debug, PartialEq, Eq)]
pub struct NotDiscord;

impl FrameReader {
    const LONGEST: usize = 1 << 20;

    pub fn feed(&mut self, data: &[u8]) -> Result<Vec<(u32, Vec<u8>)>, NotDiscord> {
        self.bytes.extend_from_slice(data);
        let mut frames = Vec::new();
        while self.bytes.len() >= 8 {
            let word = |at: usize| {
                u32::from_le_bytes([
                    self.bytes[at],
                    self.bytes[at + 1],
                    self.bytes[at + 2],
                    self.bytes[at + 3],
                ])
            };
            let (opcode, length) = (word(0), word(4) as usize);
            if length > Self::LONGEST {
                return Err(NotDiscord);
            }
            if self.bytes.len() < 8 + length {
                break;
            }
            frames.push((opcode, self.bytes[8..8 + length].to_vec()));
            self.bytes.drain(..8 + length);
        }
        Ok(frames)
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub app_id: String,
    pub paths: Vec<PathBuf>,
    pub pid: u32,
    /// Discord takes five updates in twenty seconds: a burst within that, with a short gap so one event's changes are
    /// one update.
    pub spacing: Duration,
    pub burst: usize,
    pub window: Duration,
    /// The wait before looking again after Discord went away or didn't answer, and the most between looks when it
    /// isn't there at all (those start at a sixth of it; Recall always waits the whole).
    pub retry: Duration,
}

impl Config {
    pub fn new(app_id: String, paths: Vec<PathBuf>) -> Self {
        Self {
            app_id,
            paths,
            pid: std::process::id(),
            spacing: Duration::from_millis(500),
            burst: 5,
            window: Duration::from_secs(20),
            retry: Duration::from_secs(30),
        }
    }
}

enum Command {
    Set(Value),
    Stop(Sender<()>),
}

/// The connection: the first of the paths that answers, looked for while there's a card.
pub struct DiscordIpc {
    commands: Sender<Command>,
}

impl DiscordIpc {
    /// `note` is told what happens, on the connection's thread.
    pub fn new(config: Config, note: impl Fn(&str) + Send + 'static) -> Self {
        let (commands, inbox) = mpsc::channel();
        std::thread::spawn(move || Worker::new(config, Box::new(note)).run(inbox));
        Self { commands }
    }

    /// Shows the card; waits until Discord is there.
    pub fn set(&self, activity: Value) {
        let _ = self.commands.send(Command::Set(activity));
    }

    /// Takes the card down and closes. Nothing more is sent until set is called again.
    pub fn stop(&self) {
        let (done, wait) = mpsc::channel();
        if self.commands.send(Command::Stop(done)).is_ok() {
            // Longer than any write waits; a pipe that hangs is not waited for.
            let _ = wait.recv_timeout(Duration::from_secs(3));
        }
    }
}

/// How often a connection is looked at for bytes: while Discord hasn't answered the handshake, and after.
const LOOK_SOON: Duration = Duration::from_millis(50);
const LOOK: Duration = Duration::from_millis(500);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

struct Worker {
    config: Config,
    note: Box<dyn Fn(&str) + Send>,
    conn: Option<Conn>,
    reader: FrameReader,
    ready: bool,
    handshake_by: Option<Instant>,
    retry_at: Option<Instant>,
    /// Looks in a row that found no socket.
    misses: u32,
    /// What the card should be; none takes nothing up.
    wanted: Option<Value>,
    pending: bool,
    /// When the last window's updates went, oldest first.
    sent: VecDeque<Instant>,
    nonce: String,
    /// A refused card is sent again leaner until the next READY.
    lean: u8,
    /// Discord closed for a reason asking again won't change: nothing more until the next game.
    refused: bool,
}

impl Worker {
    fn new(config: Config, note: Box<dyn Fn(&str) + Send>) -> Self {
        Self {
            config,
            note,
            conn: None,
            reader: FrameReader::default(),
            ready: false,
            handshake_by: None,
            retry_at: None,
            misses: 0,
            wanted: None,
            pending: false,
            sent: VecDeque::new(),
            nonce: String::new(),
            lean: 0,
            refused: false,
        }
    }

    fn run(mut self, inbox: Receiver<Command>) {
        loop {
            let command = match self.wait(Instant::now()) {
                // Nothing to do until told.
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(wait) => inbox.recv_timeout(wait),
            };
            match command {
                Ok(Command::Set(activity)) => {
                    self.wanted = Some(activity);
                    self.pending = true;
                    if self.conn.is_none() && self.retry_at.is_none() && !self.refused {
                        self.connect();
                    }
                }
                Ok(Command::Stop(done)) => {
                    self.stop();
                    let _ = done.send(());
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return self.stop(),
            }
            self.read();
            let now = Instant::now();
            if self.handshake_by.is_some_and(|by| now >= by) {
                (self.note)("Discord did not answer the handshake");
                self.drop_and_retry(self.config.retry);
            }
            if self.retry_at.is_some_and(|at| now >= at) {
                self.connect();
            }
            self.flush();
        }
    }

    /// How long until there is something to do; none for as long as nothing is asked.
    fn wait(&self, now: Instant) -> Option<Duration> {
        let look = match (&self.conn, self.ready) {
            (None, _) => None,
            (Some(_), false) => Some(LOOK_SOON),
            (Some(_), true) => Some(LOOK),
        };
        let until = |at: Option<Instant>| at.map(|at| at.saturating_duration_since(now));
        let update = (self.ready && self.pending).then(|| self.update_wait(now));
        [look, until(self.retry_at), until(self.handshake_by), update]
            .into_iter()
            .flatten()
            .min()
    }

    /// How long Discord's allowance makes the next update wait.
    fn update_wait(&self, now: Instant) -> Duration {
        let Config {
            spacing,
            burst,
            window,
            ..
        } = self.config;
        let left = |sent: &Instant, span: Duration| span.saturating_sub(now - *sent);
        let gap = self
            .sent
            .back()
            .map_or(Duration::ZERO, |s| left(s, spacing));
        let full = self
            .sent
            .len()
            .checked_sub(burst)
            .and_then(|at| self.sent.get(at))
            .map_or(Duration::ZERO, |s| left(s, window));
        gap.max(full)
    }

    fn flush(&mut self) {
        if !self.ready || !self.pending {
            return;
        }
        let now = Instant::now();
        while self
            .sent
            .front()
            .is_some_and(|sent| now - *sent >= self.config.window)
        {
            self.sent.pop_front();
        }
        if !self.update_wait(now).is_zero() {
            return;
        }
        self.pending = false;
        self.sent.push_back(now);
        let activity = self.wanted.as_ref().map(|card| leaner(card, self.lean));
        if !self.send_activity(activity) {
            self.lost();
        }
    }

    fn send_activity(&mut self, activity: Option<Value>) -> bool {
        self.nonce = random_id();
        let command = json!({
            "cmd": "SET_ACTIVITY",
            "args": {"pid": self.config.pid, "activity": activity},
            "nonce": self.nonce,
        });
        self.send(FRAME, &command)
    }

    fn send(&mut self, opcode: u32, payload: &Value) -> bool {
        self.conn
            .as_mut()
            .is_some_and(|conn| conn.send(&encode(opcode, payload)).is_ok())
    }

    fn stop(&mut self) {
        if self.ready {
            self.send_activity(None);
        }
        self.disconnect();
        self.wanted = None;
        self.pending = false;
        self.refused = false;
        self.lean = 0;
        self.retry_at = None;
        self.misses = 0;
    }

    fn connect(&mut self) {
        self.retry_at = None;
        for path in self.config.paths.clone() {
            let Ok(conn) = Conn::open(&path) else {
                continue;
            };
            self.conn = Some(conn);
            self.reader = FrameReader::default();
            let hello = json!({"v": 1, "client_id": self.config.app_id});
            if self.send(HANDSHAKE, &hello) {
                // Discord answers with READY; one that doesn't within a few seconds is not usable.
                self.handshake_by = Some(Instant::now() + HANDSHAKE_TIMEOUT);
                self.misses = 0;
                return;
            }
            self.disconnect();
        }
        if self.misses == 0 {
            (self.note)("Discord is not running; looking again until it is");
        }
        self.misses += 1;
        // 5, 10, 20, then every 30 seconds.
        let wait = self.config.retry / 6 * (1 << (self.misses - 1).min(3));
        self.retry_at = Some(Instant::now() + wait.min(self.config.retry));
    }

    fn read(&mut self) {
        let mut buffer = [0u8; 4096];
        while let Some(conn) = self.conn.as_mut() {
            let count = match conn.read_ready(&mut buffer) {
                Ok(None) => return,
                Ok(Some(count)) if count > 0 => count,
                _ => return self.lost(),
            };
            let Ok(frames) = self.reader.feed(&buffer[..count]) else {
                return self.lost();
            };
            for (opcode, body) in frames {
                self.take(opcode, &body);
                if self.conn.is_none() {
                    return;
                }
            }
        }
    }

    fn take(&mut self, opcode: u32, body: &[u8]) {
        let message: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        match opcode {
            PING => {
                let answer = if message.is_null() {
                    json!({})
                } else {
                    message
                };
                self.send(PONG, &answer);
            }
            CLOSE => {
                let code = message["code"].as_i64();
                (self.note)(&format!(
                    "Discord closed the connection: {}",
                    describe(&message)
                ));
                // 4000 an unknown listing, 4004 and 4005 a version or encoding; 4002, asking too often, waits longer.
                if matches!(code, Some(4000 | 4004 | 4005)) {
                    self.refused = true;
                }
                let longer = if code == Some(4002) { 10 } else { 1 };
                self.drop_and_retry(self.config.retry * longer);
            }
            FRAME if message["evt"] == "READY" => {
                (self.note)("connected to Discord");
                self.handshake_by = None;
                self.ready = true;
                self.pending = true;
                self.lean = 0;
            }
            FRAME if message["cmd"] == "SET_ACTIVITY" => {
                if message["evt"] != "ERROR" {
                    (self.note)(match self.lean {
                        0 => "Discord took the card",
                        _ => "Discord took the leaner card",
                    });
                    return;
                }
                (self.note)(&format!(
                    "Discord refused the card: {}",
                    describe(&message["data"])
                ));
                // The card that was refused, sent again leaner (a card taken down needs nothing).
                if message["nonce"] == self.nonce.as_str() && self.wanted.is_some() && self.lean < 2
                {
                    self.lean += 1;
                    self.pending = true;
                }
            }
            _ => {}
        }
    }

    /// The connection broke.
    fn lost(&mut self) {
        (self.note)("lost the connection to Discord");
        self.drop_and_retry(self.config.retry);
    }

    fn drop_and_retry(&mut self, wait: Duration) {
        self.disconnect();
        if !self.refused && self.wanted.is_some() {
            self.pending = true;
            self.retry_at = Some(Instant::now() + wait);
        }
    }

    fn disconnect(&mut self) {
        self.conn = None;
        self.ready = false;
        self.handshake_by = None;
    }
}

/// Discord's code and words for an error.
fn describe(error: &Value) -> String {
    format!(
        "{} (code {})",
        error["message"].as_str().unwrap_or("no reason given"),
        error["code"]
    )
}

/// No buttons, party or pictures, then the timer alone, so it still shows "Playing Overwatch".
fn leaner(activity: &Value, step: u8) -> Value {
    let mut card = activity.clone();
    if let Some(fields) = card.as_object_mut() {
        fields.retain(|key, _| match step {
            0 => true,
            1 => !matches!(key.as_str(), "buttons" | "party" | "assets"),
            _ => matches!(key.as_str(), "type" | "timestamps"),
        });
    }
    card
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_in_pieces_and_together() {
        let body = json!({"cmd": "SET_ACTIVITY"});
        let one = encode(FRAME, &body);
        assert_eq!(one[..4], [1, 0, 0, 0]);
        assert_eq!(one[4..8], [one.len() as u8 - 8, 0, 0, 0]);
        let mut reader = FrameReader::default();
        let mut got = Vec::new();
        for byte in &one {
            got.extend(reader.feed(&[*byte]).unwrap());
        }
        assert_eq!(got, [(FRAME, body.to_string().into_bytes())]);
        let both = [encode(PING, &json!({"n": 1})), one].concat();
        let opcodes: Vec<u32> = reader.feed(&both).unwrap().iter().map(|f| f.0).collect();
        assert_eq!(opcodes, [PING, FRAME]);
        // Something that is not Discord speaking is cut off.
        assert_eq!(
            FrameReader::default().feed(&[1, 0, 0, 0, 0, 0, 0, 0x7f]),
            Err(NotDiscord)
        );
    }
}
