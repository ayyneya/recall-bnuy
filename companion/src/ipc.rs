//! Discord's local protocol (Swift: DiscordFrame, DiscordFrameReader, DiscordIPC): no account, no network. The
//! connection has a thread of its own, asleep unless there is a card to send, an answer to read or a wait to end.

use crate::random_id;
use crate::transport::{self, Conn, Sleeper, Waker};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const HANDSHAKE: u32 = 0;
pub const FRAME: u32 = 1;
pub const CLOSE: u32 = 2;
pub const PING: u32 = 3;
pub const PONG: u32 = 4;

/// A 4-byte opcode and a 4-byte length (little-endian), then the JSON.
/// Swift: none for what isn't JSON; a `Value` always is.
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

/// Discord's frames are small; a longer one is not Discord speaking (Swift: the reader's `broken`).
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
                self.bytes.clear();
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

/// A hash of the account's id with a salt only this computer has: it tells two accounts apart and nothing more.
/// Swift keeps the salt in its settings ("discordAccountSalt"), a UUID made the first time one is needed; here
/// whoever keeps the settings gives it (`Config::salt`).
pub fn scrambled(salt: &str, id: &str) -> String {
    use std::fmt::Write;
    let hash = Sha256::new().chain_update(salt).chain_update(id).finalize();
    hash[..12]
        .iter()
        .fold(String::with_capacity(24), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

/// A salt for `scrambled`, in the shape Swift's are (an upper-case UUID). Made once and kept.
pub fn new_salt() -> String {
    random_id().to_uppercase()
}

/// A refused card is sent again leaner until the next READY: no buttons, party or pictures, then the timer alone,
/// so it still shows "Playing Overwatch".
pub fn leaner(activity: &Value, step: u8) -> Value {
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
    /// The wait before looking again after Discord wasn't there, went away or didn't answer.
    pub retry: Duration,
    /// What the signed-in account's id is hashed with. One made here lasts as long as this value: to know an account
    /// again after a restart, give the one the settings keep.
    pub salt: String,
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
            salt: new_salt(),
        }
    }
}

/// Told the account signed in at each READY, scrambled; none when Discord didn't name one.
type SignedIn = Box<dyn Fn(Option<&str>) + Send>;
/// Asked at READY, before anything is sent: true when the account signed in isn't the profile's.
type HoldsBack = Box<dyn Fn(Option<&str>) -> bool + Send>;

enum Command {
    Set(Option<Value>, bool),
    SignedIn(SignedIn),
    HoldsBack(HoldsBack),
    /// Answered once everything asked before it is done.
    Settle(Sender<()>),
    Stop(Sender<()>),
}

/// What other threads may ask about the connection.
#[derive(Default)]
struct Status {
    connected: AtomicBool,
    accepted: AtomicBool,
    attempts: AtomicUsize,
    answer: Mutex<Option<String>>,
}

/// The connection to Discord on this computer, safe from any thread: the first of the paths that answers, tried
/// every half minute while there's a card.
pub struct DiscordIpc {
    // In this order: the commands close before the thread is woken for the last time.
    commands: Sender<Command>,
    waker: Waker,
    status: Arc<Status>,
    salt: String,
}

impl DiscordIpc {
    /// `note` is told what happens, in words for the person running the program, on the connection's thread.
    /// Swift: nothing to fail there; here the thread and its waker may not be had (out of descriptors).
    pub fn new(config: Config, note: impl Fn(&str) + Send + 'static) -> std::io::Result<Self> {
        let (commands, inbox) = mpsc::channel();
        let (waker, sleeper) = transport::sleeper()?;
        let status = Arc::new(Status::default());
        let salt = config.salt.clone();
        let worker = Worker::new(config, Box::new(note), status.clone());
        std::thread::Builder::new()
            .name("discord-ipc".into())
            .spawn(move || {
                crate::quiet::thread();
                worker.run(inbox, sleeper)
            })?;
        Ok(Self {
            commands,
            waker,
            status,
            salt,
        })
    }

    fn tell(&self, command: Command) -> bool {
        let sent = self.commands.send(command).is_ok();
        self.waker.wake();
        sent
    }

    /// Shows the card, or takes it down with none; waits until Discord is there. `profile`: the card shows the
    /// profile, so it never goes to another Discord account.
    pub fn set(&self, activity: Option<Value>, profile: bool) {
        self.tell(Command::Set(activity, profile));
    }

