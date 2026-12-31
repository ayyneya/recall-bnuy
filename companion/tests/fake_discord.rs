//! Discord's side of the socket, played by the test (Swift: FakeDiscord).
#![cfg(unix)]

mod common;

use common::*;
use ow_presence::ipc::{encode, Config, DiscordIpc, CLOSE, FRAME, HANDSHAKE, PING, PONG};
use serde_json::{json, Value};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::{Duration, Instant};

struct FakeDiscord {
    listener: UnixListener,
    folder: Folder,
}

impl FakeDiscord {
    fn new() -> Self {
        let folder = Folder::new();
        let listener = UnixListener::bind(folder.0.join("discord-ipc-0")).unwrap();
        listener.set_nonblocking(true).unwrap();
        Self { listener, folder }
    }
    fn accept(&self, wait: Duration) -> Option<Client> {
        let end = Instant::now() + wait;
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    return Some(Client(stream));
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < end => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(_) => return None,
            }
        }
    }
    /// A client that has said hello and been told READY.
    fn welcome(&self) -> (Client, Value) {
        let mut client = self.accept(Duration::from_secs(5)).expect("no client");
        let (opcode, hello) = client.frame(5000).expect("no handshake");
        assert_eq!(opcode, HANDSHAKE);
        client.send(
            FRAME,
            json!({"cmd": "DISPATCH", "evt": "READY", "data": {"v": 1}}),
        );
        (client, hello)
    }
    fn client(&self, config: impl FnOnce(&mut Config)) -> DiscordIpc {
        let paths = vec![self.folder.0.join("discord-ipc-0")];
        let mut options = Config::new("1234".into(), paths);
        options.pid = 4242;
        options.spacing = Duration::from_millis(50);
        options.burst = 100;
        options.retry = Duration::from_millis(300);
        config(&mut options);
        DiscordIpc::new(options, |note| eprintln!("{note}"))
    }
}

struct Client(UnixStream);
impl Client {
    /// The next frame: its opcode, and its body, which must be exactly as long as it says and JSON.
    fn frame(&mut self, wait: u64) -> Option<(u32, Value)> {
        self.0
            .set_read_timeout(Some(Duration::from_millis(wait)))
            .unwrap();
        let mut head = [0u8; 8];
        self.0.read_exact(&mut head).ok()?;
        let opcode = u32::from_le_bytes(head[..4].try_into().unwrap());
        let length = u32::from_le_bytes(head[4..].try_into().unwrap());
        let mut body = vec![0u8; length as usize];
        self.0.read_exact(&mut body).unwrap();
        Some((opcode, serde_json::from_slice(&body).unwrap()))
    }
    /// The next SET_ACTIVITY, checked for its shape.
    fn command(&mut self, wait: u64) -> Option<Value> {
        let (opcode, message) = self.frame(wait)?;
        assert_eq!(opcode, FRAME);
        assert_eq!(message["cmd"], "SET_ACTIVITY");
        assert!(message["args"]["pid"].is_u64());
        assert!(message["args"].get("activity").is_some());
        assert_eq!(message["nonce"].as_str().unwrap().len(), 36);
        Some(message)
    }
    fn card(&mut self, wait: u64) -> Option<Value> {
        self.command(wait).map(|m| m["args"]["activity"].clone())
    }
    fn send(&mut self, opcode: u32, message: Value) {
        self.0.write_all(&encode(opcode, &message)).unwrap();
    }
    fn refuse(&mut self, command: &Value) {
        self.send(
            FRAME,
            json!({"cmd": "SET_ACTIVITY", "evt": "ERROR", "nonce": command["nonce"],
                   "data": {"code": 4000, "message": "bad"}}),
        );
    }
    fn closed(&mut self) -> bool {
        self.0
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        matches!(self.0.read(&mut [0u8; 1]), Ok(0))
    }
}

/// The program, its log and Discord together.
#[test]
fn the_program_tells_discord() {
    let discord = FakeDiscord::new();
    let folder = &discord.folder;
    folder.add(&[(300, READY)]);
    let mut program = Running(
        program(folder)
            .arg("--assume-running")
            .env("XDG_RUNTIME_DIR", &folder.0)
            .spawn()
            .unwrap(),
    );
    let (mut client, hello) = discord.welcome();
    assert_eq!(hello, json!({"v": 1, "client_id": "356875221078245376"}));
    let first = client.command(5000).unwrap();
    assert_eq!(first["args"]["pid"], program.0.id());
    let activity = &first["args"]["activity"];
    assert_eq!(activity["details"], "In Menus");
    assert_eq!(activity["type"], 0);
    assert!(activity["timestamps"]["start"].is_i64());

    folder.add(&[(30, TEAMMATE), (30, JOIN)]);
    let second = client.command(5000).unwrap();
    assert_eq!(second["args"]["activity"]["details"], "In a Match");
    assert_ne!(second["nonce"], first["nonce"]);
    folder.add(&[(0, LEAVE)]);
    assert_eq!(client.card(5000).unwrap()["details"], "In Menus");
    assert!(client.frame(1500).is_none(), "nothing new, nothing sent");

    assert!(program.interrupt());
    assert_eq!(client.card(5000), Some(Value::Null));
    assert!(client.closed());
}

