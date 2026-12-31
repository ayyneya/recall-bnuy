//! The app's tests: its own folders in a temporary place, the game told by the test, OverFast a fake that counts
//! what is asked, and the cards kept instead of sent. The loop itself is run by the end-to-end tests
//! (tests/program.rs); here each step is taken by hand.

use super::*;
use crate::career::profile::CareerProfile;
use crate::design::code;
use crate::design::template::{CardLine, CardPiece, DiscordCardDesign, TonightLine};
use crate::event::stamp;
use crate::http::{FetchError, Response};
use crate::paths::TempFolder;
use crate::tracker::PlayedRun;
use std::ffi::OsString;
use std::io::Write;
use std::sync::Mutex;

const READY: &str = "#=[VC] Auto-Join Enabled Flags 0000 -> 0005";
const TAG: &str = "pyxee#11248";
const RECALL_LOG: &str = "Library/Application Support/Overwatch2Mac/environment/drive_c/users/crossover/Documents/Overwatch/Logs/Overwatch.log";

fn no_env(_: &str) -> Option<OsString> {
    None
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|held| held.into_inner())
}

/// OverFast, played by the test: one player, with answers shaped like OverFast's own.
#[derive(Default)]
struct FakeOverFast {
    asked: Mutex<Vec<String>>,
    down: Mutex<bool>,
}

impl Fetch for FakeOverFast {
    fn get(&self, url: &str, _: Duration) -> Result<Response, FetchError> {
        lock(&self.asked).push(url.to_string());
        if *lock(&self.down) {
            return Err(FetchError::NoAnswer("down".into()));
        }
        let rank = |division: &str, tier: i64, role: &str| {
            json!({"division": division, "tier": tier,
                   "rank_icon": format!("https://static.playoverwatch.com/rank/{division}.png"),
                   "role_icon": format!("https://x/{role}.svg")})
        };
        let category = |name: &str, values: &[(&str, i64)]| {
            let stats: Vec<Value> = values
                .iter()
                .map(|(key, value)| json!({"key": key, "label": key, "value": value}))
                .collect();
            json!({"category": name, "stats": stats})
        };
        if url.contains("/players/") && !url.contains("pyxee-11248") {
            let body = json!({"error": "Player not found"});
            return Ok(Response::new(404, serde_json::to_vec(&body).unwrap()));
        }
        let body = if url.ends_with("/summary") {
            json!({
                "username": "pyxee", "avatar": "https://x/avatar.png", "namecard": null, "title": null,
                "endorsement": {"level": 4, "frame": "https://x/4.svg"},
                // A season with no known start, so none is known to have followed it.
                "competitive": {"pc": {"season": 99, "tank": rank("emerald", 1, "tank"), "damage": null,
                                       "support": null, "open": rank("gold", 2, "open")}, "console": null},
                "last_updated_at": now_millis() / 1000 - 3600
            })
        } else if url.contains("/players/") {
            let game = [
                ("games_played", 10),
                ("games_won", 6),
                ("games_lost", 4),
                ("time_played", 6000),
            ];
            let combat = [
                ("eliminations", 100),
                ("deaths", 30),
                ("hero_damage_done", 0),
                ("damage_done", 0),
            ];
            let career = json!({"career_stats": {
                "all-heroes": [category("game", &game), category("combat", &combat),
                               category("assists", &[("healing_done", 10_000)]), category("best", &[])],
                "reinhardt": [category("game", &[("time_played", 6000), ("games_played", 10)])],
            }, "heroes_comparisons": {}});
            json!({"summary": {}, "stats": {"pc": {"competitive": career, "quickplay": null}, "console": null}})
        } else if url.contains("/heroes") {
            json!([{"key": "reinhardt", "name": "Reinhardt", "portrait": "https://x/rein.png", "role": "tank"}])
        } else {
            // Nobody else has the name.
            json!({"results": []})
        };
        Ok(Response::new(200, serde_json::to_vec(&body).unwrap()))
    }
}

/// What a test's app was given, and what came out of it.
struct Bench {
    folder: TempFolder,
    fake: Arc<FakeOverFast>,
    cards: Arc<Mutex<Vec<Option<Value>>>>,
    notes: Arc<Mutex<Vec<String>>>,
}

