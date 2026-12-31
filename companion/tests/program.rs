//! The program as a process, with its own files in a folder of the test's (OW_PRESENCE_HOME): the commands, and the
//! program itself at Full and Custom, turned off and on, its settings changed on disk while it runs, and a second
//! instance. (Live is in dry_run.rs, and against the fake Discord in fake_discord.rs.)

mod common;

use common::*;
use ow_presence::career::history::CareerHistoryStore;
use ow_presence::cli;
use ow_presence::settings::{PresenceLevel, Settings};
use ow_presence::tracker::PlayedRun;
use serde_json::Value;

const TAG: &str = "pyxee#11248";

/// What a command said, and whether it went well.
struct Said {
    ok: bool,
    code: Option<i32>,
    out: String,
    problem: String,
}

/// One command, run to its end.
fn say_at(folder: &Folder, args: &[&str]) -> Said {
    let done = command(folder)
        .args(args)
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap();
    Said {
        ok: done.status.success(),
        code: done.status.code(),
        out: String::from_utf8(done.stdout).unwrap(),
        problem: String::from_utf8(done.stderr).unwrap(),
    }
}

/// A command that goes well: what it printed.
fn say(folder: &Folder, args: &[&str]) -> String {
    let said = say_at(folder, args);
    assert!(said.ok, "{args:?}: {}", said.problem);
    said.out
}

fn settings(folder: &Folder) -> Settings {
    Settings::load(folder.home().join("settings.json"))
}

/// The commands, each a run of the program that returns at once.
#[test]
fn the_commands() {
    let folder = Folder::new();
    assert_eq!(say(&folder, &["--help"]), cli::USAGE);
    let version = format!("ow-presence {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(say(&folder, &["--version"]), version);
    assert!(!folder.home().exists(), "telling keeps nothing");

    assert_eq!(say(&folder, &["level", "full"]), "Level: full.\n");
    assert_eq!(settings(&folder).level(), PresenceLevel::Full);
    assert_eq!(say(&folder, &["off"]), "The card is off.\n");
    assert!(!settings(&folder).power());
    assert_eq!(say(&folder, &["on"]), "The card is on.\n");
    // The settings file reads plainly, under Recall's own keys.
    let kept = std::fs::read_to_string(folder.home().join("settings.json")).unwrap();
    let kept: Value = serde_json::from_str(&kept).unwrap();
    assert_eq!(kept["discordPresenceLevel"], "full");
    assert_eq!(kept["discordPresence"], true);

    // The BattleTag is kept, and never said back.
    let said = say_at(&folder, &["tag", TAG]);
    assert!(said.ok && !said.out.contains("pyxee") && !said.problem.contains("pyxee"));
    assert_eq!(settings(&folder).battle_tag(), TAG);
    let bad = say_at(&folder, &["tag", "pyxee"]);
    assert_eq!((bad.ok, bad.code), (false, Some(1)));
    assert!(bad.problem.contains("Name#1234") && !bad.problem.contains("pyxee"));
    assert_eq!(settings(&folder).battle_tag(), TAG);

    // The cards.
    assert_eq!(say(&folder, &["card", "list"]).lines().count(), 6);
    let code = say(&folder, &["card", "code", "main"]);
    let added = say(&folder, &["card", "add", code.trim()]);
    assert!(
        added.starts_with("Added \u{201c}Main 2\u{201d}."),
        "{added}"
    );
    let used = say(&folder, &["card", "use", "main", "2"]);
    assert!(
        used.starts_with("Now using \u{201c}Main 2\u{201d}."),
        "{used}"
    );
    let list = say(&folder, &["card", "list"]);
    assert!(list.starts_with("* (yours)    Main 2\n"), "{list}");
    let gone = say(&folder, &["card", "remove", "Main 2"]);
    assert_eq!(gone, "Removed. Now using \u{201c}Default\u{201d}.\n");
    assert!(!say_at(&folder, &["card", "use", "nope"]).ok);

    // The log, and what is found.
    let log = folder.log();
    folder.add(&[(10, READY)]);
    say(&folder, &["log", &log.to_string_lossy()]);
    assert_eq!(settings(&folder).log_path(), Some(log.clone()));
    let status = say(&folder, &["status"]);
    for line in [
        "Level:       full",
        "Card:        on",
        "BattleTag:   set",
        "Running:     no",
    ] {
        assert!(status.contains(line), "{line}: {status}");
    }
    assert!(status.contains("Log:         Chosen log: "), "{status}");
    assert!(!status.contains("pyxee") && !status.contains("11248"));
    let places = say(&folder, &["where"]);
    assert!(places.starts_with("* [there]  Chosen log: "), "{places}");
    say(&folder, &["log", "--auto"]);
    assert_eq!(settings(&folder).log_path(), None);
    assert!(say_at(&folder, &["where"]).ok);

    // The sessions as a spreadsheet, and forgetting them.
    let history = CareerHistoryStore::new(Some(folder.home().join(CareerHistoryStore::FILE)));
    let played = PlayedRun {
        start: 1_800_000_000_000,
        end: 1_800_003_600_000,
        matches: Some(4),
        slept: None,
    };
    history.update(|history| history.ran(played, 1_800_003_600_000));
    drop(history);
    let file = folder.0.join("sessions.csv");
    let said = say(&folder, &["export", &file.to_string_lossy()]);
    assert_eq!(said, format!("Sessions written to {}\n", file.display()));
    assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 2);
    let unsure = say_at(&folder, &["erase"]);
    assert!(!unsure.ok && unsure.problem.contains("--yes"));
    assert!(folder.home().join(CareerHistoryStore::FILE).is_file());
    assert_eq!(say(&folder, &["erase", "--yes"]), "Erased.\n");
    assert!(!folder.home().join(CareerHistoryStore::FILE).exists());
    assert_eq!(settings(&folder).battle_tag(), TAG);
    assert_eq!(
        say(&folder, &["erase", "--everything", "--yes"]),
        "Everything is forgotten.\n"
    );
    assert!(!folder.home().exists());

    // What isn't a command says so, with the exit code of a misuse; --home is OW_PRESENCE_HOME.
    let bad = say_at(&folder, &["nope"]);
    assert_eq!(bad.code, Some(2));
    assert!(bad.problem.contains("not a command") && bad.problem.contains("--help"));
    let other = folder.0.join("other");
    say(
        &folder,
        &["--home", &other.to_string_lossy(), "level", "basic"],
    );
    assert!(other.join("settings.json").is_file() && !folder.home().exists());
}