    /// Takes the card down and closes. Nothing more is sent until set is called again.
    pub fn stop(&self) {
        let (done, wait) = mpsc::channel();
        if self.tell(Command::Stop(done)) {
            // Longer than any write waits; a pipe that hangs is not waited for.
            let _ = wait.recv_timeout(Duration::from_secs(3));
        }
    }

    /// The Discord account signed in, as READY names it, scrambled: never the account itself. Told on the
    /// connection's thread, at each READY from then on.
    pub fn on_signed_in(&self, told: impl Fn(Option<&str>) + Send + 'static) {
        self.tell(Command::SignedIn(Box::new(told)));
    }

    /// Asked at READY, on the connection's thread, before anything is sent: true when the account signed in isn't the
    /// profile's. A card with the profile is then not sent on that connection.
    pub fn hold_back(&self, asked: impl Fn(Option<&str>) -> bool + Send + 'static) {
        self.tell(Command::HoldsBack(Box::new(asked)));
    }

    /// An account's id as `on_signed_in` and `hold_back` hear it.
    pub fn scrambled(&self, id: &str) -> String {
        scrambled(&self.salt, id)
    }

    /// Whether Discord has answered, for the support report.
    pub fn connected(&self) -> bool {
        self.status.connected.load(Ordering::Relaxed)
    }

    /// Whether Discord took the last card sent (it answers each one, with an error when it refuses it).
    pub fn accepted(&self) -> bool {
        self.status.accepted.load(Ordering::Relaxed)
    }

    /// Discord's last answer, for the support report (never the card's text): it outlives stop().
    pub fn last_answer(&self) -> Option<String> {
        self.status.answer.lock().ok()?.clone()
    }

    /// How many times the sockets were looked for, once everything asked so far is done: for the tests.
    pub fn attempts(&self) -> usize {
        let (done, wait) = mpsc::channel();
        if self.tell(Command::Settle(done)) {
            let _ = wait.recv_timeout(Duration::from_secs(3));
        }
        self.status.attempts.load(Ordering::Relaxed)
    }
}

/// Where the connection has to be looked at for bytes (`transport::LOOKED_AT`), how often: while Discord hasn't
/// answered the handshake, and after.
const LOOK_SOON: Duration = Duration::from_millis(50);
const LOOK: Duration = Duration::from_millis(500);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

struct Worker {
    config: Config,
    note: Box<dyn Fn(&str) + Send>,
    status: Arc<Status>,
    signed_in: Option<SignedIn>,
    holds_back: Option<HoldsBack>,
    conn: Option<Conn>,
    reader: FrameReader,
    ready: bool,
    /// A card was asked for and not taken down with stop().
    active: bool,
    handshake_by: Option<Instant>,
    /// A retry is waiting: one at a time.
    retry_at: Option<Instant>,
    /// The last look found no socket: said once, not at every look.
    absent: bool,
    /// What the card should be; none takes it down.
    wanted: Option<Value>,
    wanted_profile: bool,
    /// The account signed in isn't the profile's: no card with the profile goes on this connection.
    withheld: bool,
    pending: bool,
    /// When the last window's updates went, oldest first, on a clock the computer's time can't move.
    sent: VecDeque<Instant>,
    sent_nonce: Option<String>,
    /// How lean the card goes: a refused one is sent again leaner until the next READY.
    lean: u8,
    /// Discord closed for a reason asking again won't change (an unknown listing, version or encoding): nothing more
    /// until the next game.
    refused: bool,
}

impl Worker {
    fn new(config: Config, note: Box<dyn Fn(&str) + Send>, status: Arc<Status>) -> Self {
        Self {
            config,
            note,
            status,
            signed_in: None,
            holds_back: None,
            conn: None,
            reader: FrameReader::default(),
            ready: false,
            active: false,
            handshake_by: None,
            retry_at: None,
            absent: false,
            wanted: None,
            wanted_profile: false,
            withheld: false,
            pending: false,
            sent: VecDeque::new(),
            sent_nonce: None,
            lean: 0,
            refused: false,
        }
    }