#[test]
fn answers_pings_and_reconnects_with_the_latest_card() {
    let discord = FakeDiscord::new();
    let ipc = discord.client(|_| {});
    ipc.set(json!({"details": "A"}));
    let (mut first, hello) = discord.welcome();
    assert_eq!(hello["client_id"], "1234");
    assert_eq!(first.command(5000).unwrap()["args"]["pid"], 4242);
    first.send(PING, json!({"nonce": "x"}));
    assert_eq!(first.frame(5000), Some((PONG, json!({"nonce": "x"}))));
    drop(first);
    ipc.set(json!({"details": "B"}));
    let (mut second, _) = discord.welcome();
    assert_eq!(second.card(5000).unwrap()["details"], "B");
    ipc.stop();
    assert_eq!(second.card(5000), Some(Value::Null));
    assert!(second.closed());
}

#[test]
fn waits_for_discord_to_open() {
    let mut discord = FakeDiscord::new();
    let socket = discord.folder.0.join("discord-ipc-0");
    std::fs::remove_file(&socket).unwrap();
    let ipc = discord.client(|_| {});
    ipc.set(json!({"details": "A"}));
    std::thread::sleep(Duration::from_millis(400));
    discord.listener = UnixListener::bind(&socket).unwrap();
    discord.listener.set_nonblocking(true).unwrap();
    let (mut client, _) = discord.welcome();
    assert_eq!(client.card(5000).unwrap()["details"], "A");
    ipc.stop();
}

/// Discord's five updates in twenty seconds, here three in one and a half.
#[test]
fn keeps_to_discords_allowance() {
    let discord = FakeDiscord::new();
    let ipc = discord.client(|c| {
        c.burst = 3;
        c.window = Duration::from_millis(1500);
    });
    ipc.set(json!({"details": "0"}));
    let (mut client, _) = discord.welcome();
    assert_eq!(client.card(5000).unwrap()["details"], "0");
    let start = Instant::now();
    for n in 1..=5 {
        ipc.set(json!({"details": n.to_string()}));
        std::thread::sleep(Duration::from_millis(150));
    }
    assert_eq!(client.card(5000).unwrap()["details"], "1");
    assert_eq!(client.card(5000).unwrap()["details"], "2");
    assert_eq!(client.card(5000).unwrap()["details"], "5", "only the last");
    assert!(start.elapsed() > Duration::from_millis(1200));
    assert_eq!(client.card(500), None);
    ipc.stop();
}

#[test]
fn a_refused_card_goes_again_leaner() {
    let discord = FakeDiscord::new();
    let ipc = discord.client(|_| {});
    ipc.set(json!({"type": 0, "details": "In Menus", "timestamps": {"start": 1},
                   "assets": {"small_image": "https://x/b.png"}, "party": {"id": "ab", "size": [2, 5]}}));
    let (mut client, _) = discord.welcome();
    let full = client.command(5000).unwrap();
    assert!(full["args"]["activity"]["party"].is_object());
    client.refuse(&full);
    let lean = client.command(5000).unwrap();
    assert_eq!(
        lean["args"]["activity"],
        json!({"type": 0, "details": "In Menus", "timestamps": {"start": 1}})
    );
    client.refuse(&lean);
    let bare = client.command(5000).unwrap();
    assert_eq!(
        bare["args"]["activity"],
        json!({"type": 0, "timestamps": {"start": 1}})
    );
    client.refuse(&bare);
    assert!(client.command(700).is_none(), "no fourth try");
    // A listing Discord doesn't know: no reconnecting until the next game.
    client.send(CLOSE, json!({"code": 4000, "message": "Invalid Client ID"}));
    assert!(client.closed());
    ipc.set(json!({"details": "B"}));
    assert!(discord.accept(Duration::from_millis(800)).is_none());
    ipc.stop();
    ipc.set(json!({"details": "C"}));
    assert!(discord.accept(Duration::from_secs(5)).is_some());
}
