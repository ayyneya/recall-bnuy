//! The program with nobody reading what it says: stderr (or stdout) is a pipe whose other end is gone, as after a
//! closed terminal or `2> >(head -n 1)`. A note that can't be written is lost, and nothing else changes.

mod common;

use common::*;
use std::process::Stdio;

/// The writing end of a pipe nobody reads: every write to it fails.
fn nobody_reads() -> Stdio {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    writer.into()
}

/// What can't be said changes no exit code (a panic's would be 101).
#[test]
fn a_command_ends_as_it_would() {
    let folder = Folder::new();
    let code = |args: &[&str], out: Stdio, err: Stdio| {
        let mut command = command(&folder);
        let status = command.args(args).stdout(out).stderr(err).status();
        status.unwrap().code()
    };
    // Not a command; a command that fails; help and the version with nobody to read them.
    assert_eq!(code(&["nonsense"], Stdio::null(), nobody_reads()), Some(2));
    let nope = ["card", "use", "nope"];
    assert_eq!(code(&nope, Stdio::null(), nobody_reads()), Some(1));
    assert_eq!(code(&["--help"], nobody_reads(), Stdio::null()), Some(0));
    assert_eq!(code(&["--version"], nobody_reads(), Stdio::null()), Some(0));
    assert_eq!(code(&["status"], nobody_reads(), nobody_reads()), Some(0));
}

#[cfg(unix)]
mod running {
    use super::*;
    use common::discord::FakeDiscord;
    use serde_json::Value;
    use std::io::{BufRead, BufReader};
    use std::sync::mpsc::{channel, Receiver};
    use std::time::Duration;

    fn cards(program: &mut Running) -> Receiver<Value> {
        let out = program.0.stdout.take().unwrap();
        let (send, cards) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if send.send(serde_json::from_str(&line).unwrap()).is_err() {
                    return;
                }
            }
        });
        cards
    }
    fn next(cards: &Receiver<Value>) -> Value {
        cards
            .recv_timeout(Duration::from_secs(10))
            .expect("no card printed")
    }

    /// The loop's own notes ("Overwatch is running", "the level changed") are written on the main thread: the
    /// program goes on, takes a change of the settings, and on Ctrl-C takes the card down and ends well.
    #[test]
    fn the_program_goes_on_and_ends_well() {
        let folder = Folder::new();
        folder.add(&[(300, READY)]);
        let mut program = program(&folder);
        program
            .args(["--dry-run", "--verbose", "--assume-running"])
            .stderr(nobody_reads());
        let mut program = Running(program.spawn().unwrap());
        let cards = cards(&mut program);
        assert_eq!(next(&cards)["details"], "In Menus");
        let changed = command(&folder).args(["level", "basic"]).output();
        assert!(changed.unwrap().status.success());
        let basic = next(&cards);
        assert_eq!(basic["details"], Value::Null, "{basic}");
        assert!(program.interrupt(), "ended by a panic, or not at all");
        assert_eq!(next(&cards), Value::Null, "Ctrl-C takes the card down");
    }

    /// "connected to Discord" is written on the connection's thread: it lives on, and the card is sent.
    #[test]
    fn discord_still_gets_the_card() {
        let discord = FakeDiscord::new();
        let folder = &discord.folder;
        folder.add(&[(300, READY)]);
        let mut program = program(folder);
        program
            .args(["--verbose", "--assume-running"])
            .env("XDG_RUNTIME_DIR", &folder.0)
            .env("TMPDIR", &folder.0)
            .stderr(nobody_reads());
        let mut program = Running(program.spawn().unwrap());
        let (mut client, _hello) = discord.welcome();
        let first = client.command(5000).expect("no card after READY");
        assert_eq!(first["args"]["activity"]["details"], "In Menus");
        folder.add(&[(30, TEAMMATE), (30, JOIN)]);
        assert_eq!(client.card(5000).unwrap()["details"], "In a Match");
        assert!(program.interrupt());
        assert_eq!(client.card(5000), Some(Value::Null));
    }
}