    fn run(mut self, inbox: Receiver<Command>, mut sleeper: Sleeper) {
        loop {
            loop {
                match inbox.try_recv() {
                    Ok(command) => self.obey(command),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return self.stop(),
                }
            }
            self.read();
            let now = Instant::now();
            // Discord answers the handshake with READY; one that does not within a few seconds is not usable.
            if self.handshake_by.is_some_and(|by| now >= by) {
                (self.note)("Discord did not answer the handshake");
                self.disconnect();
                self.schedule_retry(false);
            }
            if self.retry_at.is_some_and(|at| now >= at) {
                self.retry_at = None;
                if self.active && self.conn.is_none() {
                    self.pending = true;
                    self.connect();
                }
            }
            self.flush();
            if !sleeper.sleep(self.conn.as_ref(), self.wait(Instant::now())) {
                return self.stop();
            }
        }
    }

    fn obey(&mut self, command: Command) {
        match command {
            Command::Set(activity, profile) => {
                self.wanted = activity;
                self.wanted_profile = profile;
                self.pending = true;
                self.active = true;
                if self.ready {
                    self.flush();
                } else if self.conn.is_none() && !self.refused {
                    self.connect();
                }
            }
            Command::SignedIn(told) => self.signed_in = Some(told),
            Command::HoldsBack(asked) => self.holds_back = Some(asked),
            Command::Settle(done) => {
                let _ = done.send(());
            }
            Command::Stop(done) => {
                self.stop();
                let _ = done.send(());
            }
        }
    }

