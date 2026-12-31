//! The presence with Discord's side played by the test (Swift: DiscordPresenceTests' spam, otherAccount and
//! endToEnd). Swift's presence has a queue and timers of its own; here the test is what drives it, as the app's
//! loop does: `tick` between looks at the socket.
#![cfg(unix)]

mod common;

use common::discord::*;
use common::*;
use ow_presence::career::history::CareerHistoryStore;
use ow_presence::career::model::{CareerCard, CareerIdentity};
use ow_presence::ipc::DiscordIpc;
use ow_presence::now_millis;
use ow_presence::presence::Presence;
use ow_presence::settings::PresenceLevel;
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const YOURSELF: &str = "#=[VC] MemberAdded 773141270 2e153316 0d4cbeb2@4a95b6d2 22f891df true";
const PARTY_JOIN: &str = "==[VC] Notified Lobby of Active channel NONE -> PARTY";
const PARTY_LEAVE: &str = "==[VC] Notified Lobby of Active channel PARTY -> NONE";

/// A presence on a Mac (the badge shows, as in Swift's tests), with a history in memory.
fn presence(ipc: DiscordIpc, level: PresenceLevel) -> Presence<DiscordIpc> {
    Presence::new(ipc, level, true, Arc::new(CareerHistoryStore::new(None)))
}

/// The next card Discord gets within the wait, the log read meanwhile as the app's loop reads it.
fn next(presence: &mut Presence<DiscordIpc>, client: &mut Client, wait: u64) -> Option<Value> {
    let end = Instant::now() + Duration::from_millis(wait);
    loop {
        presence.tick(now_millis());
        if readable(&client.0, 50) {
            return client.card(5000);
        }
        if Instant::now() >= end {
            return None;
        }
    }
}

/// A player pressing the Settings control over and over: Discord gets no more than its allowance, and what it
/// ends up showing is the last choice.
#[test]
fn spam() {
    let discord = FakeDiscord::new();
    let folder = &discord.folder;
    // Opened a minute and a half ago; the menus 26 seconds in.
    folder.add(&[(64, READY)]);
    let ipc = discord.client(|config| {
        config.burst = 3;
        config.window = Duration::from_millis(1500);
    });
    let mut presence = presence(ipc, PresenceLevel::Live);
    let now = now_millis();
    presence.begin(Some(folder.log()), Some(now - 90_000), now);
    let (mut client, _) = discord.welcome();
    assert_eq!(details(client.card(5000)).as_deref(), Some("In Menus"));
    let start = Instant::now();
    for press in 0..60 {
        let level = if press % 2 == 0 {
            PresenceLevel::Normal
        } else {
            PresenceLevel::Live
        };
        presence.update_level(level, now_millis());
    }
    // 60 changes; the last (press 59) is Live.
    let mut seen = Vec::new();
    while let Some(card) = client.card(2500) {
        seen.push(details(Some(card)));
        if start.elapsed() > Duration::from_secs(6) {
            break;
        }
    }
    assert!(seen.len() <= 3, "60 presses became {} updates", seen.len());
    let last = seen.last().cloned().flatten();
    assert_eq!(
        last.as_deref(),
        Some("In Menus"),
        "the last choice (Live) is what ends up shown: {seen:?}"
    );
    presence.end(now_millis());
}

/// Another Discord account than the profile's never gets the profile, not even the first card after READY.
#[test]
fn other_account() {
    for (signed_in, shows) in [("222222222222222222", false), ("111111111111111111", true)] {
        let discord = FakeDiscord::new();
        let mut presence = presence(discord.client(|_| {}), PresenceLevel::Full);
        let owner = presence.sink.scrambled("111111111111111111");
        presence.accounts().set_owner(Some(&owner));
        // As the app wires it: the connection asks at READY, and the app's loop hears of it after.
        let (told, signed) = mpsc::channel();
        let accounts = presence.accounts().clone();
        presence.sink.hold_back(move |account| {
            let other = accounts.holds_back(account);
            let _ = told.send(());
            other
        });
        // The BattleTag's name alone is the owner's too.
        let career = signed_in.starts_with('1').then(|| CareerCard {
            identity: Some(CareerIdentity {
                name: "pyxee".into(),
                title: None,
                endorsement: None,
                avatar: None,
                namecard: None,
            }),
            ..CareerCard::default()
        });
        let now = now_millis();
        presence.update_career(career, Some("pyxee"), now);
        presence.begin(None, Some(now), now);
        let (mut client, _) = discord.greeted();
        client.ready(json!({"v": 1, "user": {"id": signed_in}}));
        signed
            .recv_timeout(Duration::from_secs(5))
            .expect("asked at READY");
        presence.account_changed(now_millis());
        let first = client.card(5000).expect("a card");
        let words = first.to_string();
        assert_eq!(words.contains("pyxee"), shows, "{signed_in}: {words}");
        assert!(first["details"].is_string(), "{words}");
        presence.end(now_millis());
    }
}