impl Bench {
    fn new(name: &str) -> Self {
        Self {
            folder: TempFolder::new(name),
            fake: Arc::default(),
            cards: Arc::default(),
            notes: Arc::default(),
        }
    }
    fn paths(&self) -> AppPaths {
        AppPaths {
            config: self.folder.path("config"),
            data: self.folder.path("data"),
        }
    }
    fn home(&self) -> PathBuf {
        self.folder.path("home")
    }
    /// The settings file, changed as the command line would.
    fn settings(&self, change: impl FnOnce(&mut Settings)) {
        // A change is known by the file's date and length: one of the same length right after the app's own write
        // could share its date on a file system that keeps dates coarsely.
        std::thread::sleep(Duration::from_millis(20));
        let mut settings = Settings::load(self.paths().settings_file());
        change(&mut settings);
        settings.save().unwrap();
    }
    fn on_disk(&self) -> Settings {
        Settings::load(self.paths().settings_file())
    }
    /// A log with the menus reached five minutes ago, at this place below the home folder.
    fn log(&self, below: &str) -> PathBuf {
        let log = self.home().join(below);
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        let mut file = std::fs::File::create(&log).unwrap();
        let time = stamp(now_millis() - 300_000);
        write!(
            file,
            "[1752] [ALW] [VoiceChat] [External(0)] [External()] [{time}]: {READY}\r\n"
        )
        .unwrap();
        log
    }
    fn setup(&self, log: Option<PathBuf>) -> Setup {
        let (cards, notes) = (self.cards.clone(), self.notes.clone());
        Setup {
            paths: self.paths(),
            output: Output::Cards(Box::new(move |card| lock(&cards).push(card.cloned()))),
            level: None,
            log,
            assume_running: false,
            verbose: true,
            notes: Arc::new(move |note| lock(&notes).push(note.to_string())),
        }
    }
    fn app_on(&self, os: Os, log: Option<PathBuf>) -> App {
        let parts = Parts {
            roots: Roots {
                os,
                home: Some(self.home()),
                env: &no_env,
                documents: None,
            },
            fetch: self.fake.clone(),
            watch: Watch::Told,
        };
        App::with(self.setup(log), parts).unwrap()
    }
    /// An app off a Mac, following a log the player named.
    fn app(&self) -> App {
        self.app_on(Os::Linux, Some(self.log("Overwatch.log")))
    }
    fn last_card(&self) -> Option<Value> {
        lock(&self.cards).last().cloned().flatten()
    }
    fn sent(&self) -> usize {
        lock(&self.cards).len()
    }
    fn asked(&self) -> usize {
        lock(&self.fake.asked).len()
    }
}

/// A game that opened ten minutes ago.
fn game(pid: u32) -> Game {
    Game {
        pid,
        started: (now_millis() - 600_000) / 1000 * 1000,
    }
}

/// Takes in everything the profile's thread has to say, until it has nothing more to do.
fn settle(app: &mut App) {
    const MARK: &str = "\u{1}settled";
    loop {
        let told = app.events.clone();
        app.career.kept(MARK, move |status, card, asked| {
            let tag = MARK.to_string();
            let _ = told.send(Event::Kept {
                tag,
                status,
                card,
                asked,
            });
        });
        let mut heard = 0;
        loop {
            let event = app
                .inbox
                .recv_timeout(Duration::from_secs(30))
                .expect("the profile's thread");
            if matches!(&event, Event::Kept { tag, .. } if tag == MARK) {
                break;
            }
            heard += 1;
            app.handle(event, now_millis());
        }
        if heard == 0 {
            return;
        }
    }
}

fn buttons(card: &Value) -> Vec<(String, String)> {
    let pair = |button: &Value| {
        let text = |key: &str| button[key].as_str().unwrap_or_default().to_string();
        (text("label"), text("url"))
    };
    card["buttons"]
        .as_array()
        .map(|all| all.iter().map(pair).collect())
        .unwrap_or_default()
}

const CAREER_PAGE: &str = "https://overwatch.blizzard.com/en-us/career/pyxee-11248/";