    /// How long until there is something to do without being told; none when nothing is.
    fn wait(&self, now: Instant) -> Option<Duration> {
        let look = match (&self.conn, self.ready) {
            (Some(_), false) if transport::LOOKED_AT => Some(LOOK_SOON),
            (Some(_), true) if transport::LOOKED_AT => Some(LOOK),
            _ => None,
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
        if self.withheld && self.wanted_profile {
            self.pending = false;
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
        let nonce = random_id();
        let command = json!({
            "cmd": "SET_ACTIVITY",
            "args": {"pid": self.config.pid, "activity": activity},
            "nonce": nonce,
        });
        self.sent_nonce = Some(nonce);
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
        self.active = false;
        self.pending = false;
        self.wanted = None;
        self.refused = false;
        self.lean = 0;
        self.disconnect();
        // Swift: a retry already waiting stays, and does nothing unless a card is wanted again by then. Without it
        // the thread sleeps until told.
        self.retry_at = None;
        self.absent = false;
    }

    fn connect(&mut self) {
        if !self.active || self.conn.is_some() {
            return;
        }
        self.status.attempts.fetch_add(1, Ordering::Relaxed);
        // A path with nothing at it is left out before a socket is made for it (Unix; `transport::Asked`).
        let mut asked = transport::Asked::default();
        for at in 0..self.config.paths.len() {
            if !asked.worth(&self.config.paths, at) {
                continue;
            }
            let Ok(conn) = Conn::open(&self.config.paths[at]) else {
                continue;
            };
            self.conn = Some(conn);
            self.reader = FrameReader::default();
            self.ready = false;
            let hello = json!({"v": 1, "client_id": self.config.app_id});
            if self.send(HANDSHAKE, &hello) {
                self.handshake_by = Some(Instant::now() + HANDSHAKE_TIMEOUT);
                self.absent = false;
                return;
            }
            self.disconnect();
        }
        if !self.absent {
            (self.note)("Discord is not running; looking again until it is");
        }
        self.absent = true;
        self.schedule_retry(false);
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
            // Discord's ping is answered, or it hangs up.
            PING => {
                let answer = if message.is_object() || message.is_array() {
                    message
                } else {
                    json!({})
                };
                self.send(PONG, &answer);
            }
            CLOSE => {
                let code = message["code"].as_i64();
                self.answered(format!("closed_{}", number(code)));
                (self.note)(&format!(
                    "Discord closed the connection: {}",
                    describe(&message)
                ));
                // 4000 an unknown listing, 4004 and 4005 a version or encoding; 4002, asking too often, waits longer.
                if matches!(code, Some(4000 | 4004 | 4005)) {
                    self.refused = true;
                }
                self.disconnect();
                self.schedule_retry(code == Some(4002));
            }
            FRAME if message["evt"] == "READY" => self.welcomed(&message),
            FRAME if message["cmd"] == "SET_ACTIVITY" => self.answer(&message),
            _ => {}
        }
    }

    /// READY: Discord is there, and says whose it is.
    fn welcomed(&mut self, message: &Value) {
        (self.note)("connected to Discord");
        self.handshake_by = None;
        self.ready = true;
        self.pending = true;
        self.lean = 0;
        let account = message["data"]["user"]["id"]
            .as_str()
            .map(|id| scrambled(&self.config.salt, id));
        // The answer first, so whoever sees the connection sees its answer too.
        self.answered("ready".into());
        self.status.connected.store(true, Ordering::Relaxed);
        if let Some(told) = &self.signed_in {
            told(account.as_deref());
        }
        // Another account than the profile's never gets a card with the profile, whenever it was built.
        self.withheld = self
            .holds_back
            .as_ref()
            .is_some_and(|asked| asked(account.as_deref()));
        self.flush();
    }

    /// Discord answers each card: taken, or refused with an error.
    fn answer(&mut self, message: &Value) {
        let taken = message["evt"] != "ERROR";
        if taken {
            self.answered(match self.lean {
                0 => "accepted".into(),
                lean => format!("accepted_lean_{lean}"),
            });
            self.status.accepted.store(true, Ordering::Relaxed);
            (self.note)(match self.lean {
                0 => "Discord took the card",
                _ => "Discord took the leaner card",
            });
            return;
        }
        self.answered(format!(
            "refused_{}",
            number(message["data"]["code"].as_i64())
        ));
        self.status.accepted.store(false, Ordering::Relaxed);
        (self.note)(&format!(
            "Discord refused the card: {}",
            describe(&message["data"])
        ));
        // The card that was refused, sent again leaner (a card taken down needs nothing).
        if message["nonce"].as_str() == self.sent_nonce.as_deref()
            && self.wanted.is_some()
            && self.lean < 2
        {
            self.lean += 1;
            self.pending = true;
            self.flush();
        }
    }

    fn answered(&self, text: String) {
        if let Ok(mut answer) = self.status.answer.lock() {
            *answer = Some(text);
        }
    }

    /// The connection broke.
    fn lost(&mut self) {
        (self.note)("lost the connection to Discord");
        self.disconnect();
        self.schedule_retry(false);
    }

    fn disconnect(&mut self) {
        self.status.connected.store(false, Ordering::Relaxed);
        self.status.accepted.store(false, Ordering::Relaxed);
        self.ready = false;
        self.handshake_by = None;
        // Closed last: whoever sees it close sees the rest already so.
        self.conn = None;
    }

    fn schedule_retry(&mut self, longer: bool) {
        if !self.active || self.retry_at.is_some() || self.refused {
            return;
        }
        let wait = self.config.retry * if longer { 10 } else { 1 };
        self.retry_at = Some(Instant::now() + wait);
    }
}

/// A code for the support report.
fn number(code: Option<i64>) -> String {
    code.map_or_else(|| "unknown".into(), |code| code.to_string())
}

/// Discord's code and words for an error.
fn describe(error: &Value) -> String {
    format!(
        "{} (code {})",
        error["message"].as_str().unwrap_or("no reason given"),
        error["code"]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Swift: DiscordPresenceTests.frames.
    #[test]
    fn frames_in_pieces_and_together() {
        let body = json!({"cmd": "SET_ACTIVITY"});
        let one = encode(FRAME, &body);
        // 4-byte opcode, 4-byte length, both little-endian, then the JSON.
        assert_eq!(one[..4], [1, 0, 0, 0]);
        assert_eq!(one[4..8], [one.len() as u8 - 8, 0, 0, 0]);
        let mut reader = FrameReader::default();
        // A frame in pieces, then two frames in one read.
        let mut got = Vec::new();
        for byte in &one {
            got.extend(reader.feed(&[*byte]).unwrap());
        }
        assert_eq!(got, [(FRAME, body.to_string().into_bytes())]);
        let both = [encode(PING, &json!({"n": 1})), one].concat();
        let opcodes: Vec<u32> = reader.feed(&both).unwrap().iter().map(|f| f.0).collect();
        assert_eq!(opcodes, [PING, FRAME]);
        // Something that is not Discord speaking is cut off.
        let mut bad = FrameReader::default();
        assert_eq!(bad.feed(&[1, 0, 0, 0, 0, 0, 0, 0x7f]), Err(NotDiscord));
        assert_eq!(bad.feed(&[]), Ok(vec![]));
    }

    /// The account READY names comes out scrambled, the same each time, never the id itself.
    #[test]
    fn an_account_is_scrambled() {
        let salt = new_salt();
        assert_eq!(salt.len(), 36);
        assert_eq!(salt, salt.to_uppercase());
        assert_ne!(salt, new_salt());
        let account = scrambled(&salt, "123456789012345678");
        assert_eq!(account, scrambled(&salt, "123456789012345678"));
        assert_ne!(account, scrambled(&salt, "123456789012345679"));
        assert_ne!(account, scrambled(&new_salt(), "123456789012345678"));
        assert!(!account.contains("123456789"));
        assert_eq!(account.len(), 24);
        // As Swift has it: SHA-256 of the salt then the id, its first twelve bytes in hex.
        assert_eq!(
            scrambled("E621E1F8-C36C-495A-93FC-0C247A3E6E5F", "123456789012345678"),
            "974721ed398b33d9bd2d9eb0"
        );
        assert_eq!(scrambled("", "abc"), "ba7816bf8f01cfea414140de");
    }

    /// Discord is found past folders that aren't there and sockets that aren't there, which are asked about and
    /// not connected to (`transport::Asked`), and past one that nobody listens on any more.
    #[cfg(unix)]
    #[test]
    fn discord_is_found_past_what_is_not_there() {
        use std::io::Read;
        use std::os::unix::net::UnixListener;
        // Short: a socket's path has little room on a Mac.
        let folder = std::env::temp_dir().join(format!("owp-{}", &random_id()[..8]));
        std::fs::create_dir_all(folder.join("there")).unwrap();
        let socket = |inside: &str, n: usize| folder.join(inside).join(format!("discord-ipc-{n}"));
        let mut paths: Vec<PathBuf> = (0..10).map(|n| socket("not-there", n)).collect();
        paths.extend((0..10).map(|n| socket("there", n)));
        drop(UnixListener::bind(socket("there", 3)).unwrap());
        let discord = UnixListener::bind(socket("there", 7)).unwrap();
        discord.set_nonblocking(true).unwrap();

        let mut config = Config::new("1234".into(), paths);
        config.retry = Duration::from_millis(100);
        let ipc = DiscordIpc::new(config, |_| {}).unwrap();
        ipc.set(Some(json!({"type": 0, "details": "In Menus"})), false);
        let end = Instant::now() + Duration::from_secs(10);
        let mut client = loop {
            match discord.accept() {
                Ok((client, _)) => break client,
                Err(_) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
                Err(error) => panic!("nobody came: {error}"),
            }
        };
        client.set_nonblocking(false).unwrap();
        let mut head = [0u8; 8];
        client.read_exact(&mut head).unwrap();
        let mut hello = vec![0u8; u32::from_le_bytes(head[4..].try_into().unwrap()) as usize];
        client.read_exact(&mut hello).unwrap();
        assert_eq!(head[..4], HANDSHAKE.to_le_bytes());
        let hello: Value = serde_json::from_slice(&hello).unwrap();
        assert_eq!(hello, json!({"v": 1, "client_id": "1234"}));
        // At the first look.
        assert_eq!(ipc.attempts(), 1);
        drop(ipc);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Safe from any thread.
    #[test]
    fn the_connection_is_anyones_to_use() {
        fn shared<T: Send + Sync>() {}
        shared::<DiscordIpc>();
    }

    #[test]
    fn leaner_and_leaner() {
        let card = json!({"type": 0, "details": "In Menus", "state": "x", "timestamps": {"start": 1},
                          "assets": {"small_image": "https://x/b.png"}, "party": {"id": "ab", "size": [2, 5]},
                          "buttons": [{"label": "Profile", "url": "https://x"}]});
        assert_eq!(leaner(&card, 0), card);
        assert_eq!(
            leaner(&card, 1),
            json!({"type": 0, "details": "In Menus", "state": "x", "timestamps": {"start": 1}})
        );
        for step in [2, 3] {
            assert_eq!(
                leaner(&card, step),
                json!({"type": 0, "timestamps": {"start": 1}})
            );
        }
        assert_eq!(leaner(&Value::Null, 2), Value::Null);
    }
}