#[test]
fn end_to_end() {
    let discord = FakeDiscord::new();
    let folder = &discord.folder;
    let opened = now_millis() - 90_000;
    folder.add(&[(90, "prism: Info: GPU 0")]);
    let ipc = discord.client(|config| config.spacing = Duration::from_millis(100));
    let mut presence = presence(ipc, PresenceLevel::Live);
    presence.begin(Some(folder.log()), Some(opened), now_millis());
    let (mut client, _) = discord.welcome();
    let mut next =
        |presence: &mut Presence<DiscordIpc>, wait: u64| next(presence, &mut client, wait);
    // Before the menus: the game and a timer, and the badge, with no claim about menus or a match.
    let card = next(&mut presence, 5000).unwrap();
    assert_eq!(card["details"], "In a Match");
    assert!(card["assets"].is_object());
    assert_eq!(card["timestamps"]["start"], opened / 1000);
    folder.add(&[(64, READY)]);
    assert_eq!(
        details(next(&mut presence, 5000)).as_deref(),
        Some("In Menus")
    );
    // A match that is backed out of while loading never shows.
    folder.add(&[(0, JOIN), (-2, LEAVE)]);
    let backed_out = next(&mut presence, 1200);
    assert_ne!(details(backed_out).as_deref(), Some("In a Match"));
    // One that holds is a match, timed from its start, and menus again after.
    let started = now_millis() - 30_000;
    folder.add(&[(30, TEAMMATE), (30, JOIN)]);
    let shown = next(&mut presence, 5000).unwrap();
    assert_eq!(shown["details"], "In a Match");
    // The log keeps milliseconds; the card the second.
    let start = shown["timestamps"]["start"].as_i64().unwrap();
    assert!(
        (start - started / 1000).abs() <= 1,
        "{start} is not {started}"
    );
    folder.add(&[(0, LEAVE)]);
    assert_eq!(
        details(next(&mut presence, 5000)).as_deref(),
        Some("In Menus")
    );
    // A group: the game keeps only the group's channel, so neither menus nor a match is claimed.
    folder.add(&[
        (0, "==[VC] Request join channel PARTY 773141270 2e153316"),
        (0, YOURSELF),
        (0, PARTY_JOIN),
    ]);
    let size = |card: &Option<Value>| card.as_ref().map(|card| card["party"]["size"].clone());
    // Nobody else in its voice yet: no group voice to tell, only that the game is on.
    let grouped = next(&mut presence, 5000);
    assert_eq!(size(&grouped), Some(Value::Null), "{grouped:?}");
    assert_eq!(details(grouped).as_deref(), Some("In a Match"));
    // A friend joins the group's voice chat, and leaves it (the lines as a real group's log has them).
    folder.add(&[(
        0,
        "#=[VC] MemberAdded 773141270 2e153316 844fe725@4a95b6d2 11b8077a false",
    )]);
    let grouped = next(&mut presence, 5000).unwrap();
    assert!(grouped.get("details").is_none(), "{grouped}");
    assert_eq!(grouped["state"], "In Group Voice");
    assert_eq!(grouped["party"]["size"], json!([2, 5]));
    folder.add(&[(
        0,
        "#=[VC] MemberRemoved 773141270 2e153316 844fe725@4a95b6d2 11b8077a 0",
    )]);
    let alone = next(&mut presence, 5000);
    assert_eq!(size(&alone), Some(Value::Null));
    assert_eq!(details(alone).as_deref(), Some("In a Match"));
    folder.add(&[(0, PARTY_LEAVE)]);
    assert_eq!(
        details(next(&mut presence, 5000)).as_deref(),
        Some("In Menus")
    );
    // Normal says nothing the game says; the badge stays.
    presence.update_level(PresenceLevel::Normal, now_millis());
    let card = next(&mut presence, 5000).unwrap();
    assert!(card.get("details").is_none() && card.get("state").is_none());
    assert!(card["assets"].is_object());
    presence.update_level(PresenceLevel::Live, now_millis());
    // The log is read again before anything is shown: the first card is the right one, with no empty one before
    // it.
    assert_eq!(
        details(next(&mut presence, 2000)).as_deref(),
        Some("In Menus"),
        "back at Live the log is read again from the start"
    );
    assert_eq!(next(&mut presence, 400), None, "and nothing else follows");
    // The game closing takes the card down.
    let run = presence.end(now_millis()).expect("a session");
    assert_eq!(run.start, opened / 1000 * 1000);
    assert_eq!(client.card(5000), Some(Value::Null));
    assert!(client.closed());
}
