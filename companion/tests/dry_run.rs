//! The program itself, printing its cards: a synthetic log goes menus, match, menus.
#![cfg(unix)]

mod common;

use common::*;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::process::ChildStdout;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

/// The cards printed, one at a time. What was printed is repeated in the test's own output.
fn cards(out: ChildStdout) -> Receiver<Value> {
    let (send, cards) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            println!("{line}");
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

#[test]
fn menus_match_menus() {
    let folder = Folder::new();
    folder.add(&[(300, READY)]);
    let mut program = Running(
        program(&folder)
            .args(["--dry-run", "--verbose", "--assume-running"])
            .spawn()
            .unwrap(),
    );
    let cards = cards(program.0.stdout.take().unwrap());
    let menu = next(&cards);
    assert_eq!(menu["details"], "In Menus");

    let joined = ow_presence::now_millis() / 1000 - 30;
    folder.add(&[(30, TEAMMATE), (30, JOIN)]);
    let matched = next(&cards);
    assert_eq!(matched["details"], "In a Match");
    let start = matched["timestamps"]["start"].as_i64().unwrap();
    assert!((start - joined).abs() <= 1, "timed from the join");

    folder.add(&[(0, LEAVE)]);
    assert_eq!(next(&cards), menu, "the game's own timer again");

    assert!(program.interrupt());
    assert_eq!(next(&cards), Value::Null, "Ctrl-C takes the card down");
    assert!(cards.recv_timeout(Duration::from_secs(5)).is_err());
}

/// Without --assume-running: a stand-in process named Overwatch.exe opens and closes. Its lines count, an earlier
/// run's don't.
#[cfg(target_os = "linux")]
#[test]
fn follows_the_process() {
    let folder = Folder::new();
    folder.add(&[(600, READY), (500, TEAMMATE), (500, JOIN)]);
    let mut program = Running(program(&folder).arg("--dry-run").spawn().unwrap());
    let cards = cards(program.0.stdout.take().unwrap());
    assert!(
        cards.recv_timeout(Duration::from_secs(1)).is_err(),
        "no game, no card"
    );

    use std::os::unix::process::CommandExt;
    let opened = ow_presence::now_millis() / 1000;
    let mut game = Running(
        std::process::Command::new("sleep")
            .arg0(r"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe")
            .arg("60")
            .spawn()
            .unwrap(),
    );
    let first = next(&cards);
    assert_eq!(first["details"], "In a Match", "nothing known yet");
    let start = first["timestamps"]["start"].as_i64().unwrap();
    assert!((start - opened).abs() <= 2, "{start} is not {opened}");
    folder.add(&[(0, READY)]);
    assert_eq!(next(&cards)["details"], "In Menus");
    game.0.kill().unwrap();
    assert_eq!(next(&cards), Value::Null, "the game closing takes it down");
    drop(game);
    assert!(program.interrupt());
}
