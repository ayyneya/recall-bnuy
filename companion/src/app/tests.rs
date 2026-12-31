//! The app's tests: its own folders in a temporary place, the game told by the test, OverFast a fake that counts
//! what is asked, and the cards kept instead of sent. The loop itself is run by the end-to-end tests
//! (tests/program.rs); here each step is taken by hand.

use super::*;
use crate::career::profile::CareerProfile;
use crate::design::code;
use crate::design::template::{
    CardLine, CardPiece, DiscordCardDesign, LinePhrase, PhraseWords, TonightLine,
};
use crate::event::stamp;
use crate::http::{FetchError, Response};
use crate::paths::TempFolder;
use crate::tracker::PlayedRun;
use std::ffi::OsString;
use std::io::Write;
use std::sync::{Mutex, OnceLock};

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
    /// The system's days, as the test has them: UTC and weeks from Monday until it says otherwise.
    days: Arc<Mutex<(TimeZone, Weekday)>>,
}

impl Bench {
    fn new(name: &str) -> Self {
        Self {
            folder: TempFolder::new(name),
            fake: Arc::default(),
            cards: Arc::default(),
            notes: Arc::default(),
            days: Arc::new(Mutex::new((TimeZone::UTC, Weekday::Monday))),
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
    /// The test's own parts: its home folder, its OverFast and its days, and the game as `watch` has it.
    fn parts(&self, os: Os, watch: Watch) -> Parts {
        let days = self.days.clone();
        Parts {
            roots: Roots {
                os,
                home: Some(self.home()),
                env: &no_env,
                documents: None,
            },
            fetch: self.fake.clone(),
            watch,
            days: Box::new(move || lock(&days).clone()),
        }
    }
    fn app_on(&self, os: Os, log: Option<PathBuf>) -> App {
        App::with(self.setup(log), self.parts(os, Watch::Told)).unwrap()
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
    fn noted(&self, note: &str) -> usize {
        let notes = lock(&self.notes);
        notes.iter().filter(|told| told.as_str() == note).count()
    }
    /// Line 2 of the card that is up; none when it has none.
    fn line_two(&self) -> Option<String> {
        let card = self.last_card().expect("a card is up");
        card["state"].as_str().map(str::to_string)
    }
}

/// A game that opened ten minutes before the tests began. The same start whenever it is asked: two calls a second
/// apart name the same run.
fn game(pid: u32) -> Game {
    static STARTED: OnceLock<Millis> = OnceLock::new();
    Game {
        pid,
        started: *STARTED.get_or_init(|| (now_millis() - 600_000) / 1000 * 1000),
    }
}

/// A card of the player's own, as someone shared it.
fn own_card(name: &str) -> DiscordCardDesign {
    DiscordCardDesign::new(name.to_lowercase(), name)
}

/// Put on the shelf and in use, as the command line's `card add` and `card use` do.
fn use_cards(settings: &mut Settings, all: &[&DiscordCardDesign], chosen: &str) {
    let mut shelf = cards::read(settings);
    for card in all {
        cards::add(&mut shelf, &code::encode(card));
    }
    assert!(cards::choose(&mut shelf, chosen).is_some());
    cards::save(settings, &shelf);
}

const HOUR: Millis = 3_600_000;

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
    let opened = game(7);
    app.game_seen(Some(opened), now);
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
    assert_eq!(card["timestamps"]["start"], opened.started / 1000);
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
    app.game_seen(Some(opened), now + 3000);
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

/// Recall's own log, named by the player (`log <file>` or `--log`): the card is still Recall's, and the log is
/// still told as the player's choice.
#[test]
fn recalls_log_named_by_the_player_is_still_recalls() {
    let bench = Bench::new("app-named");
    bench.settings(|settings| {
        settings.set_level(PresenceLevel::Full);
        settings.set_battle_tag(TAG);
    });
    let log = bench.log(RECALL_LOG);
    let mut app = bench.app_on(Os::Mac, Some(log.clone()));
    app.game_seen(Some(game(7)), now_millis());
    settle(&mut app);
    let found = app.state().log.unwrap();
    assert_eq!((found.label().as_str(), &found.log), ("Chosen log", &log));
    let card = bench.last_card().unwrap();
    assert_eq!(
        card["assets"]["small_text"],
        "Tank Emerald 1 · 6v6 Gold 2 · Playing on Mac with Recall"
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
    assert!(lock(&bench.notes)
        .iter()
        .any(|note| note == "following the log: Chosen log"));
    // Named in the settings while it runs, and the same log found by itself after: Recall's either way.
    drop(app);
    let mut app = bench.app_on(Os::Mac, None);
    app.game_seen(Some(game(8)), now_millis());
    settle(&mut app);
    assert_eq!(app.state().log.unwrap().label(), "Recall");
    let sent = bench.sent();
    bench.settings(|settings| settings.set_log_path(Some(&log)));
    app.look_around(now_millis());
    assert_eq!(app.state().log.unwrap().label(), "Chosen log");
    assert_eq!(bench.sent(), sent, "the same card");
    assert_eq!(buttons(&bench.last_card().unwrap()).len(), 2);
}

/// Swift: presencePower and syncPresence. Off while the game runs: the card comes down, the run is still followed
/// into the history; no run starts while off.
#[test]
fn the_power_button() {
    let bench = Bench::new("app-power");
    let mut app = bench.app();
    let now = now_millis();
    let opened = game(7);
    app.game_seen(Some(opened), now);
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
    assert_eq!(history.runs[0].start, opened.started);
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
    let parts = bench.parts(Os::Linux, Watch::Told);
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
    let parts = bench.parts(Os::Linux, Watch::Told);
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

/// The command line's `erase --yes` to a running instance (ERASE_ASKED): the key is taken out of the file once
/// seen, and only a request made since this start, and later than the last one seen, erases.
#[test]
fn only_a_new_request_erases() {
    let bench = Bench::new("app-erase-asked");
    // Left in the file by a request to an earlier run.
    bench.settings(|settings| settings.set_value(ERASE_ASKED, Some(json!(123))));
    let mut app = bench.app();
    let now = now_millis();
    let played = PlayedRun {
        start: now - 86_400_000,
        end: now - 80_000_000,
        matches: Some(3),
        slept: None,
    };
    app.career.session_ended_now(played.clone());
    settle(&mut app);
    assert_eq!(bench.on_disk().value(ERASE_ASKED), None, "taken out");
    assert_eq!((app.erases, app.history.current().runs.len()), (0, 1));
    // The file comes back as it once was (a copy put back, a sync, an editor's save): nobody asked.
    bench.settings(|settings| settings.set_value(ERASE_ASKED, Some(json!(123))));
    app.look_around(now + 3_000);
    settle(&mut app);
    assert_eq!(bench.on_disk().value(ERASE_ASKED), None);
    assert_eq!((app.erases, app.history.current().runs.len()), (0, 1));
    assert_eq!(bench.noted("erasing what is remembered"), 0);
    // Asked now: erased, once, and the key is gone from the file.
    let asked = now_millis();
    bench.settings(|settings| settings.set_value(ERASE_ASKED, Some(json!(asked))));
    app.look_around(now + 6_000);
    settle(&mut app);
    assert_eq!(bench.on_disk().value(ERASE_ASKED), None);
    assert_eq!((app.erases, app.history.current().runs.len()), (1, 0));
    assert_eq!(bench.noted("erasing what is remembered"), 1);
    app.look_around(now + 9_000);
    assert_eq!(app.erases, 1);
    // The same request back in the file, or something that is no time at all: nothing more is erased.
    app.career.session_ended_now(played);
    for again in [
        json!(asked),
        json!("now"),
        json!(asked as f64 + 0.5),
        json!(null),
    ] {
        bench.settings(|settings| settings.set_value(ERASE_ASKED, Some(again)));
        app.look_around(now + 12_000);
        settle(&mut app);
        assert_eq!(bench.on_disk().value(ERASE_ASKED), None);
        assert_eq!((app.erases, app.history.current().runs.len()), (1, 1));
    }
    // A later one erases again.
    bench.settings(|settings| settings.set_value(ERASE_ASKED, Some(json!(asked + 1))));
    app.look_around(now + 15_000);
    settle(&mut app);
    assert_eq!((app.erases, app.history.current().runs.len()), (2, 0));
    // The other settings are as they were.
    assert_eq!(bench.on_disk().level(), PresenceLevel::Live);
}

/// Swift: quitting while the game runs. The run so far goes into the history at once.
#[test]
fn quitting_keeps_the_run_so_far() {
    let bench = Bench::new("app-quit");
    let mut app = bench.app();
    let now = now_millis();
    let opened = game(7);
    app.game_seen(Some(opened), now);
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
        (opened.started, now + 2000)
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
    app.sleep.held(now + 4_000, 1_000);
    app.woke(now + 204_000);
    app.woke(now + 205_000);
    app.game_seen(None, now + 300_000);
    settle(&mut app);
    assert_eq!(app.history.current().runs[0].slept, Some(200_000));
    // A sleep that began while the loop was at its own work (five milliseconds of it, by the steady clock, and
    // eight hours by the wall's) is counted too.
    let night = 8 * HOUR;
    let again = Game {
        pid: 8,
        started: now + 300_000,
    };
    app.woke(now + 300_000);
    app.game_seen(Some(again), now + 300_000);
    app.woke(now + 301_000);
    app.sleep.held(now + 301_000 + night, 5);
    app.woke(now + 302_000 + night);
    app.woke(now + 303_000 + night);
    app.game_seen(None, now + 400_000 + night);
    settle(&mut app);
    let history = app.history.current();
    assert_eq!(history.runs.len(), 2);
    assert_eq!(history.runs[1].slept, Some(night + 1_000 - 5));
}

/// The system won't say when the game started (Windows, for a process it may not ask): no start is passed on, and
/// every line of the log is this run's, as in Swift. The time it was first seen only tells one run from the next.
#[test]
fn a_game_whose_start_the_system_wont_tell() {
    let bench = Bench::new("app-no-start");
    let log = bench.log("Overwatch.log");
    let now = now_millis();
    // First seen now: the menus, reached five minutes ago, would be an earlier run's by that.
    let seen = Game {
        pid: 7,
        started: now,
    };
    let scanner = Scanner::found_without_start(seen);
    let parts = bench.parts(Os::Linux, Watch::Scanner(Box::new(scanner)));
    let mut app = App::with(bench.setup(Some(log.clone())), parts).unwrap();
    app.game_seen(Some(seen), now);
    assert_eq!(bench.last_card().unwrap()["details"], "In Menus");
    assert_eq!(app.report()["log"], json!({"state": "found", "events": 1}));
    drop(app);
    // Told when it started, the same lines are an earlier run's: nothing is known of this one yet.
    let mut app = App::with(bench.setup(Some(log)), bench.parts(Os::Linux, Watch::Told)).unwrap();
    app.game_seen(Some(seen), now);
    assert_eq!(bench.last_card().unwrap()["details"], "In a Match");
}

/// Swift: DiscordStudio.tonightEnded (DiscordMotionTests.tonight). The game closes: a phrase about tonight comes
/// off the chosen card, and one that isn't about tonight stays.
#[test]
fn a_phrase_about_tonight_comes_off_when_the_game_closes() {
    let bench = Bench::new("app-tonight");
    let mut chill = own_card("Chill");
    chill.line_one = vec![LineOne::Phrase];
    chill.phrase = Some(LinePhrase::new(PhraseWords::ChillNight));
    let mut friends = own_card("Friends");
    friends.line_one = vec![LineOne::Phrase, LineOne::PlaceOnly];
    friends.phrase = Some(LinePhrase::new(PhraseWords::WithFriends));
    let mut maining = own_card("Maining");
    maining.line_one = vec![LineOne::Phrase];
    maining.phrase = Some(LinePhrase::new(PhraseWords::Flexing));
    bench.settings(|settings| {
        settings.set_level(PresenceLevel::Custom);
        use_cards(settings, &[&chill, &friends, &maining], "Chill");
    });
    let mut app = bench.app();
    let now = now_millis();
    let kept = |bench: &Bench, at: usize| {
        let card = cards::read(&bench.on_disk()).mine[at].clone();
        (card.line_one, card.phrase.map(|phrase| phrase.words))
    };
    app.game_seen(Some(game(7)), now);
    assert_eq!(
        bench.last_card().unwrap()["details"],
        "Chill night · In Menus"
    );
    // A command given just before the game closes is not written over.
    bench.settings(|settings| settings.set_power(true));
    app.game_seen(None, now + 60_000);
    assert_eq!(kept(&bench, 0), (vec![LineOne::Name], None));
    assert_eq!(
        kept(&bench, 1).1,
        Some(PhraseWords::WithFriends),
        "only the card in use"
    );
    let shelf = cards::read(&bench.on_disk());
    assert_eq!(shelf.chosen, shelf.mine[0].id);
    assert_eq!(bench.on_disk().value("discordPresence"), Some(&json!(true)));
    // Tomorrow's game: nothing of tonight on it.
    app.game_seen(Some(game(8)), now + 120_000);
    assert_eq!(bench.last_card().unwrap()["details"], "In Menus");
    // At any level, and with the rest of Line 1 kept (the card is the chosen one though Full shows Default).
    app.obey(Command::ChooseCard("friends".into()), now + 121_000);
    app.obey(Command::SetLevel(PresenceLevel::Full), now + 122_000);
    app.game_seen(None, now + 180_000);
    assert_eq!(kept(&bench, 1), (vec![LineOne::PlaceOnly], None));
    // A phrase that isn't about tonight stays, and so does a ready-made card.
    app.obey(Command::ChooseCard("maining".into()), now + 181_000);
    app.game_seen(Some(game(9)), now + 240_000);
    app.game_seen(None, now + 300_000);
    assert_eq!(
        kept(&bench, 2),
        (vec![LineOne::Phrase], Some(PhraseWords::Flexing))
    );
    app.obey(Command::ChooseCard("default".into()), now + 301_000);
    let before = cards::read(&bench.on_disk());
    app.game_seen(Some(game(10)), now + 360_000);
    app.game_seen(None, now + 420_000);
    assert_eq!(cards::read(&bench.on_disk()), before);
}

/// Swift: Calendar.current.firstWeekday. The week starts on the system's day unless the settings name one, and a
/// change of either while this runs is followed at the next look.
#[test]
fn the_weeks_first_day_is_the_systems_unless_the_settings_name_one() {
    let bench = Bench::new("app-week");
    let now = now_millis();
    // The night this is (a game at 1 am is the evening before): a week from this day began today, and a week from
    // tomorrow's day six days ago.
    let today = CareerHistory::night(now, &Calendar::utc()).weekday();
    let tomorrow = today.wrapping_add(1);
    lock(&bench.days).1 = today;
    let mut week = own_card("Week");
    week.line_two = vec![CardLine::new(CardPiece::Tonight(TonightLine::Week))];
    bench.settings(|settings| {
        settings.set_level(PresenceLevel::Custom);
        use_cards(settings, &[&week], "Week");
    });
    let mut app = bench.app();
    // Three hours played a day ago.
    app.career.session_ended_now(PlayedRun {
        start: now - 28 * HOUR,
        end: now - 25 * HOUR,
        matches: Some(2),
        slept: None,
    });
    app.game_seen(Some(game(7)), now);
    assert_eq!(app.first_weekday, today);
    assert_eq!(bench.line_two(), None, "the week began today");
    // Nothing changed: the card isn't built again.
    let sent = bench.sent();
    app.look_around(now + 3_000);
    assert_eq!(bench.sent(), sent);
    // The system's week starts on another day now.
    lock(&bench.days).1 = tomorrow;
    app.look_around(now + 6_000);
    let played = Some("This week · 3h played".to_string());
    assert_eq!(
        (app.first_weekday, bench.line_two()),
        (tomorrow, played.clone())
    );
    assert_eq!(bench.sent(), sent + 1);
    // A day named in the settings is the player's own, whatever the system says.
    bench.settings(|settings| settings.set_first_weekday(today));
    app.look_around(now + 9_000);
    assert_eq!((app.first_weekday, bench.line_two()), (today, None));
    lock(&bench.days).1 = today.wrapping_add(2);
    app.look_around(now + 12_000);
    assert_eq!((app.first_weekday, bench.line_two()), (today, None));
    // No day named any more: the system's again.
    bench.settings(|settings| settings.set_value(settings::key::FIRST_WEEKDAY, None));
    app.look_around(now + 15_000);
    assert_eq!(app.first_weekday, today.wrapping_add(2));
    assert_eq!(bench.line_two(), played);
    // For the command line's export, which has no app to ask: the same rule, with the computer's own day.
    let mut settings = Settings::in_memory();
    assert_eq!(
        first_weekday(&settings),
        crate::time::system_first_weekday()
    );
    settings.set_first_weekday(Weekday::Saturday);
    assert_eq!(first_weekday(&settings), Weekday::Saturday);
}

/// Swift: Calendar.current for each card. The system's time zone changes while this runs (a flight, a zone set by
/// hand): this week, tonight and today are the new zone's from the next look on.
#[test]
fn the_time_zone_is_followed_while_running() {
    let bench = Bench::new("app-zone");
    let now = now_millis();
    let (here, there) = (TimeZone::UTC, TimeZone::fixed(jiff::tz::offset(14)));
    let started = |zone: &TimeZone| {
        let calendar = Calendar::new(zone.clone(), Weekday::Monday);
        CareerHistory::week(now, &calendar).unwrap().start
    };
    // The two zones' weeks start ten hours apart at least. Three hours played from the earlier start are this
    // week's in that zone, and last week's in the other.
    let from = started(&here).min(started(&there));
    assert!((started(&here) - started(&there)).abs() >= 10 * HOUR);
    let line =
        |zone: &TimeZone| (started(zone) == from).then(|| "This week · 3h played".to_string());
    let mut week = own_card("Week");
    week.line_two = vec![CardLine::new(CardPiece::Tonight(TonightLine::Week))];
    bench.settings(|settings| {
        settings.set_level(PresenceLevel::Custom);
        use_cards(settings, &[&week], "Week");
    });
    let mut app = bench.app();
    app.career.session_ended_now(PlayedRun {
        start: from,
        end: from + 3 * HOUR,
        matches: Some(2),
        slept: None,
    });
    app.game_seen(Some(game(7)), now);
    assert_eq!(bench.line_two(), line(&here));
    let sent = bench.sent();
    app.look_around(now + 3_000);
    assert_eq!(bench.sent(), sent, "the same zone: nothing is built again");
    lock(&bench.days).0 = there.clone();
    app.look_around(now + 6_000);
    assert_eq!(app.zone, there);
    assert_eq!(bench.line_two(), line(&there));
    assert_eq!(bench.sent(), sent + 1);
    app.look_around(now + 9_000);
    assert_eq!(bench.sent(), sent + 1);
    lock(&bench.days).0 = here.clone();
    app.look_around(now + 12_000);
    assert_eq!(bench.line_two(), line(&here));
}

/// Discord names the account signed in between two looks at the settings file: what a command wrote there since
/// isn't written over, and the salt the account was scrambled with is kept with it.
#[test]
fn signing_in_keeps_what_the_file_holds() {
    let bench = Bench::new("app-signed-in");
    bench.settings(|settings| settings.set_battle_tag(TAG));
    let mut app = bench.app();
    let now = now_millis();
    settle(&mut app);
    // The command line's `level full`, and READY before the next look.
    bench.settings(|settings| settings.set_level(PresenceLevel::Full));
    app.handle(Event::SignedIn(Some("one".into())), now);
    let kept = bench.on_disk();
    assert_eq!(
        (kept.level(), kept.discord_account()),
        (PresenceLevel::Full, Some("one"))
    );
    assert_eq!(app.state().level, PresenceLevel::Full);
    app.look_around(now + 3_000);
    assert_eq!(app.state().level, PresenceLevel::Full);
    settle(&mut app);
    // The settings file is replaced while this runs (removed, then `tag` again): the account is kept with the
    // salt Discord's connection has scrambled it with since the start, not left for the next start to make one.
    app.salt = Some("THE-SALT".into());
    std::fs::remove_file(bench.paths().settings_file()).unwrap();
    bench.settings(|settings| settings.set_battle_tag(TAG));
    app.handle(Event::SignedIn(Some("one".into())), now + 4_000);
    let mut kept = bench.on_disk();
    assert_eq!(kept.discord_account(), Some("one"));
    assert_eq!(kept.account_salt(), "THE-SALT");
    assert!(!kept.changed(), "the salt was in the file");
    settle(&mut app);
}

/// A settings file that can't be read while this runs changes nothing: the settings from before stay, and it is
/// said once, by the files' names alone. The command line says it too.
#[test]
fn a_settings_file_that_cant_be_read_is_said() {
    let bench = Bench::new("app-unreadable");
    bench.settings(|settings| {
        settings.set_level(PresenceLevel::Full);
        settings.set_battle_tag(TAG);
    });
    let mut app = bench.app();
    let now = now_millis();
    app.game_seen(Some(game(7)), now);
    settle(&mut app);
    assert_eq!(bench.last_card().unwrap()["details"], "pyxee · In Menus");
    let (file, sent) = (bench.paths().settings_file(), bench.sent());
    let aside = file.with_file_name("settings.unreadable.json");
    // A slip of the hand: a comma too many.
    let good = std::fs::read_to_string(&file).unwrap();
    let broken = good.trim_end().trim_end_matches('}').to_string() + ",}";
    std::fs::write(&file, &broken).unwrap();
    app.look_around(now + 3_000);
    app.look_around(now + 6_000);
    settle(&mut app);
    let state = app.state();
    assert_eq!(state.level, PresenceLevel::Full);
    assert!(state.profile.battle_tag_set && state.game);
    assert_eq!(bench.sent(), sent, "the card stays as it was");
    assert_eq!(std::fs::read_to_string(&aside).unwrap(), broken);
    // And they are in the file again, for the next command to read.
    let kept = bench.on_disk();
    assert_eq!(
        (kept.level(), kept.battle_tag(), kept.trouble()),
        (PresenceLevel::Full, TAG, None)
    );
    let said = "settings.json could not be read and was set aside as settings.unreadable.json; the settings \
                from before stay";
    assert_eq!(bench.noted(said), 1);
    assert_eq!(bench.noted("the level changed"), 0);
    // Mended: read as any change.
    std::fs::write(&file, good.replace("\"full\"", "\"live\"")).unwrap();
    app.look_around(now + 9_000);
    assert_eq!(app.state().level, PresenceLevel::Live);
    // There, but not to be read (a folder in its place): said once, however often it is looked at.
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    app.look_around(now + 12_000);
    std::fs::create_dir(file.join("inside")).unwrap();
    app.look_around(now + 15_000);
    app.look_around(now + 18_000);
    let said =
        "settings.json could not be read, and is left as it is; the settings from before stay";
    assert_eq!(bench.noted(said), 1);
    assert_eq!(app.state().level, PresenceLevel::Live);
    assert!(app.state().profile.battle_tag_set);
    // Nothing told has the folder in it.
    let home = bench.folder.path("").to_string_lossy().into_owned();
    let notes = lock(&bench.notes).join("\n");
    assert!(
        !notes.contains(home.trim_end_matches(['/', '\\'])),
        "{notes}"
    );
    drop(app);
    std::fs::remove_dir_all(&file).unwrap();

    // The command line, which reads the file for the first time: a change says the file was set aside, and that
    // a new one is started; status says it too.
    let run = |action: &crate::cli::Action| {
        let mut out = Vec::new();
        crate::cli::execute(action, &bench.paths(), &mut out)
            .map(|()| String::from_utf8(out).unwrap())
    };
    let aside_said =
        "settings.json could not be read and was set aside as settings.unreadable.json";
    std::fs::write(&file, &broken).unwrap();
    assert_eq!(
        run(&crate::cli::Action::Power(false)).unwrap(),
        format!("{aside_said}; a new one is started.\nThe card is off.\n")
    );
    assert_eq!(
        run(&crate::cli::Action::Power(true)).unwrap(),
        "The card is on.\n"
    );
    // A command that can't be done still says what became of the file.
    std::fs::write(&file, &broken).unwrap();
    let problem = run(&crate::cli::Action::Tag(Some("pyxee".into()))).unwrap_err();
    assert!(problem.ends_with(&format!("({aside_said})")), "{problem}");
    std::fs::write(&file, &broken).unwrap();
    let status = run(&crate::cli::Action::Status).unwrap();
    assert_eq!(
        status.lines().last(),
        Some(format!("{aside_said}.").as_str())
    );
    assert!(!run(&crate::cli::Action::Status)
        .unwrap()
        .contains("could not be read"));
    // And a run that starts with such a file says it as it starts.
    std::fs::write(&file, &broken).unwrap();
    lock(&bench.notes).clear();
    let app = bench.app();
    assert_eq!(bench.noted(aside_said), 1);
    assert_eq!(app.state().level, PresenceLevel::Live);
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
    let second = App::with(bench.setup(None), bench.parts(Os::Linux, Watch::Told));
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
    let parts = bench.parts(Os::Linux, Watch::Assumed(game(7)));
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

/// Swift: the game's process ending takes the card down at once. Here the loop looks at a game it follows on every
/// pass: the card is down within about a second at every level (Basic reads no log, and still wakes for this),
/// and what the game wrote as it closed makes no card after it is gone.
#[test]
fn the_card_comes_down_as_the_game_closes() {
    const MATE: &str = "#=[VC] MemberAdded 603564719 23f9aaaf 0d4cbeb2@4a95b6d2 22f891df false";
    const JOINED: &str = "==[VC] Notified Lobby of Active channel NONE -> TEAM";
    for level in [PresenceLevel::Normal, PresenceLevel::Live] {
        let bench = Bench::new("app-closing");
        let log = bench.log("Overwatch.log");
        let mut setup = bench.setup(Some(log.clone()));
        setup.level = Some(level);
        let running = Arc::new(Mutex::new(Some(game(7))));
        let asked = running.clone();
        let watch = Watch::Asked(Box::new(move || *lock(&asked)));
        let app = App::with(setup, bench.parts(Os::Linux, watch)).unwrap();
        let remote = app.remote();
        let closed: Arc<Mutex<Option<Instant>>> = Arc::default();
        let (at, up) = (closed.clone(), bench.cards.clone());
        // Between two of the three-second looks, a little after the card went up: the game's last lines (a team
        // channel joined long enough ago to be a match at once), and it is gone.
        let closing = std::thread::spawn(move || {
            while lock(&up).is_empty() {
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(400));
            let mut file = std::fs::OpenOptions::new().append(true).open(log).unwrap();
            let time = stamp(now_millis() - 20_000);
            for line in [MATE, JOINED] {
                write!(
                    file,
                    "[1752] [ALW] [VoiceChat] [External(0)] [External()] [{time}]: {line}\r\n"
                )
                .unwrap();
            }
            drop(file);
            *lock(&at) = Some(Instant::now());
            *lock(&running) = None;
        });
        let mut down = None;
        app.run(|state| {
            if !state.game && down.is_none() {
                down = Some(Instant::now());
                remote.send(Command::Quit);
            }
        });
        closing.join().unwrap();
        let late = down.unwrap().duration_since(lock(&closed).unwrap());
        assert!(
            late < Duration::from_millis(1_900),
            "{level:?}: down {late:?} after the game closed"
        );
        let cards = lock(&bench.cards);
        let details: Vec<Option<&str>> = cards
            .iter()
            .map(|card| card.as_ref().and_then(|card| card["details"].as_str()))
            .collect();
        let menus = (level == PresenceLevel::Live).then_some("In Menus");
        assert_eq!(details, [menus, None], "{level:?}");
        assert!(cards[0].is_some() && cards[1].is_none(), "{level:?}");
    }
}
