//! Discord's side of the socket, played by the test (Swift: FakeDiscord).

use super::Folder;
use ow_presence::ipc::{encode, Config, DiscordIpc, FRAME, HANDSHAKE};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::{Duration, Instant};

/// Whether there is something to read (or the other side hung up) within the wait.
///
/// Not a read timeout on the socket: macOS refuses to set one (EINVAL) once the other side has closed, which is
/// just when these tests read what a stopped client sent last.
pub fn readable(socket: &impl AsRawFd, milliseconds: u64) -> bool {
    let end = Instant::now() + Duration::from_millis(milliseconds);
    loop {
        let left = end.saturating_duration_since(Instant::now()).as_millis() as libc::c_int;
        let mut poller = libc::pollfd {
            fd: socket.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        match unsafe { libc::poll(&mut poller, 1, left) } {
            found if found > 0 => return true,
            0 => return false,
            // A signal: asked again for what is left of the wait.
            _ if Instant::now() < end => {}
            _ => return false,
        }
    }
}

/// Waits for something that happens on another thread.
pub fn wait(done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

pub struct FakeDiscord {
    pub listener: UnixListener,
    pub folder: Folder,
}

impl FakeDiscord {
    pub fn new() -> Self {
        let folder = Folder::new();
        let listener = UnixListener::bind(folder.0.join("discord-ipc-0")).unwrap();
        Self { listener, folder }
    }
    pub fn socket(&self) -> std::path::PathBuf {
        self.folder.0.join("discord-ipc-0")
    }
    /// The listener waits (it is never made non-blocking), so what it accepts waits too, on a Mac as elsewhere.
    pub fn accept(&self, wait: Duration) -> Option<Client> {
        if !readable(&self.listener, wait.as_millis() as u64) {
            return None;
        }
        self.listener
            .accept()
            .ok()
            .map(|(stream, _)| Client(stream))
    }
    /// A client that has said hello, not answered yet.
    pub fn greeted(&self) -> (Client, Value) {
        let mut client = self.accept(Duration::from_secs(5)).expect("no client");
        let (opcode, hello) = client.frame(5000).expect("no handshake");
        assert_eq!(opcode, HANDSHAKE);
        (client, hello)
    }
    /// Discord answers the opening with READY, and the client then sends its card.
    pub fn welcome(&self) -> (Client, Value) {
        let (mut client, hello) = self.greeted();
        client.ready(json!({"v": 1}));
        (client, hello)
    }
    /// Swift's tests' client: application 1234, a burst that never fills, a short wait between looks.
    pub fn client(&self, config: impl FnOnce(&mut Config)) -> DiscordIpc {
        let mut options = Config::new("1234".into(), vec![self.socket()]);
        options.pid = 4242;
        options.spacing = Duration::from_millis(50);
        options.burst = 100;
        options.retry = Duration::from_millis(300);
        config(&mut options);
        DiscordIpc::new(options, |note| eprintln!("{note}")).unwrap()
    }
}

pub struct Client(pub UnixStream);
impl Client {
    /// Exactly this many bytes; none when they don't come within the wait, or the client hung up.
    pub fn read(&mut self, count: usize, wait: u64) -> Option<Vec<u8>> {
        let mut bytes = vec![0u8; count];
        let mut have = 0;
        while have < count {
            if !readable(&self.0, wait) {
                return None;
            }
            match self.0.read(&mut bytes[have..]) {
                Ok(0) | Err(_) => return None,
                Ok(more) => have += more,
            }
        }
        Some(bytes)
    }
    /// The next frame: its opcode, and its body, which must be exactly as long as it says and JSON.
    pub fn frame(&mut self, wait: u64) -> Option<(u32, Value)> {
        let head = self.read(8, wait)?;
        let opcode = u32::from_le_bytes(head[..4].try_into().unwrap());
        let length = u32::from_le_bytes(head[4..].try_into().unwrap());
        let body = self.read(length as usize, 5000).expect("a frame cut short");
        Some((opcode, serde_json::from_slice(&body).unwrap()))
    }
    /// The next SET_ACTIVITY, checked for its shape.
    pub fn command(&mut self, wait: u64) -> Option<Value> {
        let (opcode, message) = self.frame(wait)?;
        assert_eq!(opcode, FRAME);
        assert_eq!(message["cmd"], "SET_ACTIVITY");
        assert!(message["args"]["pid"].is_u64());
        assert!(message["args"].get("activity").is_some());
        assert_eq!(message["nonce"].as_str().unwrap().len(), 36);
        Some(message)
    }
    /// The card in a SET_ACTIVITY frame; null when the card is taken down.
    pub fn card(&mut self, wait: u64) -> Option<Value> {
        self.command(wait).map(|m| m["args"]["activity"].clone())
    }
    pub fn send(&mut self, opcode: u32, message: Value) {
        self.0.write_all(&encode(opcode, &message)).unwrap();
    }
    pub fn ready(&mut self, data: Value) {
        self.send(
            FRAME,
            json!({"cmd": "DISPATCH", "evt": "READY", "data": data}),
        );
    }
    pub fn refuse(&mut self, command: &Value) {
        self.send(
            FRAME,
            json!({"cmd": "SET_ACTIVITY", "evt": "ERROR", "nonce": command["nonce"],
                   "data": {"code": 4000, "message": "bad"}}),
        );
    }
    /// The client hung up within the wait, with nothing more said.
    pub fn closed_within(&mut self, milliseconds: u64) -> bool {
        readable(&self.0, milliseconds) && matches!(self.0.read(&mut [0u8; 1]), Ok(0))
    }
    pub fn closed(&mut self) -> bool {
        self.closed_within(5000)
    }
}

pub fn details(card: Option<Value>) -> Option<String> {
    card?["details"].as_str().map(String::from)
}
pub fn said(text: &str) -> Option<Value> {
    Some(json!({"details": text}))
}