/// Full, through Recall on a Mac: the card is word for word the Swift app's.
#[test]
fn full_through_recall_on_a_mac_is_swifts_card() {
    let bench = Bench::new("app-recall");
    bench.settings(|settings| {
        settings.set_level(PresenceLevel::Full);
        settings.set_battle_tag(TAG);
    });
    let log = bench.log(RECALL_LOG);
    let mut app = bench.app_on(Os::Mac, None);
    settle(&mut app);
    assert_eq!(bench.asked(), 0, "nothing is asked before the game opens");
    assert!(app.state().profile.battle_tag_set && !app.state().game);
    let now = now_millis();
    app.game_seen(Some(game(7)), now);
    let state = app.state();
    assert!(state.game && state.profile.looking_up);
    let found = state.log.unwrap();
    assert_eq!((found.label().as_str(), &found.log), ("Recall", &log));
    assert_eq!(
        state.live.unwrap().place,
        crate::tracker::PresenceState::Menu
    );
    // Before the look comes back: the game, and nothing of the profile.
    let first = bench.last_card().unwrap();
    assert_eq!(first["details"], "In Menus");
    assert_eq!(
        buttons(&first),
        [(
            "Get Recall for Mac".to_string(),
            "https://github.com/AsherJN/recall".to_string()
        )]
    );
    settle(&mut app);
    let card = bench.last_card().unwrap();
    assert_eq!(app.state().card.as_ref(), Some(&card));
    assert_eq!(card["details"], "pyxee · In Menus");
    // The first look, with no session yet: all-time, and the player's icon (Swift: DiscordCardTests.defaultCard).
    assert_eq!(card["state"], "This season · Comp 6–4");
    assert_eq!(card["timestamps"]["start"], game(7).started / 1000);
    assert_eq!(
        card["assets"],
        json!({
            "large_image": "https://x/avatar.png",
            "large_text": "pyxee",
            // The rank, as the badge: every role's in its hover, then the Mac badge's words.
            "small_image": "https://static.playoverwatch.com/rank/emerald.png",
            "small_text": "Tank Emerald 1 · 6v6 Gold 2 · Playing on Mac with Recall",
        })
    );
    assert_eq!(
        buttons(&card),
        [
            (
                "Get Recall for Mac".to_string(),
                "https://github.com/AsherJN/recall".to_string()
            ),
            ("Career Profile".to_string(), CAREER_PAGE.to_string()),
        ]
    );
    let profile = app.state().profile;
    assert_eq!(profile.shown, ProfileShown::Shown);
    assert!(!profile.looking_up && !profile.offline && profile.looked_up.is_some());
    // The same game seen again changes nothing, and asks nothing.
    let (sent, asked) = (bench.sent(), bench.asked());
    app.game_seen(Some(game(7)), now + 3000);
    app.presence.tick(now + 3000);
    assert_eq!((bench.sent(), bench.asked()), (sent, asked));
    // Nothing told names the player, the tag, or what the card says.
    let report = app.report().to_string();
    let notes = lock(&bench.notes).join("\n");
    for words in [&report, &notes] {
        assert!(!words.to_lowercase().contains("pyxee"), "{words}");
        assert!(
            !words.contains("11248") && !words.contains("Emerald"),
            "{words}"
        );
    }
    assert!(notes.contains("following the log: Recall"), "{notes}");
    let report = app.report();
    assert_eq!(report["log"], json!({"state": "found", "events": 1}));
    assert_eq!(report["career_profile"]["battletag_set"], true);
    assert_eq!(report["career_profile"]["last_code"], 200);
    assert_eq!(report["played_with"], "Recall");
    assert_eq!(
        (&report["level"], &report["power"]),
        (&json!("full"), &json!("on"))
    );
}

/// Off a Mac, or with no launcher to name: no first button, no badge.
#[test]
fn full_elsewhere_names_no_launcher() {
    let bench = Bench::new("app-elsewhere");
    bench.settings(|settings| {
        settings.set_level(PresenceLevel::Full);
        settings.set_battle_tag(TAG);
    });
    let mut app = bench.app();
    app.game_seen(Some(game(7)), now_millis());
    settle(&mut app);
    let card = bench.last_card().unwrap();
    assert_eq!(card["details"], "pyxee · In Menus");
    assert_eq!(
        buttons(&card),
        [("Career Profile".to_string(), CAREER_PAGE.to_string())]
    );
    assert_eq!(
        card["assets"],
        json!({
            "large_image": "https://x/avatar.png",
            "large_text": "pyxee",
            "small_image": "https://static.playoverwatch.com/rank/emerald.png",
            "small_text": "Tank Emerald 1 · 6v6 Gold 2",
        })
    );
    assert_eq!(card["state"], "This season · Comp 6–4");
    assert_eq!(app.state().log.unwrap().label(), "Chosen log");
    // Recall's folders on another system mean nothing; on a Mac a log the player named isn't Recall's either.
    drop(app);
    let mut app = bench.app_on(Os::Mac, Some(bench.home().join("Overwatch.log")));
    app.game_seen(Some(game(8)), now_millis());
    settle(&mut app);
    let card = bench.last_card().unwrap();
    assert_eq!(buttons(&card).len(), 1);
    assert_eq!(
        card["assets"]["small_text"],
        "Tank Emerald 1 · 6v6 Gold 2 · Playing on Mac"
    );
}

/// Swift: presencePower and syncPresence. Off while the game runs: the card comes down, the run is still followed
/// into the history; no run starts while off.
#[test]
fn the_power_button() {
    let bench = Bench::new("app-power");
    let mut app = bench.app();
    let now = now_millis();
    app.game_seen(Some(game(7)), now);
    assert_eq!(bench.last_card().unwrap()["details"], "In Menus");
    app.obey(Command::SetPower(false), now + 1000);
    assert_eq!(
        lock(&bench.cards).last(),
        Some(&None),
        "the card comes down"
    );
    let state = app.state();
    assert!(!state.power && state.game && state.card.is_none() && state.live.is_some());
    assert!(!bench.on_disk().power(), "kept in the settings file");
    // On again: the card as it is now.
    app.obey(Command::SetPower(true), now + 2000);
    assert_eq!(bench.last_card().unwrap()["details"], "In Menus");
    app.obey(Command::SetPower(false), now + 3000);
    // The game closes while off: its run still goes into the history.
    app.look_around(now + 4000);
    assert!(app.state().game, "still watched, for the history");
    app.game_seen(None, now + 5000);
    settle(&mut app);
    let history = app.history.current();
    assert_eq!(history.runs.len(), 1);
    assert_eq!(history.runs[0].start, game(7).started);
    assert_eq!(history.runs[0].matches, Some(0));
    // Off, with no game: nothing starts, and nothing is looked for.
    let sent = bench.sent();
    app.game_seen(Some(game(8)), now + 6000);
    app.look_around(now + 7000);
    assert!(!app.state().game && !app.presence.running());
    assert_eq!(bench.sent(), sent);
    // Turned on on disk (the command line's `on`): picked up at the next look.
    bench.settings(|settings| settings.set_power(true));
    app.look_around(now + 8000);
    assert!(app.state().power);
    app.game_seen(Some(game(8)), now + 9000);
    assert!(app.state().game && bench.last_card().is_some());
}