#[cfg(unix)]
mod running {
    use super::*;
    use ow_presence::career::profile::{CareerProfile, Status};
    use ow_presence::design::code;
    use ow_presence::design::template::{CardArt, CardPicture, DiscordCardDesign};
    use ow_presence::http::{FetchError, Response};
    use ow_presence::now_millis;
    use serde_json::json;
    use std::io::{BufRead, BufReader};
    use std::path::Path;
    use std::process::ChildStdout;
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::mpsc::{self, Receiver};
    use std::sync::Arc;
    use std::time::Duration;

    const CAREER_PAGE: &str = "https://overwatch.blizzard.com/en-us/career/pyxee-11248/";

    /// The cards printed, one at a time. What was printed is repeated in the test's own output.
    fn cards(out: ChildStdout) -> Receiver<Value> {
        let (send, cards) = mpsc::channel();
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

    fn buttons(card: &Value) -> Vec<(String, String)> {
        let pair = |button: &Value| {
            let text = |key: &str| button[key].as_str().unwrap_or_default().to_string();
            (text("label"), text("url"))
        };
        let all = card["buttons"].as_array();
        all.map(|all| all.iter().map(pair).collect())
            .unwrap_or_default()
    }

    /// OverFast's answers for one player, shaped like its own: the profile before a session, then after it (three
    /// more Competitive games, two won, and a tier up).
    fn overfast(
        after: Arc<AtomicI64>,
        updated: i64,
    ) -> impl Fn(&str, Duration) -> Result<Response, FetchError> {
        let category = |name: &str, values: &[(&str, i64)]| {
            let stats: Vec<Value> = values
                .iter()
                .map(|(key, value)| json!({"key": key, "label": key, "value": value}))
                .collect();
            json!({"category": name, "stats": stats})
        };
        let career = move |played: i64, won: i64, hero: &str| {
            let game = [
                ("games_played", played),
                ("games_won", won),
                ("games_lost", played - won),
                ("time_played", played * 600),
            ];
            let combat = [
                ("eliminations", played * 10),
                ("deaths", played * 3),
                ("hero_damage_done", 0),
                ("damage_done", 0),
            ];
            let mut stats = json!({"all-heroes": [
                category("game", &game), category("combat", &combat),
                category("assists", &[("healing_done", played * 1000)]), category("best", &[]),
            ]});
            let own = [("time_played", played * 600), ("games_played", played)];
            stats[hero] = json!([category("game", &own)]);
            json!({"career_stats": stats, "heroes_comparisons": {}})
        };
        move |url: &str, _: Duration| {
            let later = after.load(Ordering::SeqCst) != 0;
            let body = if url.ends_with("/players/pyxee-11248/summary") {
                let tier = if later { 1 } else { 2 };
                let rank = |division: &str, tier: i64, role: &str| {
                    json!({"division": division, "tier": tier,
                           "rank_icon": format!("https://static.playoverwatch.com/rank/{division}.png"),
                           "role_icon": format!("https://x/{role}.svg")})
                };
                // A season with no known start, so none is known to have followed it.
                json!({
                    "username": "pyxee", "avatar": "https://x/avatar.png", "namecard": null, "title": null,
                    "endorsement": {"level": 4, "frame": "https://x/4.svg"},
                    "competitive": {"pc": {"season": 99, "tank": rank("emerald", tier, "tank"), "damage": null,
                                           "support": null, "open": rank("gold", 2, "open")}, "console": null},
                    "last_updated_at": if later { updated } else { updated - 86_400 },
                })
            } else if url.ends_with("/players/pyxee-11248") {
                let competitive = if later {
                    career(23, 12, "reinhardt")
                } else {
                    career(20, 10, "reinhardt")
                };
                let quickplay = career(10, 5, "juno");
                json!({"summary": {}, "stats": {"pc": {"competitive": competitive, "quickplay": quickplay},
                                                "console": null}})
            } else if url.ends_with("/heroes") {
                json!([
                    {"key": "reinhardt", "name": "Reinhardt", "portrait": "https://x/rein.png", "role": "tank"},
                    {"key": "juno", "name": "Juno", "portrait": "https://x/juno.png", "role": "support"},
                ])
            } else {
                return Err(FetchError::NoAnswer("not this test's".into()));
            };
            Ok(Response::new(200, serde_json::to_vec(&body).unwrap()))
        }
    }

    /// Writes the files an evening leaves: a profile looked up three hours ago, a session of three matches since,
    /// and the look that told it five minutes ago. Made by the library itself, with OverFast played by the test.
    fn an_evening(home: &Path, now: i64) {
        let hour = 3_600_000;
        let (clock, after) = (
            Arc::new(AtomicI64::new(now - 3 * hour)),
            Arc::new(AtomicI64::new(0)),
        );
        let history = Arc::new(CareerHistoryStore::new(Some(
            home.join(CareerHistoryStore::FILE),
        )));
        let time = clock.clone();
        let profile = CareerProfile::with_clock(
            Some("https://overfast.test"),
            Some(home.join(CareerProfile::FILE)),
            history.clone(),
            Arc::new(overfast(after.clone(), (now - hour) / 1000)),
            Arc::new(move || time.load(Ordering::SeqCst)),
        )
        .unwrap();
        let look = || {
            let (done, wait) = mpsc::channel();
            profile.look_up(TAG, move |status, card| {
                let _ = done.send((status, card));
            });
            wait.recv_timeout(Duration::from_secs(30))
                .expect("the look's answer")
        };
        let (status, _) = look();
        assert!(matches!(status, Status::Found(Some(_))), "{status:?}");
        profile.session_ended(PlayedRun {
            start: now - 2 * hour,
            end: now - hour,
            matches: Some(3),
            slept: None,
        });
        clock.store(now - 300_000, Ordering::SeqCst);
        after.store(1, Ordering::SeqCst);
        let (_, card) = look();
        let last = card.unwrap().last.expect("the session is told");
        assert!(last.promoted);
        // Everything asked is done, and written, before the files are used.
        let (done, wait) = mpsc::channel();
        profile.kept(TAG, move |_, _, _| {
            let _ = done.send(());
        });
        wait.recv_timeout(Duration::from_secs(30)).unwrap();
        assert_eq!(history.current().runs.len(), 1);
    }

    /// A time zone in which it is early afternoon now: the card's words for a session ("today", "tonight", "last
    /// night") don't depend on when the test runs.
    fn afternoon(now: i64) -> String {
        let hour = (now / 3_600_000).rem_euclid(24);
        // "Etc/GMT-3" is three hours ahead of UTC.
        match 13 - hour {
            0 => "Etc/GMT".to_string(),
            ahead if ahead > 0 => format!("Etc/GMT-{ahead}"),
            behind => format!("Etc/GMT+{}", -behind),
        }
    }

    /// Full, with a BattleTag and what an evening left in the files: the name, the rank and the button as Swift's
    /// Default card shows them (DiscordCardTests.defaultCard), with nothing asked of anyone.
    #[test]
    fn full_shows_the_kept_profile() {
        let folder = Folder::new();
        let now = now_millis();
        std::fs::create_dir_all(folder.home()).unwrap();
        an_evening(&folder.home(), now);
        let mut kept = settings(&folder);
        kept.set_level(PresenceLevel::Full);
        kept.set_battle_tag(TAG);
        // Should anything be asked after all, it stays on this computer, where nobody answers.
        kept.set_value("overFastServer", Some(json!("http://127.0.0.1:9")));
        kept.save().unwrap();
        folder.add(&[(300, READY)]);
        let mut program = Running(
            program(&folder)
                .args(["--dry-run", "--assume-running"])
                .env("TZ", afternoon(now))
                .spawn()
                .unwrap(),
        );
        let cards = cards(program.0.stdout.take().unwrap());
        // The game's own card first, then the profile on it once it is read.
        let mut card = next(&cards);
        if card["details"] == "In Menus" {
            card = next(&cards);
        }
        assert_eq!(card["details"], "pyxee · In Menus");
        // Something just happened: the rank moved in today's session.
        assert_eq!(card["state"], "Tank ↑ Emerald 1");
        assert_eq!(
            card["assets"]["large_image"],
            "https://static.playoverwatch.com/rank/emerald.png"
        );
        assert_eq!(card["assets"]["large_text"], "Tank: Emerald 1");
        // No launcher to name (the log was named by hand): the Career Profile button alone, and the Mac badge
        // only on a Mac, with no launcher's name in its words.
        assert_eq!(
            buttons(&card),
            [("Career Profile".to_string(), CAREER_PAGE.to_string())]
        );
        if cfg!(target_os = "macos") {
            assert_eq!(card["assets"]["small_text"], "Playing on Mac");
        } else {
            assert!(card["assets"].get("small_image").is_none(), "{card}");
        }
        assert!(card["timestamps"]["start"].is_i64());
        assert!(
            cards.recv_timeout(Duration::from_secs(2)).is_err(),
            "one card, sent once"
        );
        assert!(program.interrupt());
        assert_eq!(next(&cards), Value::Null);
        // The run so far went into the history as the program quit.
        let history = CareerHistoryStore::new(Some(folder.home().join(CareerHistoryStore::FILE)));
        assert_eq!(history.current().runs.len(), 2);
    }

    /// Custom, with a card added from a share code and put in use, all from the command line.
    #[test]
    fn custom_shows_a_card_from_a_share_code() {
        let folder = Folder::new();
        let mut shared = DiscordCardDesign::new("shared", "Cat");
        shared.pictures = Some(vec![CardPicture::Art(CardArt::JetpackCat)]);
        let code = code::encode(&shared);
        let added = say(&folder, &["card", "add", &code]);
        assert!(added.starts_with("Added \u{201c}Cat\u{201d}."), "{added}");
        say(&folder, &["card", "use", "cat"]);
        say(&folder, &["level", "custom"]);
        folder.add(&[(300, READY)]);
        let mut program = Running(
            program(&folder)
                .args(["--dry-run", "--assume-running"])
                .spawn()
                .unwrap(),
        );
        let cards = cards(program.0.stdout.take().unwrap());
        let card = next(&cards);
        assert_eq!(card["details"], "In Menus");
        let picture = ow_presence::design::assets::art("JetpackCat.gif");
        assert_eq!(card["assets"]["large_image"], picture.as_str());
        assert_eq!(card["assets"]["large_text"], "Jetpack Cat");
        // Back to Default while it runs: the picture goes.
        say(&folder, &["card", "use", "default"]);
        let plain = next(&cards);
        assert_eq!(plain["details"], "In Menus");
        assert!(plain["assets"].get("large_image").is_none(), "{plain}");
        assert!(program.interrupt());
    }

    /// Off, nothing shows; the settings changed on disk while it runs take effect within seconds; and a second
    /// instance is refused.
    #[test]
    fn settings_change_while_it_runs() {
        let folder = Folder::new();
        say(&folder, &["off"]);
        folder.add(&[(300, READY)]);
        let mut program = Running(
            program(&folder)
                .args(["--dry-run", "--assume-running"])
                .spawn()
                .unwrap(),
        );
        let cards = cards(program.0.stdout.take().unwrap());
        assert!(
            cards.recv_timeout(Duration::from_millis(1500)).is_err(),
            "off: no card"
        );
        // One instance at a time.
        assert!(say(&folder, &["status"]).contains("Running:     yes"));
        let second = say_at(&folder, &["run", "--dry-run", "--assume-running"]);
        assert_eq!((second.ok, second.out.as_str()), (false, ""));
        assert!(
            second.problem.contains("already running"),
            "{}",
            second.problem
        );
        // Turned on from the command line: the running one shows the card.
        say(&folder, &["on"]);
        assert_eq!(next(&cards)["details"], "In Menus");
        say(&folder, &["level", "basic"]);
        let basic = next(&cards);
        assert!(basic.get("details").is_none() && basic["timestamps"]["start"].is_i64());
        // Off while the game runs: the card comes down, and the program stays.
        say(&folder, &["off"]);
        assert_eq!(next(&cards), Value::Null);
        say(&folder, &["level", "live"]);
        assert!(
            cards.recv_timeout(Duration::from_millis(4500)).is_err(),
            "still off"
        );
        say(&folder, &["on"]);
        assert_eq!(next(&cards)["details"], "In Menus");
        assert!(program.interrupt());
        assert_eq!(next(&cards), Value::Null, "Ctrl-C takes the card down");
        // Gone, it holds nothing: another may start.
        assert!(say(&folder, &["status"]).contains("Running:     no"));
    }
}
