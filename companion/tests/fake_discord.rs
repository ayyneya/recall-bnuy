//! Discord's side of the socket, played by the test (Swift: FakeDiscord, and the tests of DiscordIPC in
//! DiscordPresenceTests: connection, reconnect, absent, rate, refusals).
#![cfg(unix)]

mod common;

use common::*;
use ow_presence::ipc::{encode, Config, DiscordIpc, CLOSE, FRAME, HANDSHAKE, PING, PONG};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Whether there is something to read (or the other side hung up) within the wait.
///
/// Not a read timeout on the socket: macOS refuses to set one (EINVAL) once the other side has closed, which is
/// just when these tests read what a stopped client sent last.
fn readable(socket: &impl AsRawFd, milliseconds: u64) -> bool {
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
fn wait(done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

struct FakeDiscord {
    listener: UnixListener,
    folder: Folder,
}

impl FakeDiscord {
    fn new() -> Self {
        let folder = Folder::new();
        let listener = UnixListener::bind(folder.0.join("discord-ipc-0")).unwrap();
        Self { listener, folder }
    }
    fn socket(&self) -> std::path::PathBuf {
        self.folder.0.join("discord-ipc-0")
    }
    /// The listener waits (it is never made non-blocking), so what it accepts waits too, on a Mac as elsewhere.
    fn accept(&self, wait: Duration) -> Option<Client> {
        if !readable(&self.listener, wait.as_millis() as u64) {
            return None;
        }
        self.listener
            .accept()
            .ok()
            .map(|(stream, _)| Client(stream))
    }
    /// A client that has said hello, not answered yet.
    fn greeted(&self) -> (Client, Value) {
        let mut client = self.accept(Duration::from_secs(5)).expect("no client");
        let (opcode, hello) = client.frame(5000).expect("no handshake");
        assert_eq!(opcode, HANDSHAKE);
        (client, hello)
    }
    /// Discord answers the opening with READY, and the client then sends its card.
    fn welcome(&self) -> (Client, Value) {
        let (mut client, hello) = self.greeted();
        client.ready(json!({"v": 1}));
        (client, hello)
    }
    /// Swift's tests' client: application 1234, a burst that never fills, a short wait between looks.
    fn client(&self, config: impl FnOnce(&mut Config)) -> DiscordIpc {
        let mut options = Config::new("1234".into(), vec![self.socket()]);
        options.pid = 4242;
        options.spacing = Duration::from_millis(50);
        options.burst = 100;
        options.retry = Duration::from_millis(300);
        config(&mut options);
        DiscordIpc::new(options, |note| eprintln!("{note}")).unwrap()
    }
}

struct Client(UnixStream);
impl Client {
    /// Exactly this many bytes; none when they don't come within the wait, or the client hung up.
    fn read(&mut self, count: usize, wait: u64) -> Option<Vec<u8>> {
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
    fn frame(&mut self, wait: u64) -> Option<(u32, Value)> {
        let head = self.read(8, wait)?;
        let opcode = u32::from_le_bytes(head[..4].try_into().unwrap());
        let length = u32::from_le_bytes(head[4..].try_into().unwrap());
        let body = self.read(length as usize, 5000).expect("a frame cut short");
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
    /// The card in a SET_ACTIVITY frame; null when the card is taken down.
    fn card(&mut self, wait: u64) -> Option<Value> {
        self.command(wait).map(|m| m["args"]["activity"].clone())
    }
    fn send(&mut self, opcode: u32, message: Value) {
        self.0.write_all(&encode(opcode, &message)).unwrap();
    }
    fn ready(&mut self, data: Value) {
        self.send(
            FRAME,
            json!({"cmd": "DISPATCH", "evt": "READY", "data": data}),
        );
    }
    fn refuse(&mut self, command: &Value) {
        self.send(
            FRAME,
            json!({"cmd": "SET_ACTIVITY", "evt": "ERROR", "nonce": command["nonce"],
                   "data": {"code": 4000, "message": "bad"}}),
        );
    }
    /// The client hung up within the wait, with nothing more said.
    fn closed_within(&mut self, milliseconds: u64) -> bool {
        readable(&self.0, milliseconds) && matches!(self.0.read(&mut [0u8; 1]), Ok(0))
    }
    fn closed(&mut self) -> bool {
        self.closed_within(5000)
    }
}

fn details(card: Option<Value>) -> Option<String> {
    card?["details"].as_str().map(String::from)
}
fn said(text: &str) -> Option<Value> {
    Some(json!({"details": text}))
}

/// The program, its log and Discord together.
#[test]
fn the_program_tells_discord() {
    let discord = FakeDiscord::new();
    let folder = &discord.folder;
    folder.add(&[(300, READY)]);
    // Where the program looks for Discord: the session's folder, and on a Mac the temporary one only.
    let mut program = Running(
        program(folder)
            .arg("--assume-running")
            .env("XDG_RUNTIME_DIR", &folder.0)
            .env("TMPDIR", &folder.0)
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

/// Swift: connection.
#[test]
fn says_hello_shows_the_card_and_hears_the_answers() {
    let discord = FakeDiscord::new();
    let ipc = discord.client(|c| c.spacing = Duration::from_millis(500));
    ipc.set(Some(json!({"type": 0, "details": "In Menus"})), false);
    let (mut client, hello) = discord.welcome();
    assert_eq!(hello, json!({"v": 1, "client_id": "1234"}));
    let first = client.command(5000).expect("no card");
    assert_eq!(first["args"]["pid"], 4242);
    assert_eq!(first["args"]["activity"]["details"], "In Menus");
    assert!(wait(|| ipc.connected()));
    assert!(!ipc.accepted());
    assert_eq!(ipc.last_answer().as_deref(), Some("ready"));
    // Discord answers each card: taken, or refused with an error.
    client.send(
        FRAME,
        json!({"cmd": "SET_ACTIVITY", "evt": null, "data": {}, "nonce": first["nonce"]}),
    );
    assert!(wait(|| ipc.accepted()));
    assert_eq!(ipc.last_answer().as_deref(), Some("accepted"));
    client.send(
        FRAME,
        json!({"cmd": "SET_ACTIVITY", "evt": "ERROR", "data": {"code": 4000, "message": "no"}, "nonce": "n"}),
    );
    assert!(wait(|| !ipc.accepted()));
    assert!(ipc.connected());
    // Discord's ping is answered, or it hangs up.
    client.send(PING, json!({"nonce": "x"}));
    assert_eq!(client.frame(5000), Some((PONG, json!({"nonce": "x"}))));
    // Updates faster than the spacing are one: the last.
    ipc.set(said("one"), false);
    ipc.set(said("two"), false);
    let asked = Instant::now();
    assert_eq!(details(client.card(5000)).as_deref(), Some("two"));
    assert!(asked.elapsed() > Duration::from_millis(50));
    // Taking the card down says so and closes.
    ipc.stop();
    assert_eq!(client.card(5000), Some(Value::Null));
    assert!(client.closed());
    assert!(!ipc.connected());
}

/// Swift: reconnect.
#[test]
fn reconnects_with_the_latest_card() {
    let discord = FakeDiscord::new();
    let ipc = discord.client(|c| c.spacing = Duration::from_millis(100));
    ipc.set(said("A"), false);
    let (mut first, _) = discord.welcome();
    assert_eq!(details(first.card(5000)).as_deref(), Some("A"));
    // Discord closes (it was restarted); what is wanted when it is back is the latest card.
    drop(first);
    ipc.set(said("B"), false);
    let (mut second, _) = discord.welcome();
    assert_eq!(details(second.card(5000)).as_deref(), Some("B"));
    ipc.stop();
    assert_eq!(second.card(5000), Some(Value::Null));
    assert!(second.closed());
}

/// Swift: absent.
#[test]
fn no_discord_is_looked_for_once_per_wait() {
    // No Discord open: nothing to talk to, and nothing goes wrong.
    let folder = Folder::new();
    let nowhere = folder.0.join("no-such-discord/discord-ipc-0");
    let mut options = Config::new("356875221078245376".into(), vec![nowhere]);
    options.spacing = Duration::from_millis(100);
    options.retry = Duration::from_millis(200);
    let ipc = DiscordIpc::new(options, |_| {}).unwrap();
    ipc.set(said("A"), false);
    std::thread::sleep(Duration::from_millis(500));
    assert!(!ipc.connected());
    // Many cards meanwhile (a whole evening's matches) still look for Discord once per wait, not once per card.
    for n in 0..20 {
        ipc.set(said(&n.to_string()), false);
    }
    let looked = ipc.attempts();
    assert!(looked >= 2, "it had looked {looked} times");
    std::thread::sleep(Duration::from_millis(1100));
    let more = ipc.attempts() - looked;
    assert!(more <= 7, "{more} looks in 1.1 s with a 0.2 s wait");
    assert!(more >= 2, "{more} looks in 1.1 s with a 0.2 s wait");
    ipc.stop();
    // Stopped, it looks no more.
    let looked = ipc.attempts();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(ipc.attempts(), looked);
    assert_eq!(ipc.last_answer(), None);
}

#[test]
fn waits_for_discord_to_open() {
    let mut discord = FakeDiscord::new();
    let socket = discord.socket();
    std::fs::remove_file(&socket).unwrap();
    let ipc = discord.client(|_| {});
    ipc.set(said("A"), false);
    std::thread::sleep(Duration::from_millis(400));
    discord.listener = UnixListener::bind(&socket).unwrap();
    let (mut client, _) = discord.welcome();
    assert_eq!(details(client.card(5000)).as_deref(), Some("A"));
    ipc.stop();
}

/// Swift: rate. Discord's five updates in twenty seconds, here three in one and a half: a burst goes at once (spaced
/// a little), the next waits for the window.
#[test]
fn keeps_to_discords_allowance() {
    let discord = FakeDiscord::new();
    let ipc = discord.client(|c| {
        c.burst = 3;
        c.window = Duration::from_millis(1500);
    });
    ipc.set(said("0"), false);
    let (mut client, _) = discord.welcome();
    assert_eq!(details(client.card(5000)).as_deref(), Some("0"));
    let start = Instant::now();
    for n in 1..=3 {
        ipc.set(said(&n.to_string()), false);
        std::thread::sleep(Duration::from_millis(150));
    }
    // The first of the burst went at the start; two more by 0.5 s; the next only once the window has passed it.
    assert_eq!(details(client.card(5000)).as_deref(), Some("1"));
    assert_eq!(details(client.card(5000)).as_deref(), Some("2"));
    assert!(start.elapsed() < Duration::from_millis(1400));
    assert_eq!(details(client.card(3000)).as_deref(), Some("3"));
    assert!(
        start.elapsed() > Duration::from_millis(1200),
        "the fourth update in a window waits for it"
    );
    assert_eq!(client.card(500), None);
    ipc.stop();
}

/// Swift: refusals. A card Discord refuses is sent again leaner (no buttons, party or pictures, then the timer
/// alone), until the next READY; a close for a listing Discord doesn't know stops asking until the next game.
/// Discord's last answer is kept for the support report.
#[test]
fn a_refused_card_goes_again_leaner() {
    let discord = FakeDiscord::new();
    let ipc = discord.client(|_| {});
    ipc.set(
        Some(
            json!({"type": 0, "details": "In Menus", "timestamps": {"start": 1},
                   "assets": {"small_image": "https://x/b.png"},
                   "buttons": [{"label": "Get Recall", "url": "https://github.com/x"}]}),
        ),
        false,
    );
    let (mut client, _) = discord.welcome();
    let full = client.command(5000).expect("no card");
    assert!(full["args"]["activity"]["buttons"].is_array());
    client.refuse(&full);
    let lean = client.command(5000).expect("no leaner card");
    assert_eq!(
        lean["args"]["activity"],
        json!({"type": 0, "details": "In Menus", "timestamps": {"start": 1}})
    );
    client.refuse(&lean);
    let bare = client.command(5000).expect("no bare card");
    assert_eq!(
        bare["args"]["activity"],
        json!({"type": 0, "timestamps": {"start": 1}})
    );
    assert_eq!(ipc.last_answer().as_deref(), Some("refused_4000"));
    // Taken at last, and the report says how lean.
    client.send(
        FRAME,
        json!({"cmd": "SET_ACTIVITY", "evt": null, "nonce": bare["nonce"]}),
    );
    assert!(wait(|| ipc.accepted()));
    assert_eq!(ipc.last_answer().as_deref(), Some("accepted_lean_2"));
    client.refuse(&bare);
    assert!(client.command(600).is_none(), "no fourth try");
    assert_eq!(ipc.last_answer().as_deref(), Some("refused_4000"));
    // Closed for a listing Discord doesn't know: no reconnecting until the next game.
    client.send(CLOSE, json!({"code": 4000, "message": "Invalid Client ID"}));
    assert!(client.closed());
    assert!(discord.accept(Duration::from_millis(800)).is_none());
    assert_eq!(ipc.last_answer().as_deref(), Some("closed_4000"));
    ipc.set(said("B"), false);
    assert!(discord.accept(Duration::from_millis(800)).is_none());
    ipc.stop();
    assert_eq!(
        ipc.last_answer().as_deref(),
        Some("closed_4000"),
        "the answer outlives stop()"
    );
    // The next game: asked again, with the whole card.
    ipc.set(said("C"), false);
    let (mut again, _) = discord.welcome();
    assert_eq!(details(again.card(5000)).as_deref(), Some("C"));
    ipc.stop();
}

/// A card refused without a code, and one that isn't the last sent: told for the report, not sent again.
#[test]
fn answers_for_the_report() {
    let discord = FakeDiscord::new();
    let ipc = discord.client(|_| {});
    ipc.set(said("A"), false);
    let (mut client, _) = discord.welcome();
    let first = client.command(5000).unwrap();
    client.send(
        FRAME,
        json!({"cmd": "SET_ACTIVITY", "evt": "ERROR", "nonce": "another", "data": {"message": "no"}}),
    );
    assert!(wait(
        || ipc.last_answer().as_deref() == Some("refused_unknown")
    ));
    assert!(client.command(400).is_none());
    // Other frames say nothing: a dispatch, something that isn't JSON, an opcode nobody knows.
    client.send(FRAME, json!({"cmd": "DISPATCH", "evt": "ACTIVITY_JOIN"}));
    client
        .0
        .write_all(&[1, 0, 0, 0, 3, 0, 0, 0, b'n', b'o', b'!'])
        .unwrap();
    client.send(9, json!({}));
    client.send(PING, json!(7));
    assert_eq!(client.frame(5000), Some((PONG, json!({}))));
    assert!(ipc.connected());
    // A card taken down with the connection kept: null, and nothing to send leaner when that is refused.
    ipc.set(None, false);
    let down = client.command(5000).unwrap();
    assert_eq!(down["args"]["activity"], Value::Null);
    assert_ne!(down["nonce"], first["nonce"]);
    client.refuse(&down);
    assert!(client.command(400).is_none());
    ipc.set(said("B"), false);
    assert_eq!(details(client.card(5000)).as_deref(), Some("B"));
    // A close without a code is told so, and the card is shown again once the wait is over.
    client.send(CLOSE, json!({"message": "bye"}));
    assert!(client.closed());
    assert_eq!(ipc.last_answer().as_deref(), Some("closed_unknown"));
    assert!(!ipc.connected());
    let (mut again, _) = discord.welcome();
    assert_eq!(details(again.card(5000)).as_deref(), Some("B"));
    ipc.stop();
}

/// Another Discord account than the profile's never gets the profile, not even the first card after READY (Swift:
/// otherAccount, as far as the connection goes).
#[test]
fn the_profile_never_goes_to_another_account() {
    let discord = FakeDiscord::new();
    let ipc = discord.client(|c| c.salt = "E621E1F8-C36C-495A-93FC-0C247A3E6E5F".into());
    let owner = ipc.scrambled("111111111111111111");
    assert_eq!(owner.len(), 24);
    assert_eq!(
        ipc.scrambled("123456789012345678"),
        "974721ed398b33d9bd2d9eb0"
    );
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (told, mine) = (seen.clone(), owner.clone());
    ipc.on_signed_in(move |account| told.lock().unwrap().push(account.map(String::from)));
    ipc.hold_back(move |account| account.is_some_and(|account| account != mine));
    let profile = Some(json!({"details": "pyxee"}));

    // Another account: the card with the profile waits for nobody; one without it goes.
    ipc.set(profile.clone(), true);
    let (mut other, _) = discord.greeted();
    other.ready(json!({"v": 1, "user": {"id": "222222222222222222"}}));
    assert_eq!(
        other.frame(600),
        None,
        "the profile went to another account"
    );
    assert_eq!(
        *seen.lock().unwrap(),
        [Some(ipc.scrambled("222222222222222222"))]
    );
    ipc.set(said("In Menus"), false);
    assert_eq!(details(other.card(5000)).as_deref(), Some("In Menus"));
    ipc.set(profile.clone(), true);
    assert_eq!(other.frame(400), None);
    // Discord restarted with the profile's own account: asked again, and now it goes.
    drop(other);
    let (mut own, _) = discord.greeted();
    own.ready(json!({"v": 1, "user": {"id": "111111111111111111"}}));
    assert_eq!(details(own.card(5000)).as_deref(), Some("pyxee"));
    assert_eq!(seen.lock().unwrap().last(), Some(&Some(owner)));
    // A READY that names nobody is told as nobody.
    own.send(CLOSE, json!({"code": 1000}));
    assert!(own.closed());
    let (mut nobody, _) = discord.welcome();
    assert_eq!(details(nobody.card(5000)).as_deref(), Some("pyxee"));
    assert_eq!(seen.lock().unwrap().len(), 3);
    assert_eq!(seen.lock().unwrap().last(), Some(&None));
    ipc.stop();
}

/// Asking too often (4002) waits ten times as long before looking again; something that isn't Discord is hung up on.
#[test]
fn waits_longer_when_told_it_asks_too_often() {
    let discord = FakeDiscord::new();
    let ipc = discord.client(|c| c.retry = Duration::from_millis(150));
    ipc.set(said("A"), false);
    let (mut client, _) = discord.welcome();
    assert_eq!(details(client.card(5000)).as_deref(), Some("A"));
    // A frame longer than any of Discord's: not Discord speaking.
    client.0.write_all(&[1, 0, 0, 0, 0, 0, 0, 0x7f]).unwrap();
    assert!(client.closed());
    let closed = Instant::now();
    let (mut client, _) = discord.welcome();
    assert!(closed.elapsed() >= Duration::from_millis(100));
    assert_eq!(details(client.card(5000)).as_deref(), Some("A"));
    client.send(CLOSE, json!({"code": 4002, "message": "slow down"}));
    assert!(client.closed());
    let closed = Instant::now();
    assert!(discord.accept(Duration::from_millis(900)).is_none());
    assert!(discord.accept(Duration::from_secs(5)).is_some());
    assert!(closed.elapsed() >= Duration::from_millis(1400));
    ipc.stop();
}

/// Discord answers the handshake with READY; one that does not within five seconds is not usable.
#[test]
fn a_discord_that_never_answers_is_left() {
    let discord = FakeDiscord::new();
    let ipc = discord.client(|_| {});
    ipc.set(said("A"), false);
    let (mut silent, _) = discord.greeted();
    let greeted = Instant::now();
    assert!(!silent.closed_within(4000), "left before five seconds");
    assert!(!ipc.connected());
    assert!(silent.closed_within(3000));
    assert!(greeted.elapsed() >= Duration::from_millis(4900));
    // And asked again after the wait, with the card.
    let (mut client, _) = discord.welcome();
    assert_eq!(details(client.card(5000)).as_deref(), Some("A"));
    assert!(wait(|| ipc.connected()));
    // Dropped without a stop, the card still comes down.
    drop(ipc);
    assert_eq!(client.card(5000), Some(Value::Null));
    assert!(client.closed());
}