/// Swift: presenceLevel's setter. A level chosen while the game runs shows at once; Full looks the profile up.
#[test]
fn the_level() {
    let bench = Bench::new("app-level");
    bench.settings(|settings| settings.set_battle_tag(TAG));
    let mut app = bench.app();
    let now = now_millis();
    app.game_seen(Some(game(7)), now);
    settle(&mut app);
    assert_eq!(app.state().level, PresenceLevel::Live);
    assert_eq!(bench.asked(), 0, "Live asks nothing of anyone");
    assert_eq!(app.state().profile.next_look, None);
    app.obey(Command::SetLevel(PresenceLevel::Normal), now);
    assert!(bench.last_card().unwrap().get("details").is_none());
    assert_eq!(bench.on_disk().level(), PresenceLevel::Normal);
    app.obey(Command::SetLevel(PresenceLevel::Full), now);
    assert!(app.state().profile.looking_up);
    settle(&mut app);
    assert!(bench.asked() > 0);
    assert_eq!(bench.last_card().unwrap()["details"], "pyxee · In Menus");
    // Changed on disk while running: taken at the next look.
    bench.settings(|settings| settings.set_level(PresenceLevel::Live));
    app.look_around(now + 3000);
    assert_eq!(app.state().level, PresenceLevel::Live);
    assert_eq!(bench.last_card().unwrap()["details"], "In Menus");
    // A level given for this run only holds whatever the file says, until one is chosen here.
    drop(app);
    let mut setup = bench.setup(Some(bench.home().join("Overwatch.log")));
    setup.level = Some(PresenceLevel::Normal);
    let parts = Parts {
        roots: Roots {
            os: Os::Linux,
            home: Some(bench.home()),
            env: &no_env,
            documents: None,
        },
        fetch: bench.fake.clone(),
        watch: Watch::Told,
    };
    let mut app = App::with(setup, parts).unwrap();
    assert_eq!(app.state().level, PresenceLevel::Normal);
    bench.settings(|settings| settings.set_power(false));
    app.look_around(now + 6000);
    assert_eq!(app.state().level, PresenceLevel::Normal);
    assert_eq!(
        bench.on_disk().level(),
        PresenceLevel::Live,
        "and isn't saved"
    );
    app.obey(Command::SetLevel(PresenceLevel::Custom), now + 7000);
    assert_eq!(app.state().level, PresenceLevel::Custom);
    assert_eq!(bench.on_disk().level(), PresenceLevel::Custom);
    // The same for one chosen on disk since (the command line's `level`).
    drop(app);
    let mut setup = bench.setup(Some(bench.home().join("Overwatch.log")));
    setup.level = Some(PresenceLevel::Normal);
    let parts = Parts {
        roots: Roots {
            os: Os::Linux,
            home: Some(bench.home()),
            env: &no_env,
            documents: None,
        },
        fetch: bench.fake.clone(),
        watch: Watch::Told,
    };
    let mut app = App::with(setup, parts).unwrap();
    assert_eq!(app.state().level, PresenceLevel::Normal);
    bench.settings(|settings| settings.set_level(PresenceLevel::Live));
    app.look_around(now + 9000);
    assert_eq!(app.state().level, PresenceLevel::Live);
}

/// Swift: commitBattleTag and accountSignedIn.
#[test]
fn the_battle_tag_and_its_account() {
    let bench = Bench::new("app-tag");
    let mut app = bench.app();
    let now = now_millis();
    // Asked for, the look happens at any level; the tag is kept clean.
    app.obey(Command::SetBattleTag("  pyxee#11248 ".into()), now);
    let kept = bench.on_disk().battle_tag().to_string();
    assert_eq!(kept, crate::career::battletag::clean("  pyxee#11248 "));
    assert!(app.state().profile.looking_up && app.state().profile.battle_tag_set);
    settle(&mut app);
    let asked = bench.asked();
    assert!(asked > 0);
    assert_eq!(app.state().profile.shown, ProfileShown::Shown);
    // The first account signed in takes the profile.
    app.handle(Event::SignedIn(Some("one".into())), now);
    assert_eq!(bench.on_disk().discord_account(), Some("one"));
    assert!(!app.state().profile.other_account);
    assert_eq!(app.presence.accounts().owner().as_deref(), Some("one"));
    // Another gets none, and Settings says so.
    app.presence.accounts().holds_back(Some("two"));
    app.handle(Event::SignedIn(Some("two".into())), now);
    assert_eq!(bench.on_disk().discord_account(), Some("one"));
    assert!(app.state().profile.other_account);
    // The same tag again: looked up again (CareerProfile keeps the pace), the account stays.
    app.obey(Command::SetBattleTag(kept.clone()), now);
    settle(&mut app);
    assert_eq!(bench.on_disk().discord_account(), Some("one"));
    // Another tag: the account is cleared, for whoever signs in next.
    app.obey(Command::SetBattleTag("Other#2222".into()), now);
    assert_eq!(bench.on_disk().discord_account(), None);
    assert!(!app.state().profile.other_account);
    assert_eq!(app.presence.accounts().owner(), None);
    settle(&mut app);
    // CareerProfile keeps the pace: a look so soon after the last waits, and Settings says until when.
    let profile = app.state().profile;
    assert_eq!(profile.shown, ProfileShown::None);
    assert!(profile.busy && profile.look_again_at.is_some() && !profile.looking_up);
    // No account named (Discord didn't say), or no tag: nothing is kept.
    app.handle(Event::SignedIn(None), now);
    assert_eq!(bench.on_disk().discord_account(), None);
    app.obey(Command::SetBattleTag(String::new()), now);
    settle(&mut app);
    app.handle(Event::SignedIn(Some("two".into())), now);
    assert_eq!(bench.on_disk().discord_account(), None);
    let profile = app.state().profile;
    assert!(!profile.battle_tag_set && profile.shown == ProfileShown::None);
    // Entered on disk (the command line's `tag`): looked up at the next look.
    let asked = bench.asked().max(asked);
    bench.settings(|settings| settings.set_battle_tag(TAG));
    app.look_around(now + 3000);
    assert!(app.state().profile.looking_up);
    settle(&mut app);
    assert!(bench.asked() >= asked);
    assert_eq!(app.state().profile.shown, ProfileShown::Shown);
}

/// Swift: lookUpCareer's times. As the game opens, twelve minutes after it closes with two catch-ups at most, at
/// start with sessions waiting.
#[test]
fn when_the_profile_is_looked_up() {
    let bench = Bench::new("app-looks");
    bench.settings(|settings| {
        settings.set_level(PresenceLevel::Full);
        settings.set_battle_tag(TAG);
    });
    let mut app = bench.app();
    let now = now_millis();
    settle(&mut app);
    assert_eq!(
        bench.asked(),
        0,
        "no session waits: nothing to ask at start"
    );
    app.game_seen(Some(game(7)), now);
    settle(&mut app);
    let opened = bench.asked();
    assert!(opened > 0, "the game opening asks");
    assert_eq!(app.state().profile.next_look, None);
    // The game closes: one more look twelve minutes later.
    app.game_seen(None, now + 60_000);
    settle(&mut app);
    let due = now + 60_000 + AFTER_QUIT_DELAY;
    assert_eq!(app.state().profile.next_look, Some(due));
    app.due(due - 1);
    assert!(!app.state().profile.looking_up);
    app.due(due);
    assert!(app.state().profile.looking_up);
    assert_eq!(app.state().profile.next_look, None);
    settle(&mut app);
    // The profile hasn't caught up: asked again when it's due, twice at most.
    let card = app.profile.clone();
    for (catch_up, expected) in [(1, Some(due + 1000)), (2, Some(due + 2000)), (3, None)] {
        let at = due + catch_up * 1000;
        app.looked(
            TAG,
            app.erases,
            Status::Found(None),
            card.clone(),
            Some(at),
            due,
        );
        assert_eq!(app.state().profile.next_look, expected, "{catch_up}");
        app.due(at);
    }
    settle(&mut app);
    // Not while a game runs: its own closing brings the next look. A look still waiting for the last run happens
    // at the latest ten minutes after the new run's.
    app.look_after_quit(now + AFTER_QUIT_DELAY);
    app.game_seen(Some(game(8)), now);
    assert_eq!(
        app.state().profile.next_look,
        Some(now + CareerProfile::FRESH)
    );
    app.looked(
        TAG,
        app.erases,
        Status::Found(None),
        card,
        Some(now + 5),
        now,
    );
    assert_eq!(
        app.state().profile.next_look,
        Some(now + CareerProfile::FRESH)
    );
    // A look for another tag, or one that started before an erase, is let go.
    app.profile_state.looking_up = true;
    app.looked("Other#1", app.erases, Status::InvalidTag, None, None, now);
    assert!(app.state().profile.looking_up);
    app.looked(TAG, app.erases + 1, Status::InvalidTag, None, None, now);
    assert!(!app.state().profile.looking_up);
    // No answer and nothing kept: offline. Asked too often: busy, with when to ask again.
    app.looked(TAG, app.erases, Status::Unreachable, None, None, now);
    assert!(app.state().profile.offline);
    app.looked(
        TAG,
        app.erases,
        Status::Busy { until: now + 9 },
        None,
        None,
        now,
    );
    let profile = app.state().profile;
    assert!(profile.busy && !profile.offline);
    assert_eq!(profile.look_again_at, Some(now + 9));
    drop(app);

    // At start with a session waiting for its records: looked up at once.
    let asked = bench.asked();
    let mut app = bench.app();
    settle(&mut app);
    assert_eq!(app.history.current().waiting().count(), 1);
    assert!(bench.asked() >= asked);
    assert!(lock(&bench.notes)
        .iter()
        .any(|note| note.starts_with("[profile]")));
}

/// Swift: eraseCareerHistory, restoreErased, and quitting with an erase still queued.
#[test]
fn erase_and_undo() {
    let bench = Bench::new("app-erase");
    bench.settings(|settings| {
        settings.set_level(PresenceLevel::Full);
        settings.set_battle_tag(TAG);
    });
    let mut app = bench.app();
    let now = now_millis();
    let before = PlayedRun {
        start: now - 86_400_000,
        end: now - 80_000_000,
        matches: Some(3),
        slept: None,
    };
    app.career.session_ended(before.clone());
    app.game_seen(Some(game(7)), now);
    settle(&mut app);
    assert_eq!(app.history.current().runs.len(), 1);
    assert_eq!(bench.last_card().unwrap()["details"], "pyxee · In Menus");
    assert!(bench.paths().profile_file().is_file());

    assert!(bench.last_card().unwrap().get("buttons").is_some());
    app.obey(Command::Erase, now + 1000);
    // The profile goes from the card at once; the BattleTag's name stays.
    let card = bench.last_card().unwrap();
    assert_eq!(card["details"], "pyxee · In Menus");
    assert!(card.get("buttons").is_none() && card.get("assets").is_none());
    settle(&mut app);
    assert!(
        bench.last_card().unwrap().get("state").is_none(),
        "the nights played go too"
    );
    assert!(app.history.current().runs.is_empty());
    assert_eq!(app.state().profile.shown, ProfileShown::None);
    assert!(app.erased_copy.is_some() && app.erases_waiting == 0);
    // Undo within its ten seconds: everything is back, and looked up again.
    app.due(now + UNDO - 1);
    app.obey(Command::Undo, now + 2000);
    settle(&mut app);
    assert_eq!(app.history.current().runs, std::slice::from_ref(&before));
    assert_eq!(app.state().profile.shown, ProfileShown::Shown);
    assert_eq!(app.state().answer, None);
    // Nothing to undo twice.
    app.obey(Command::Undo, now + 3000);
    assert_eq!(
        app.state().answer.map(|answer| answer.outcome),
        Some(Outcome::NothingToUndo)
    );
    // Erased while the game runs: its run counts from then. After the ten seconds the copy is gone.
    app.obey(Command::Erase, now + 60_000);
    settle(&mut app);
    app.due(now + 60_000 + UNDO + 1000);
    assert!(app.erased_copy.is_none());
    app.obey(Command::Undo, now + 80_000);
    assert_eq!(app.state().answer.map(|answer| answer.number), Some(2));
    app.game_seen(None, now + 400_000);
    settle(&mut app);
    let history = app.history.current();
    assert_eq!(history.runs.len(), 1);
    assert_eq!(history.runs[0].start, now + 60_000);

    // Asked from the command line while this runs: the settings file says so.
    bench.settings(|settings| settings.set_value(ERASE_ASKED, Some(json!(now))));
    app.look_around(now + 500_000);
    settle(&mut app);
    assert!(app.history.current().runs.is_empty());
    app.look_around(now + 503_000);
    assert_eq!(app.erases, 3, "once for each time asked");

    // Quitting with an erase still waiting behind a look: it happens before the program goes.
    app.career.session_ended_now(before);
    assert_eq!(app.history.current().runs.len(), 1);
    app.erases_waiting = 1;
    app.quitting(now + 600_000);
    assert!(app.history.current().runs.is_empty());
    assert!(!bench.paths().profile_file().exists());
}

/// Swift: quitting while the game runs. The run so far goes into the history at once.
#[test]
fn quitting_keeps_the_run_so_far() {
    let bench = Bench::new("app-quit");
    let mut app = bench.app();
    let now = now_millis();
    app.game_seen(Some(game(7)), now);
    app.obey(Command::Quit, now + 1000);
    assert!(app.quit);
    app.quitting(now + 2000);
    assert_eq!(
        lock(&bench.cards).last(),
        Some(&None),
        "the card comes down"
    );
    let history = app.history.current();
    assert_eq!(history.runs.len(), 1);
    assert_eq!(
        (history.runs[0].start, history.runs[0].end),
        (game(7).started, now + 2000)
    );
    drop(app);
    // Kept in the file: the next start reads it.
    let app = bench.app();
    assert_eq!(app.history.current().runs.len(), 1);
}

/// Swift: the Mac's willSleep and didWake. Here a pass of the loop that comes far too late says so.
#[test]
fn asleep_with_the_game_open_is_not_play() {
    let bench = Bench::new("app-sleep");
    let mut app = bench.app();
    let now = now_millis();
    app.game_seen(Some(game(7)), now);
    app.woke(now);
    app.woke(now + 3_000);
    // The loop's own work is held apart; what the wait took beyond its time is sleep.
    app.sleep.held(now + 4_000);
    app.woke(now + 204_000);
    app.woke(now + 205_000);
    app.game_seen(None, now + 300_000);
    settle(&mut app);
    assert_eq!(app.history.current().runs[0].slept, Some(200_000));
}

/// Swift: DiscordStudio's use, importCode and delete, and the shelf kept in the settings.
#[test]
fn the_cards() {
    let bench = Bench::new("app-cards");
    bench.settings(|settings| settings.set_level(PresenceLevel::Custom));
    let mut app = bench.app();
    let now = now_millis();
    // Open for two hours: something for the week's line to say.
    let long = Game {
        pid: 7,
        started: (now - 7_200_000) / 1000 * 1000,
    };
    app.game_seen(Some(long), now);
    // Custom with nothing chosen is Default: no BattleTag and no match yet, so the game alone.
    assert_eq!(bench.last_card().unwrap()["details"], "In Menus");
    let mut shared = DiscordCardDesign::new("shared", "Night shift");
    shared.line_two = vec![CardLine::new(CardPiece::Tonight(TonightLine::Week))];
    let outcome = |app: &App| app.state().answer.map(|answer| answer.outcome);
    app.obey(Command::AddCard(code::encode(&shared)), now);
    assert_eq!(
        outcome(&app),
        Some(Outcome::CardAdded("Night shift".into()))
    );
    assert!(
        bench.last_card().unwrap().get("state").is_none(),
        "added, not in use"
    );
    app.obey(Command::ChooseCard("night SHIFT".into()), now);
    assert_eq!(
        outcome(&app),
        Some(Outcome::CardInUse("Night shift".into()))
    );
    assert_eq!(bench.last_card().unwrap()["state"], "This week · 2h played");
    // Kept in the settings file as plain JSON, under Recall's key.
    let kept = bench.on_disk();
    let shelf = kept.value("discordCards").unwrap();
    assert_eq!(shelf["mine"][0]["name"], "Night shift");
    assert_eq!(shelf["chosen"], shelf["mine"][0]["id"]);
    // Codes that are none, and cards that aren't there.
    app.obey(Command::AddCard("nothing".into()), now);
    assert_eq!(outcome(&app), Some(Outcome::NoSuchCode));
    app.obey(Command::ChooseCard("nothing".into()), now);
    assert_eq!(outcome(&app), Some(Outcome::NoSuchCard));
    app.obey(Command::RemoveCard("nothing".into()), now);
    assert_eq!(outcome(&app), Some(Outcome::NoSuchCard));
    // Removed while in use: the next one is used.
    app.obey(Command::RemoveCard("Night shift".into()), now);
    let gone = Outcome::CardRemoved {
        now_using: Some("Default".into()),
    };
    assert_eq!(outcome(&app), Some(gone));
    assert!(bench.last_card().unwrap().get("state").is_none());
    app.obey(Command::RemoveCard("default".into()), now);
    assert_eq!(outcome(&app), Some(Outcome::OnlyCard));
    // Chosen on disk (the command line's `card use`): shown at the next look.
    bench.settings(|settings| {
        let mut shelf = cards::read(settings);
        cards::add(&mut shelf, &code::encode(&shared));
        cards::choose(&mut shelf, "Night shift");
        cards::save(settings, &shelf);
    });
    app.look_around(now + 3000);
    assert_eq!(bench.last_card().unwrap()["state"], "This week · 2h played");
    // Another card and Custom chosen together, from Basic: one new card, never the old one on the way.
    bench.settings(|settings| settings.set_level(PresenceLevel::Normal));
    app.look_around(now + 6000);
    let basic = bench.sent();
    assert!(bench.last_card().unwrap().get("details").is_none());
    bench.settings(|settings| {
        let mut shelf = cards::read(settings);
        cards::choose(&mut shelf, "default");
        cards::save(settings, &shelf);
        settings.set_level(PresenceLevel::Custom);
    });
    app.look_around(now + 9000);
    assert_eq!(bench.sent(), basic + 1);
    assert!(bench.last_card().unwrap().get("state").is_none());
}

/// Swift: exportSessions and supportReport.
#[test]
fn export_and_report() {
    let bench = Bench::new("app-export");
    let mut app = bench.app();
    let now = now_millis();
    let played = PlayedRun {
        start: now - 86_400_000,
        end: now - 80_000_000,
        matches: Some(3),
        slept: None,
    };
    app.career.session_ended_now(played);
    let file = bench.folder.path("out/sessions.csv");
    app.obey(Command::Export(Some(file.clone())), now);
    let outcome = app.state().answer.unwrap().outcome;
    assert_eq!(outcome, Outcome::Exported(file.clone()));
    let csv = std::fs::read_to_string(&file).unwrap();
    assert_eq!(csv.lines().count(), 2, "{csv}");
    // No Downloads folder to be found (no home in the environment): said, not guessed.
    app.obey(Command::Export(None), now);
    assert_eq!(app.state().answer.unwrap().outcome, Outcome::NotExported);
    // Into Downloads, never over a file that is there.
    let home = bench.home();
    let env = |name: &str| (name == "HOME").then(|| home.clone().into_os_string());
    let roots = Roots {
        os: Os::Mac,
        home: Some(home.clone()),
        env: &env,
        documents: None,
    };
    let history = app.history.current();
    let export = || export(&history, &Heroes::new(), &Calendar::utc(), None, &roots).unwrap();
    assert_eq!(export(), home.join("Downloads/ow-presence sessions.csv"));
    assert_eq!(export(), home.join("Downloads/ow-presence sessions 2.csv"));
    assert_eq!(export(), home.join("Downloads/ow-presence sessions 3.csv"));

    app.obey(Command::Report, now);
    let Outcome::Report(report) = app.state().answer.unwrap().outcome else {
        panic!("no report");
    };
    let expected = json!({
        "v": 1, "level": "live", "power": "on", "allowed": true, "game": false,
        "connected": false, "accepted": false, "last_answer": "none",
        "log": {"state": "not_running"}, "played_with": "none",
        "app_id": "default", "server": "standard", "card": "default", "own_cards": 0,
        "career_profile": {"battletag_set": false, "last_code": "none"},
    });
    assert_eq!(report, expected);
}

/// One instance at a time, and a plain "forget everything".
#[test]
fn one_instance_and_forgetting() {
    let bench = Bench::new("app-instance");
    bench.settings(|settings| settings.set_battle_tag(TAG));
    let mut app = bench.app();
    let second = App::with(
        bench.setup(None),
        Parts {
            roots: Roots {
                os: Os::Linux,
                home: Some(bench.home()),
                env: &no_env,
                documents: None,
            },
            fetch: bench.fake.clone(),
            watch: Watch::Told,
        },
    );
    assert!(matches!(second, Err(Problem::AlreadyRunning)));
    assert_eq!(
        Problem::AlreadyRunning.to_string(),
        "ow-presence is already running"
    );
    app.obey(Command::LookUpAgain, now_millis());
    settle(&mut app);
    app.career.session_ended_now(PlayedRun {
        start: 1_000,
        end: 900_000,
        matches: None,
        slept: None,
    });
    drop(app);
    let paths = bench.paths();
    for file in [
        paths.settings_file(),
        paths.history_file(),
        paths.profile_file(),
    ] {
        assert!(file.is_file(), "{}", file.display());
    }
    // What is remembered goes; the settings stay.
    erase_history(&paths);
    assert!(!paths.history_file().exists() && !paths.profile_file().exists());
    assert_eq!(bench.on_disk().battle_tag(), TAG);
    // Everything: this program's own files, and its folders when nothing else is in them.
    std::fs::write(paths.data.join("career-history.kept-1.json"), "{}").unwrap();
    forget_everything(&paths);
    assert!(!paths.config.exists() && !paths.data.exists());
    assert!(bench.home().exists(), "nothing else is touched");
}

/// The loop itself: a command wakes it, the state is told only when it changed, and Quit ends it.
#[test]
fn the_loop_wakes_for_commands() {
    let bench = Bench::new("app-loop");
    let mut setup = bench.setup(Some(bench.log("Overwatch.log")));
    setup.assume_running = true;
    let parts = Parts {
        roots: Roots {
            os: Os::Linux,
            home: Some(bench.home()),
            env: &no_env,
            documents: None,
        },
        fetch: bench.fake.clone(),
        watch: Watch::Assumed(game(7)),
    };
    let app = App::with(setup, parts).unwrap();
    let remote = app.remote();
    let states: Arc<Mutex<Vec<State>>> = Arc::default();
    let told = states.clone();
    let started = Instant::now();
    let commands = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        remote.send(Command::SetPower(false));
        std::thread::sleep(Duration::from_millis(300));
        remote.send(Command::SetPower(false));
        remote.send(Command::Quit)
    });
    app.run(|state| lock(&told).push(state.clone()));
    assert!(commands.join().unwrap());
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "woken, not polled"
    );
    let states = lock(&states);
    let seen: Vec<(bool, bool, bool)> = states
        .iter()
        .map(|state| (state.power, state.game, state.card.is_some()))
        .collect();
    // Running with the card up; off with the game still followed; gone.
    assert_eq!(
        seen,
        [
            (true, true, true),
            (false, true, false),
            (false, false, false)
        ]
    );
    assert_eq!(*lock(&bench.cards).last().unwrap(), None);
    // Taken as running, the game opened at no known time: every line of the log is this run's.
    assert_eq!(states[0].card.as_ref().unwrap()["details"], "In Menus");
}
