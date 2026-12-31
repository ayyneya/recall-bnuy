//! The profile's tests (Swift: CareerProfileTests' lookUps, anotherTag, keptRecords, switching, doubtfulReads and
//! the lookups of sameName). OverFast is a fake that counts what is asked; the answers are shaped like OverFast's
//! own, with made-up players.

use super::*;
use crate::career::history::HeroHours;
use crate::career::model::{Role, Tally, COMPETITIVE, QUICKPLAY};
use crate::http::FetchError;
use crate::paths::TempFolder;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::AtomicI64;
use std::time::Duration;

const BASE: &str = "https://overfast.test";
/// 2027-01-15T08:00:00Z.
const T0: Millis = 1_800_000_000_000;
const HEROES: &str = "/heroes";

fn at(minutes: f64) -> Millis {
    T0 + (minutes * 60_000.0).round() as Millis
}
/// The profile's own time, in seconds.
fn seconds(time: Millis) -> i64 {
    time / 1000
}
fn bytes(value: Value) -> Vec<u8> {
    serde_json::to_vec(&value).unwrap()
}
fn times(entries: &[(&str, i64)]) -> BTreeMap<String, i64> {
    let named = entries.iter().map(|(key, value)| (key.to_string(), *value));
    named.collect()
}
fn run(start: Millis, end: Millis, matches: Option<i64>) -> PlayedRun {
    PlayedRun {
        start,
        end,
        matches,
        slept: None,
    }
}

type Ranked = Option<(&'static str, i64)>;
/// The ranks of Swift's test `summary` when none are given: Tank and 6v6.
const TANK: Ranked = Some(("emerald", 1));
const OPEN: Ranked = Some(("gold", 2));

/// A summary shaped like OverFast's own (Swift's test `summary`).
fn summary_of(updated: i64, season: i64, tank: Ranked, open: Ranked) -> Vec<u8> {
    let mut pc = json!({"season": season, "damage": null, "support": null});
    for (role, rank) in [("tank", tank), ("open", open)] {
        pc[role] = rank.map_or(Value::Null, |(division, tier)| {
            json!({
                "division": division, "tier": tier,
                "rank_icon": format!("https://static.playoverwatch.com/rank/{division}.png"),
                "role_icon": format!("https://x/{role}.svg")
            })
        });
    }
    bytes(json!({
        "username": "Player", "avatar": "https://x/avatar.png", "namecard": "https://x/card.png",
        "title": "Shieldbreaker", "endorsement": {"level": 4, "frame": "https://x/4.svg"},
        "competitive": {"pc": pc, "console": null}, "last_updated_at": updated
    }))
}
fn summary(updated: i64) -> Vec<u8> {
    summary_of(updated, 25, TANK, OPEN)
}

/// One mode's career stats, as OverFast nests them (Swift's test `Mode` and `career`).
#[derive(Default)]
struct Mode {
    played: i64,
    won: i64,
    lost: i64,
    elims: i64,
    deaths: i64,
    healing: i64,
    bests: Vec<(&'static str, i64)>,
    heroes: Vec<(&'static str, i64)>,
}
fn mode(played: i64, won: i64, lost: i64, heroes: &[(&'static str, i64)]) -> Mode {
    Mode {
        played,
        won,
        lost,
        heroes: heroes.to_vec(),
        ..Mode::default()
    }
}
fn category(name: &str, values: &[(&str, i64)]) -> Value {
    let stats: Vec<Value> = values
        .iter()
        .map(|(key, value)| json!({"key": key, "label": key, "value": value}))
        .collect();
    json!({"category": name, "stats": stats})
}
fn career(mode: &Mode) -> Value {
    let time = mode.heroes.iter().map(|(_, time)| time).sum();
    let game = [
        ("games_played", mode.played),
        ("games_won", mode.won),
        ("games_lost", mode.lost),
        ("time_played", time),
    ];
    let combat = [
        ("eliminations", mode.elims),
        ("deaths", mode.deaths),
        ("hero_damage_done", 0),
        ("damage_done", 0),
    ];
    let mut stats = json!({"all-heroes": [
        category("game", &game),
        category("combat", &combat),
        category("assists", &[("healing_done", mode.healing)]),
        category("best", &mode.bests),
    ]});
    for (hero, time) in &mode.heroes {
        stats[hero] = json!([category(
            "game",
            &[("time_played", *time), ("games_played", 1)]
        )]);
    }
    json!({"career_stats": stats, "heroes_comparisons": {}})
}
/// The whole profile; a mode that is none comes as null, as OverFast answers for one never played.
fn whole_profile(competitive: &Mode, quickplay: Option<&Mode>) -> Vec<u8> {
    let quickplay = quickplay.map_or(Value::Null, career);
    bytes(json!({
        "summary": {},
        "stats": {"pc": {"competitive": career(competitive), "quickplay": quickplay}, "console": null}
    }))
}
fn hero_list() -> Vec<u8> {
    bytes(json!([
        {"key": "ana", "name": "Ana", "portrait": "https://x/ana.png", "role": "support"},
        {"key": "reinhardt", "name": "Reinhardt", "portrait": "https://x/rein.png", "role": "tank"},
        {"key": "juno", "name": "Juno", "portrait": "https://x/juno.png", "role": "support"}
    ]))
}
fn not_found() -> Response {
    Response::new(404, bytes(json!({"error": "Player not found"})))
}

/// OverFast, played by the test: answers by path, and remembers what was asked.
#[derive(Default)]
struct FakeOverFast {
    asked: Mutex<Vec<(String, Duration)>>,
    answers: Mutex<HashMap<String, Response>>,
    /// How much had been asked each time it was told to rest.
    rested: Mutex<Vec<usize>>,
}

impl FakeOverFast {
    /// The paths asked (and what follows them), in order, as Swift's URL reads a path: "|" for "%7C".
    fn requests(&self) -> Vec<String> {
        let asked = lock(&self.asked);
        asked.iter().map(|(path, _)| path.clone()).collect()
    }
    fn count(&self) -> usize {
        lock(&self.asked).len()
    }
    /// The last `count` asked.
    fn last(&self, count: usize) -> Vec<String> {
        let all = self.requests();
        all[all.len() - count..].to_vec()
    }
    fn answer(&self, path: &str, answer: Response) {
        lock(&self.answers).insert(path.to_string(), answer);
    }
    fn ok(&self, path: &str, body: Vec<u8>) {
        self.answer(path, Response::new(200, body));
    }
    /// No answer at all from there.
    fn down(&self, path: &str) {
        lock(&self.answers).remove(path);
    }
}

impl Fetch for FakeOverFast {
    fn get(&self, url: &str, timeout: Duration) -> Result<Response, FetchError> {
        let path = url.strip_prefix(BASE).unwrap_or(url).replace("%7C", "|");
        lock(&self.asked).push((path.clone(), timeout));
        let answer = lock(&self.answers).get(&path).cloned();
        // As the real one's words can: the address is in them.
        answer.ok_or_else(|| FetchError::NoAnswer(format!("{url}: connection refused")))
    }

    fn rest(&self) {
        let asked = self.count();
        lock(&self.rested).push(asked);
    }
}

/// A test's own OverFast, clock and folder.
struct Bench {
    folder: TempFolder,
    fake: Arc<FakeOverFast>,
    time: Arc<AtomicI64>,
}

impl Bench {
    fn new(name: &str) -> Self {
        let bench = Self {
            folder: TempFolder::new(name),
            fake: Arc::default(),
            time: Arc::new(AtomicI64::new(T0)),
        };
        bench.fake.ok(HEROES, hero_list());
        bench
    }
    /// Where the profile's records are kept.
    fn file(&self) -> PathBuf {
        self.folder.path("ow-presence/career-profile.json")
    }
    fn clock(&self) -> Clock {
        let time = self.time.clone();
        Arc::new(move || time.load(Ordering::SeqCst))
    }
    /// A profile on the bench's file (Swift: on the test's settings), with a history in memory.
    fn profile(&self) -> CareerProfile {
        self.profile_with(Some(BASE), Some(self.file()), memory())
    }
    fn profile_with(
        &self,
        base: Option<&str>,
        path: Option<PathBuf>,
        history: Arc<CareerHistoryStore>,
    ) -> CareerProfile {
        CareerProfile::with_clock(base, path, history, self.fake.clone(), self.clock()).unwrap()
    }
    /// What the file keeps under a key.
    fn on_disk(&self, key: &str) -> Option<Value> {
        let data = std::fs::read(self.file()).ok()?;
        let kept: Value = serde_json::from_slice(&data).ok()?;
        kept.get(key).cloned()
    }
    /// Waits for one lookup's answer, the clock moved to `now`.
    fn look(
        &self,
        profile: &CareerProfile,
        tag: &str,
        now: Millis,
    ) -> (Status, Option<CareerCard>) {
        self.time.store(now, Ordering::SeqCst);
        let (done, wait) = mpsc::channel();
        profile.look_up(tag, move |status, card| {
            let _ = done.send((status, card));
        });
        wait.recv_timeout(LONG).expect("the look's answer")
    }
    /// Waits until the profile's thread has done what was asked before (a tag that isn't one asks nothing).
    fn settle(&self, profile: &CareerProfile) {
        let (done, wait) = mpsc::channel();
        profile.look_up("Player", move |status, _| {
            let _ = done.send(status);
        });
        wait.recv_timeout(LONG).expect("the thread's answer");
    }
    fn kept(
        &self,
        profile: &CareerProfile,
        tag: &str,
    ) -> (Status, Option<CareerCard>, Option<Millis>) {
        let (done, wait) = mpsc::channel();
        profile.kept(tag, move |status, card, asked| {
            let _ = done.send((status, card, asked));
        });
        wait.recv_timeout(LONG).expect("what was kept")
    }
}

/// Far longer than anything here takes: a test that waits this long has failed.
const LONG: Duration = Duration::from_secs(30);

/// A history in memory only.
fn memory() -> Arc<CareerHistoryStore> {
    Arc::new(CareerHistoryStore::new(None))
}

fn rank_of(card: &Option<CareerCard>) -> Option<&CareerRank> {
    card.as_ref()?.rank()
}
fn last_of(card: &Option<CareerCard>) -> Option<&LastSession> {
    card.as_ref()?.last.as_ref()
}
fn games(card: &Option<CareerCard>, mode: &str) -> Option<i64> {
    Some(card.as_ref()?.totals.get(mode)?.games.played)
}

// Swift: CareerProfileTests.lookUps.

#[test]
fn look_ups() {
    let bench = Bench::new("profile-looks");
    let fake = &bench.fake;
    let profile = bench.profile();
    let (summary_path, whole) = ("/players/Player-1234/summary", "/players/Player-1234");
    let tank = |division: &'static str, tier: i64| Some((division, tier));
    let answer = |updated: i64, played: i64, won: i64, rank: Ranked| {
        fake.ok(summary_path, summary_of(updated, 25, rank, OPEN));
        let competitive = Mode {
            elims: played * 10,
            deaths: played * 3,
            healing: played * 1000,
            ..mode(played, won, played - won, &[("reinhardt", played * 600)])
        };
        let quickplay = mode(10, 5, 5, &[("juno", 6000)]);
        fake.ok(whole, whole_profile(&competitive, Some(&quickplay)));
    };
    let history = || profile.history().current();

    // A tag that isn't one is never sent.
    assert_eq!(bench.look(&profile, "Player", T0).0, Status::InvalidTag);
    assert!(fake.requests().is_empty());
    // The first look: the summary, the hero list (for the pictures), and the whole profile to tell the next session
    // by. No session yet.
    answer(100, 20, 10, TANK);
    let (status, card) = bench.look(&profile, "Player#1234", T0);
    assert_eq!(fake.requests(), [summary_path, HEROES, whole]);
    let shown = card.as_ref().unwrap();
    assert_eq!(
        shown.heroes["reinhardt"].name, "Reinhardt",
        "the heroes' names and portraits from the first look"
    );
    assert_eq!(status, Status::Found(rank_of(&card).cloned()));
    assert_eq!(rank_of(&card).map(|rank| rank.role), Some(Role::Tank));
    assert_eq!(shown.last, None);
    assert_eq!(shown.identity.as_ref().unwrap().name, "Player");
    assert_eq!(
        shown.page.as_deref(),
        Some("https://overwatch.blizzard.com/en-us/career/Player-1234/")
    );
    assert_eq!(profile.last_code(), Some(200));
    let hours = HeroHours {
        heroes: times(&[("reinhardt", 12000), ("juno", 6000)]),
        seen_games: times(&[(COMPETITIVE, 20), (QUICKPLAY, 10)]),
        seen: BTreeMap::from([
            (COMPETITIVE.to_string(), times(&[("reinhardt", 12000)])),
            (QUICKPLAY.to_string(), times(&[("juno", 6000)])),
        ]),
        roles: Some(times(&[("tank", 12000), ("support", 6000)])),
        ..HeroHours::new(T0)
    };
    assert_eq!(
        history().hours,
        Some(hours),
        "the hours are counted from the first look's totals, each in its hero's role"
    );
    // Within ten minutes nothing is asked: the same answer, from what was kept.
    let (_, card) = bench.look(&profile, "Player#1234", at(9.0));
    assert_eq!(fake.count(), 3);
    assert_eq!(rank_of(&card).map(|rank| rank.role), Some(Role::Tank));
    // Later, an unchanged profile asks the summary only.
    let (_, card) = bench.look(&profile, "Player#1234", at(11.0));
    assert_eq!((fake.count(), last_of(&card)), (4, None));
    assert_eq!(
        history().hours.as_ref().unwrap().heroes,
        times(&[("reinhardt", 12000), ("juno", 6000)]),
        "an unchanged profile adds no hours"
    );
    // The game ran twice meanwhile; the log saw 3 matches, then 1.
    profile.session_ended(run(at(12.0), at(14.0), Some(3)));
    profile.session_ended(run(at(15.0), at(18.0), Some(1)));
    bench.settle(&profile);
    let matches: Vec<Option<i64>> = history().runs.iter().map(|run| run.matches).collect();
    assert_eq!(
        matches,
        [Some(3), Some(1)],
        "every run goes into the history"
    );
    // The profile changed (three Competitive games, up a tier): the session is told; the hero list is still fresh.
    answer(200, 23, 12, tank("diamond", 5));
    let (_, card) = bench.look(&profile, "Player#1234", at(22.0));
    assert_eq!(fake.last(2), [summary_path, whole]);
    assert_eq!(fake.count(), 6);
    let shown = card.as_ref().unwrap();
    let last = shown.last.as_ref().unwrap();
    assert_eq!(last.competitive, Tally::new(3, 2, 1));
    assert_eq!(
        (last.other, last.hero.as_deref()),
        (Some(1), Some("reinhardt"))
    );
    assert_eq!(shown.hero.as_ref().unwrap().name, "Reinhardt");
    assert_eq!(last.rank.as_ref().unwrap().division, "diamond");
    assert!(last.promoted);
    // The change goes into the history at the profile's own time (when the game closed), with the totals and
    // heroes on the card.
    let kept = history();
    let changes: Vec<Millis> = kept.changes.iter().map(|change| change.at).collect();
    assert_eq!(changes, [200_000]);
    assert_eq!(kept.changes[0].heroes, times(&[("reinhardt", 1800)]));
    assert_eq!(kept.looked, Some(at(22.0)));
    assert_eq!(kept.season_peak[0].division, "diamond");
    assert_eq!(kept.changes[0].rank_steps, Some(1));
    assert_eq!(
        kept.changes[0].rank_moves,
        Some(times(&[("tank", 1)])),
        "each role's move is kept with the change"
    );
    assert_eq!(games(&card, COMPETITIVE), Some(23));
    assert_eq!(shown.heroes["reinhardt"].role, Some(Role::Tank));
    let hours = kept.hours.as_ref().unwrap();
    assert_eq!(
        (&hours.heroes, hours.since),
        (&times(&[("reinhardt", 13800), ("juno", 6000)]), T0),
        "a change adds its hours"
    );
    // Kept across restarts of the program: a new profile on the same file knows it, and asks nothing yet.
    let again = bench.profile();
    let (_, card) = bench.look(&again, "Player#1234", at(25.0));
    assert_eq!(fake.count(), 6);
    assert_eq!(last_of(&card).map(LastSession::played), Some(4));
    // A session the log wasn't read in (Normal): the next session's other modes can't be told. The hero list is
    // kept a week.
    again.session_ended(run(at(26.0), at(30.0), None));
    again.session_ended(run(at(31.0), at(35.0), Some(5)));
    bench.settle(&again);
    answer(300, 24, 12, TANK);
    let (_, card) = bench.look(&again, "Player#1234", at(40.0));
    assert_eq!(fake.count(), 8);
    let last = last_of(&card).unwrap();
    assert_eq!((last.competitive.played, last.other), (1, None));

    // A player found before that OverFast can't find now (Blizzard's page failing): its wait is kept, nothing is
    // asked before it, and the card keeps what it had.
    let missing = bytes(json!({"error": "Player not found", "retry_after": 5400}));
    fake.answer(summary_path, Response::new(404, missing));
    for minutes in [60.0, 69.0] {
        let (status, card) = bench.look(&profile, "Player#1234", at(minutes));
        assert_eq!((status, fake.count()), (Status::Unavailable, 10));
        assert_eq!(rank_of(&card).map(|rank| rank.role), Some(Role::Tank));
    }
    // Too many asks (OverFast's or Blizzard's): its Retry-After (ten minutes at most), and nothing before it.
    let busy = Response::new(503, "").with_header("Retry-After", "3600");
    fake.answer(summary_path, busy);
    let (status, _) = bench.look(&profile, "Player#1234", at(151.0));
    assert_eq!((status, fake.count()), (Status::Unavailable, 11));
    let (status, card) = bench.look(&profile, "Player#1234", at(160.0));
    assert_eq!((status, fake.count()), (Status::Unavailable, 11));
    assert_eq!(
        rank_of(&card).map(|rank| rank.role),
        Some(Role::Tank),
        "what was kept still shows"
    );
    // A server error, or no answer: asked again at the next lookup after ten minutes, never in a loop.
    fake.answer(summary_path, Response::new(500, ""));
    let (status, _) = bench.look(&profile, "Player#1234", at(212.0));
    assert_eq!((status, fake.count()), (Status::Unavailable, 12));
    assert_eq!(profile.last_code(), Some(500));
    // No answer at all isn't a look: nothing counted as asked, so the next chance asks again.
    fake.down(summary_path);
    let (status, _) = bench.look(&profile, "Player#1234", at(223.0));
    assert_eq!((status, fake.count()), (Status::Unreachable, 13));
    assert_eq!(profile.last_code(), Some(500));
    let (status, _) = bench.look(&profile, "Player#1234", at(223.1));
    assert_eq!((status, fake.count()), (Status::Unreachable, 14));
    // Another BattleTag found starts over: what was kept of the last player goes, this computer's runs stay. A
    // whole profile that didn't come leaves the totals to be taken next time, and the summary still shows.
    let (other_summary, other_whole) = ("/players/Other-5678/summary", "/players/Other-5678");
    let other = |updated: i64, rank: Ranked| {
        fake.ok(other_summary, summary_of(updated, 25, rank, None));
    };
    other(300, None);
    let (status, card) = bench.look(&profile, "Other#5678", at(224.0));
    let shown = card.as_ref().unwrap();
    assert_eq!(status, Status::Found(None));
    assert!(shown.ranks.is_empty() && shown.last.is_none());
    assert_eq!(fake.count(), 17, "its own hero list");
    let kept = history();
    assert!(kept.changes.is_empty());
    assert_eq!(
        (kept.season, kept.runs.len()),
        (Some(25), 2),
        "this computer's runs stay"
    );
    assert_eq!(kept.hours, None, "another player's hours start over");
    let once = mode(1, 1, 0, &[]);
    fake.ok(other_whole, whole_profile(&once, Some(&once)));
    let (_, card) = bench.look(&profile, "Other#5678", at(235.0));
    assert_eq!(
        (fake.count(), last_of(&card)),
        (19, None),
        "the totals are taken now, there being none before"
    );
    // A changed profile whose whole didn't come: its ranks wait for it, so the next look still tells the move.
    other(300, tank("gold", 1));
    let (_, card) = bench.look(&profile, "Other#5678", at(246.0));
    assert_eq!(fake.count(), 20);
    assert_eq!(
        rank_of(&card).map(|rank| rank.division.as_str()),
        Some("gold"),
        "an unchanged profile's ranks are taken"
    );
    other(400, tank("platinum", 5));
    fake.down(other_whole);
    let (_, card) = bench.look(&profile, "Other#5678", at(257.0));
    assert_eq!(
        history().looked,
        Some(at(246.0)),
        "ranks not taken: the rank's age isn't reset"
    );
    assert_eq!(fake.count(), 22);
    assert_eq!(
        rank_of(&card).map(|rank| rank.division.as_str()),
        Some("gold")
    );
    fake.ok(other_whole, whole_profile(&mode(2, 2, 0, &[]), Some(&once)));
    let (_, card) = bench.look(&profile, "Other#5678", at(268.0));
    assert_eq!(fake.count(), 24);
    let last = last_of(&card).unwrap();
    assert_eq!(last.rank.as_ref().unwrap().division, "platinum");
    assert!(last.promoted);
    // A Retry-After that isn't a time waits ten minutes at most, and the record is kept.
    let busy = Response::new(429, "").with_header("Retry-After", "inf");
    fake.answer(other_summary, busy);
    let (status, _) = bench.look(&profile, "Other#5678", at(279.0));
    assert_eq!(status, Status::Unavailable);
    assert_eq!(profile.last_code(), Some(429));
    bench.look(&profile, "Other#5678", at(289.0));
    assert_eq!(fake.count(), 26, "asked again after ten minutes");
    // The computer's clock set back: its wait is twenty minutes off and its last look in the future, so it asks.
    other(400, tank("platinum", 5));
    bench.look(&profile, "Other#5678", at(279.0));
    assert_eq!(fake.count(), 27, "asked again");
    // Erased as the program quits: the profile and the history go at once, without waiting on the profile's
    // thread.
    assert!(bench.on_disk("careerProfile").is_some());
    assert_ne!(*history(), CareerHistory::default());
    profile.erase_now();
    assert_eq!(bench.on_disk("careerProfile"), None);
    assert!(!bench.file().exists());
    assert_eq!(*history(), CareerHistory::default());
}

// Swift: CareerProfileTests.anotherTag.

/// A BattleTag that isn't found (a typo) or a Remove forgets nothing; another player found does.
#[test]
fn another_tag() {
    let bench = Bench::new("profile-tag");
    let fake = &bench.fake;
    let profile = bench.profile();
    let history = || profile.history().current();
    fake.ok("/players/Player-1234/summary", summary(100));
    let competitive = mode(20, 10, 10, &[("reinhardt", 12000)]);
    let quickplay = mode(10, 5, 5, &[]);
    fake.ok(
        "/players/Player-1234",
        whole_profile(&competitive, Some(&quickplay)),
    );
    bench.look(&profile, "Player#1234", at(0.0));
    let kept = history();
    assert!(kept.hours.is_some());
    assert_eq!((kept.season, fake.count()), (Some(25), 3));
    fake.answer("/players/Typo-1234/summary", not_found());
    let (status, card) = bench.look(&profile, "Typo#1234", at(1.0));
    assert_eq!(card, None);
    assert_eq!(history(), kept, "a typo forgets nothing");
    assert_eq!(profile.last_code(), Some(404));
    assert!(matches!(status, Status::NotFound { .. }), "{status:?}");
    // Other capitals are another player to OverFast: asked, and nothing is forgotten when it isn't found.
    fake.answer("/players/player-1234/summary", not_found());
    let (_, card) = bench.look(&profile, "player#1234", at(3.0));
    assert_eq!((card, fake.count()), (None, 7), "{:?}", fake.requests());
    assert_eq!(history(), kept);
    // The right capitals again: what was kept, without asking again yet.
    let (_, card) = bench.look(&profile, "Player#1234", at(5.0));
    assert_eq!(
        rank_of(&card).map(|rank| rank.division.as_str()),
        Some("emerald")
    );
    assert_eq!(fake.count(), 7, "{:?}", fake.requests());
    assert_eq!(history(), kept);
    profile.session_ended(run(at(6.0), at(9.0), Some(2)));
    bench.settle(&profile);
    fake.ok(
        "/players/Other-5678/summary",
        summary_of(300, 25, None, None),
    );
    let (status, _) = bench.look(&profile, "Other#5678", at(12.0));
    assert_eq!(status, Status::Found(None));
    let now = history();
    assert!(now.hours.is_none() && now.changes.is_empty());
    assert_eq!(now.runs.len(), 1);
    // The records gone but the history kept (the file thrown away): another player's look starts it over.
    profile.history().update(|history| {
        history.season = Some(99);
        history.season_follows = true;
    });
    let elsewhere = Some(bench.folder.path("elsewhere/career-profile.json"));
    let again = bench.profile_with(Some(BASE), elsewhere, profile.history().clone());
    assert_eq!(history().player.as_deref(), Some("Other-5678"));
    bench.look(&again, "Player#1234", at(13.0));
    let back = again.history().current();
    assert_eq!(back.player.as_deref(), Some("Player-1234"));
    assert_eq!((back.season, back.season_follows), (Some(25), false));
    // A run the program quit during, taken up again from the game's start, takes the place of what was kept of
    // it.
    let matches = || -> Vec<Option<i64>> { history().runs.iter().map(|run| run.matches).collect() };
    profile.session_ended_now(run(at(20.0), at(30.0), Some(1)));
    profile.session_ended_now(run(at(20.0), at(50.0), Some(3)));
    assert_eq!(matches(), [Some(2), Some(3)]);
    // A file kept before whole-second starts: a fraction apart is still the same game.
    profile.session_ended_now(run(at(60.0) + 400, at(70.0), Some(1)));
    profile.session_ended_now(run(at(60.0), at(80.0), Some(2)));
    assert_eq!(matches(), [Some(2), Some(3), Some(2)]);
}

// Swift: CareerProfileTests.keptRecords.

/// What an earlier or later version kept of the profile still reads: a field it lacks or can't be read takes its
/// default, one it doesn't know is skipped.
#[test]
fn kept_records() {
    let bench = Bench::new("profile-kept");
    let kept = r#"{"careerProfile":{"player":"Player-1234","seen":true,"updated":100,"modes":"not this","ranks":[],"later":{"x":1},"asked":800000000}}"#;
    crate::paths::write_atomic(&bench.file(), kept.as_bytes()).unwrap();
    let profile = bench.profile();
    let (status, card, asked) = bench.kept(&profile, "Player#1234");
    assert_eq!(status, Status::Found(None));
    assert!(bench.fake.requests().is_empty());
    // Asked in May 2026, as Swift keeps a date: in seconds since 2001.
    assert_eq!(asked, Some(1_778_307_200_000));
    let card = card.unwrap();
    assert!(card.totals.is_empty() && card.ranks.is_empty());
    // A tag that isn't one, and a player nothing is kept of.
    assert_eq!(
        bench.kept(&profile, "Player"),
        (Status::InvalidTag, None, None)
    );
    assert_eq!(
        bench.kept(&profile, "Other#5678"),
        (Status::None, None, None)
    );
    assert!(bench.fake.requests().is_empty());
}

// Swift: CareerProfileTests.switching.

/// Another player found sets the first one's history aside, and switching back brings it back at once. One pace
/// for every BattleTag. A private profile, a server that isn't one, and the look after the game closes.
#[test]
fn switching() {
    let bench = Bench::new("profile-switch");
    let fake = &bench.fake;
    let profile = bench.profile();
    let history = || profile.history().current();
    for (id, played) in [("Main-1234", 20), ("Alt-5678", 3)] {
        fake.ok(&format!("/players/{id}/summary"), summary(100));
        let competitive = mode(played, 1, 0, &[("reinhardt", played * 600)]);
        let whole = whole_profile(&competitive, Some(&mode(1, 1, 0, &[])));
        fake.ok(&format!("/players/{id}"), whole);
    }
    bench.look(&profile, "Main#1234", at(0.0));
    profile
        .history()
        .update(|history| history.season_follows = true);
    let mains = history();
    let reinhardt =
        |history: &CareerHistory| history.hours.as_ref()?.heroes.get("reinhardt").copied();
    assert_eq!(mains.player.as_deref(), Some("Main-1234"));
    assert_eq!(reinhardt(&mains), Some(12000));
    // The alt: found, so the main's part is set aside (the runs stay).
    profile.session_ended(run(at(1.0), at(2.0), Some(1)));
    bench.look(&profile, "Alt#5678", at(3.0));
    let alts = history();
    assert_eq!(alts.player.as_deref(), Some("Alt-5678"));
    assert_eq!((reinhardt(&alts), alts.runs.len()), (Some(1800), 1));
    assert_eq!(
        alts.parked.as_ref().unwrap()["Main-1234"].hours,
        mains.hours
    );
    // Back to the main within ten minutes: everything back, nothing asked.
    let asked = fake.count();
    let (status, card) = bench.look(&profile, "Main#1234", at(5.0));
    assert_eq!(status, Status::Found(rank_of(&card).cloned()));
    assert_eq!(fake.count(), asked);
    assert_eq!(card.unwrap().identity.unwrap().name, "Player");
    let back = history();
    assert_eq!(back.player.as_deref(), Some("Main-1234"));
    assert!(back.hours == mains.hours && back.season_follows);
    assert!(back.parked.as_ref().unwrap().contains_key("Alt-5678"));
    assert_eq!(back.runs.len(), 1);
    // One pace for every BattleTag: two seconds apart, six in ten minutes; typing new ones doesn't get round it.
    for n in 0..7 {
        fake.answer(&format!("/players/New{n}-1234/summary"), not_found());
    }
    let statuses: Vec<Status> = (0..7)
        .map(|n| {
            let tag = format!("New{n}#1234");
            bench.look(&profile, &tag, at(20.0 + f64::from(n))).0
        })
        .collect();
    let missed = |status: &Status| matches!(status, Status::NotFound { .. });
    assert!(statuses[..6].iter().all(missed), "{statuses:?}");
    assert_eq!(statuses[6], Status::Busy { until: at(30.0) });
    let busy = |status: Status| matches!(status, Status::Busy { .. });
    assert!(
        busy(bench.look(&profile, "New6#1234", at(20.01)).0),
        "two seconds apart"
    );
    assert!(
        !busy(bench.look(&profile, "New5#1234", at(26.5)).0),
        "a BattleTag OverFast just couldn't find waits for its own answer, not the pace"
    );
    let paced = bench.look(&profile, "Main#1234", at(29.0)).0;
    assert!(busy(paced.clone()), "still the pace: {paced:?}");
    assert!(
        !busy(bench.look(&profile, "Main#1234", at(31.0)).0),
        "the pace is over"
    );
    // A private profile: OverFast answers without the time of its last update. Nothing of it shows.
    let private = json!({"username": "Player", "last_updated_at": null, "competitive": null});
    fake.ok("/players/Main-1234/summary", bytes(private));
    let (hidden, shown) = bench.look(&profile, "Main#1234", at(45.0));
    assert_eq!(hidden, Status::NotPublic { until: at(55.0) });
    assert_eq!(shown, None);
    // The game closed after the profile's last change: the look says when OverFast's copy is due.
    let behind = Response::new(200, summary(seconds(at(50.0)))).with_header("Age", "600");
    fake.answer("/players/Main-1234/summary", behind);
    profile.session_ended(run(at(52.0), at(60.0), Some(2)));
    bench.time.store(at(72.0), Ordering::SeqCst);
    let (done, wait) = mpsc::channel();
    let asking = Arc::new(profile);
    let asked = asking.clone();
    asking.look_up("Main#1234", move |_, _| {
        let _ = done.send(asked.catch_up());
    });
    let catch_up = wait.recv_timeout(LONG).unwrap();
    assert_eq!(catch_up, Some(at(72.0) + (1800 - 600 + 30) * 1000));
    assert_eq!(asking.catch_up(), catch_up, "until the next look begins");
    // A server support set that isn't one: nothing is asked at all.
    let before = fake.count();
    for base in [None, Some("http://overfast.test"), Some("overfast.test")] {
        let none = bench.profile_with(base, Some(bench.file()), memory());
        let (status, card) = bench.look(&none, "Main#1234", at(200.0));
        assert_eq!((status, card), (Status::Unavailable, None), "{base:?}");
    }
    assert_eq!(fake.count(), before);
}

// Swift: CareerProfileTests.doubtfulReads.

/// A whole profile that looks wrong is kept back once, and the same again becomes the starting point; bests are
/// the highest ever read, so a new season's own aren't news.
#[test]
fn doubtful_reads() {
    let bench = Bench::new("profile-doubt");
    let fake = &bench.fake;
    let profile = bench.profile();
    let history = || profile.history().current();
    let answer = |updated: i64, season: i64, competitive: Mode, quickplay: Option<Mode>| {
        let summary = summary_of(updated, season, TANK, OPEN);
        fake.ok("/players/Player-1234/summary", summary);
        let whole = whole_profile(&competitive, quickplay.as_ref());
        fake.ok("/players/Player-1234", whole);
    };
    let competitive = |played: i64, won: i64, lost: i64, best: i64, time: i64| Mode {
        bests: vec![("eliminations_most_in_game", best)],
        ..mode(played, won, lost, &[("reinhardt", time)])
    };
    let reinhardt = || history().hours.as_ref()?.heroes.get("reinhardt").copied();
    let quickplay = mode(10, 5, 5, &[("juno", 6000)]);
    answer(100, 25, competitive(20, 10, 10, 40, 12000), Some(quickplay));
    bench.look(&profile, "Player#1234", at(0.0));
    let hours = history().hours.clone();
    // Quick Play gone from the answer: kept back, nothing told, no hours.
    answer(200, 25, competitive(21, 11, 10, 40, 12600), None);
    let (_, card) = bench.look(&profile, "Player#1234", at(11.0));
    assert_eq!(last_of(&card), None);
    assert!(history().changes.is_empty());
    assert_eq!(history().hours, hours);
    // The same again: the new starting point, still nothing told or counted.
    answer(300, 25, competitive(21, 11, 10, 40, 12600), None);
    let (_, card) = bench.look(&profile, "Player#1234", at(22.0));
    assert_eq!(last_of(&card), None);
    assert!(history().changes.is_empty());
    assert_eq!(
        history().hours.as_ref().map(|hours| &hours.heroes),
        hours.as_ref().map(|hours| &hours.heroes)
    );
    // From it on, as usual.
    answer(400, 25, competitive(23, 13, 10, 40, 13800), None);
    let (_, card) = bench.look(&profile, "Player#1234", at(33.0));
    assert_eq!(last_of(&card).map(|last| last.competitive.played), Some(2));
    assert_eq!(reinhardt(), Some(13200));
    // A new season: its Competitive bests start over, and one below the all-time best isn't news; the shown best
    // stays the highest.
    answer(500, 26, competitive(1, 1, 0, 30, 600), None);
    bench.look(&profile, "Player#1234", at(44.0));
    answer(600, 26, competitive(2, 2, 0, 35, 1200), None);
    let (_, card) = bench.look(&profile, "Player#1234", at(55.0));
    let last = last_of(&card).unwrap();
    assert_eq!((last.competitive.played, &last.best), (1, &None));
    assert_eq!(card.unwrap().bests["eliminations_most_in_game"], 40);
    assert_eq!(
        reinhardt(),
        Some(13200 + 600 + 600),
        "the season's turn counts its first games once"
    );
}

// Swift: CareerProfileTests.sameName (its lookups; `players` and `pick` alone are overfast.rs's).

#[test]
fn the_same_name() {
    // Two public players named Twin: OverFast can't find Twin#1234 (Blizzard's search gives no numbers). The one
    // whose profile changed when the game ran on this computer is asked by Blizzard's id, and that id is kept.
    let bench = Bench::new("profile-same-name");
    let fake = &bench.fake;
    let profile = bench.profile();
    let (by_tag, search) = ("/players/Twin-1234/summary", "/players?name=Twin");
    let (mine, mine_summary) = (
        "/players/d152a59a|1db8f872",
        "/players/d152a59a|1db8f872/summary",
    );
    let listed = |mine_at: Millis| {
        bytes(json!({"total": 2, "results": [
            {"player_id": "d152a59a%7C1db8f872", "name": "Twin", "last_updated_at": seconds(mine_at), "is_public": true},
            {"player_id": "d152a59b%7C15138297", "name": "Twin", "last_updated_at": 1_790_000_000, "is_public": true},
            {"player_id": "../../heroes", "name": "Twin", "last_updated_at": seconds(mine_at)}
        ]}))
    };
    let missing = bytes(json!({"error": "Player not found", "retry_after": 10800}));
    fake.answer(by_tag, Response::new(404, missing));
    fake.ok(mine_summary, summary(seconds(at(61.0))));
    let competitive = mode(20, 10, 10, &[("reinhardt", 12000)]);
    let quickplay = mode(10, 5, 5, &[]);
    fake.ok(mine, whole_profile(&competitive, Some(&quickplay)));

    // Before any game on this computer: nobody to pick, nothing guessed, and asked again at the next chance, not
    // in hours.
    fake.ok(search, listed(at(-5000.0)));
    let (status, card) = bench.look(&profile, "Twin#1234", T0);
    assert_eq!(fake.requests(), [by_tag, search]);
    assert_eq!(card, None);
    let until = T0 + CareerProfile::FRESH;
    assert_eq!(status, Status::SameName { until });
    assert_eq!(profile.catch_up(), None, "no game closed here just now");
    // Kept across restarts: Settings still says why, without asking again.
    let (kept, card, asked) = bench.kept(&bench.profile(), "Twin#1234");
    assert_eq!(
        (kept, card, asked),
        (Status::SameName { until }, None, Some(T0))
    );
    // A game ran here, and only one Twin's profile changed just after it: that one, by its id.
    profile.session_ended(run(at(5.0), at(60.0), Some(3)));
    bench.settle(&profile);
    fake.ok(search, listed(at(61.0)));
    let (status, card) = bench.look(&profile, "Twin#1234", at(75.0));
    assert_eq!(
        fake.requests(),
        [by_tag, search, by_tag, search, mine_summary, HEROES, mine]
    );
    assert_eq!(status, Status::Found(rank_of(&card).cloned()));
    assert_eq!(games(&card, COMPETITIVE), Some(20));
    let shown = card.unwrap();
    assert_eq!(shown.identity.unwrap().name, "Player");
    assert_eq!(
        shown.page.as_deref(),
        Some("https://overwatch.blizzard.com/en-us/career/d152a59a%7C1db8f872/")
    );
    // From then on the id is asked straight away.
    let (status, card) = bench.look(&profile, "Twin#1234", at(90.0));
    assert_eq!(fake.count(), 8);
    assert_eq!(fake.last(1), [mine_summary]);
    assert_eq!(status, Status::Found(rank_of(&card).cloned()));
    // The id stops finding anyone: the tag and the name again, in the same look. The pick (still that id) fails
    // too, so the card keeps what it had.
    fake.answer(mine_summary, not_found());
    let (status, card) = bench.look(&profile, "Twin#1234", at(105.0));
    assert_eq!(fake.last(4), [mine_summary, by_tag, search, mine_summary]);
    assert_eq!(status, Status::Unavailable);
    assert_eq!(games(&card, COMPETITIVE), Some(20));
}

// What Swift's tests don't tell.

/// The same name, with a game that closed here just now: OverFast's copy may be behind, so one more look is due
/// once it has caught up.
#[test]
fn the_same_name_just_after_a_game() {
    let bench = Bench::new("profile-same-name-after");
    let fake = &bench.fake;
    let profile = bench.profile();
    fake.answer("/players/Twin-1234/summary", not_found());
    let twins = json!({"results": [
        {"player_id": "d152a59a%7C1db8f872", "name": "twin", "last_updated_at": 1_790_000_000},
        {"player_id": "d152a59b%7C15138297", "name": "Other", "last_updated_at": seconds(at(61.0))}
    ]});
    fake.ok("/players?name=Twin", bytes(twins));
    profile.session_ended(run(at(5.0), at(60.0), Some(3)));
    let (status, _) = bench.look(&profile, "Twin#1234", at(75.0));
    // The name in other capitals is the same name; the one that changed has another, and is nobody's pick.
    let until = at(75.0) + CareerProfile::FRESH;
    assert_eq!(status, Status::SameName { until });
    assert_eq!(profile.catch_up(), Some(at(75.0) + 1_830_000));
    assert_eq!(fake.count(), 2);
    // Three hours after the game closed, no more.
    let (status, _) = bench.look(&profile, "Twin#1234", at(60.0 + 180.0));
    assert!(matches!(status, Status::SameName { .. }));
    assert_eq!((profile.catch_up(), fake.count()), (None, 4));
    // Nobody has the name at all: not found, for OverFast's wait or ten minutes, whichever is less.
    fake.ok("/players?name=Twin", bytes(json!({"results": []})));
    let (status, _) = bench.look(&profile, "Twin#1234", at(300.0));
    let until = at(300.0) + CareerProfile::LONGEST_WAIT;
    assert_eq!(status, Status::NotFound { until });
    // A 404 that isn't OverFast's own (a proxy, a moved server) says nothing about the player, and searches no
    // name.
    fake.answer(
        "/players/Twin-1234/summary",
        Response::new(404, "<html>Not Found</html>"),
    );
    let asked = fake.count();
    let (status, card) = bench.look(&profile, "Twin#1234", at(320.0));
    assert_eq!((status, card), (Status::Unavailable, None));
    assert_eq!(fake.count(), asked + 1);
    assert_eq!(profile.last_code(), Some(404));
}

/// An answer that is no summary, a profile from the future, and Retry-After's least.
#[test]
fn answers_that_tell_nothing() {
    let bench = Bench::new("profile-odd");
    let fake = &bench.fake;
    let profile = bench.profile();
    let path = "/players/Player-1234/summary";
    fake.ok(path, b"<html>".to_vec());
    let (status, card) = bench.look(&profile, "Player#1234", T0);
    assert_eq!((status, card), (Status::Unavailable, None));
    assert_eq!((profile.last_code(), fake.count()), (Some(200), 1));
    // Counted as asked: nothing more for ten minutes.
    let (status, _) = bench.look(&profile, "Player#1234", at(9.0));
    assert_eq!((status, fake.count()), (Status::Unavailable, 1));
    // A profile changed after tomorrow can't be (milliseconds, or a clock far off): not taken.
    fake.ok(path, summary(seconds(at(10.0)) + 86_400));
    let (status, card) = bench.look(&profile, "Player#1234", at(10.0));
    assert_eq!((status, card), (Status::Unavailable, None));
    assert_eq!(fake.count(), 2, "neither the heroes nor the whole profile");
    assert_eq!(profile.history().current().player, None);
    fake.ok(path, summary(seconds(at(20.0)) + 86_399));
    let (status, _) = bench.look(&profile, "Player#1234", at(20.0));
    assert!(matches!(status, Status::Found(Some(_))), "{status:?}");
    // Retry-After: a minute at least, whatever it says; with none, ten minutes.
    let waits = [
        (Some("5"), 60),
        (Some("90.5"), 90),
        (Some("-3"), 60),
        (Some("soon"), 600),
        (None, 600),
    ];
    let mut now = at(40.0);
    for (said, wait) in waits {
        let busy = Response::new(429, "");
        fake.answer(
            path,
            said.map_or(busy.clone(), |said| busy.with_header("retry-after", said)),
        );
        let before = fake.count();
        bench.look(&profile, "Player#1234", now);
        assert_eq!(fake.count(), before + 1, "{said:?}");
        // Nothing is asked before the wait is over, and the card keeps what it had.
        let (status, card) = bench.look(&profile, "Player#1234", now + wait * 1000 - 1);
        assert_eq!((status, fake.count()), (Status::Unavailable, before + 1));
        assert!(card.is_some(), "{said:?}");
        now += 601_000;
    }
}

/// Every ask is OverFast's own address, waited for as long as its kind is.
#[test]
fn what_is_asked_and_how_long() {
    let bench = Bench::new("profile-asks");
    let fake = &bench.fake;
    let profile = bench.profile();
    fake.ok("/players/Player-1234/summary", summary(100));
    fake.answer("/players/Typo-1234/summary", not_found());
    bench.look(&profile, "Player#1234", T0);
    bench.look(&profile, " Typo#1234 ", at(1.0));
    let asked = lock(&fake.asked).clone();
    let (short, long) = (Duration::from_secs(15), Duration::from_secs(30));
    let expected = [
        ("/players/Player-1234/summary", short),
        ("/heroes", long),
        ("/players/Player-1234", long),
        ("/players/Typo-1234/summary", short),
        ("/players?name=Typo", long),
    ];
    let expected: Vec<(String, Duration)> = expected
        .into_iter()
        .map(|(path, wait)| (path.to_string(), wait))
        .collect();
    assert_eq!(asked, expected);
    // The whole profile never came: the summary shows, and the next look asks for it again.
    let (status, card) = bench.look(&profile, "Player#1234", at(11.0));
    assert!(matches!(status, Status::Found(Some(_))));
    assert_eq!(games(&card, COMPETITIVE), None);
    assert_eq!(
        fake.last(2),
        ["/players/Player-1234/summary", "/players/Player-1234"]
    );
}

/// Erase hands back what it took, and Undo puts it back: the records and the history, their files too.
#[test]
fn erase_and_undo() {
    let bench = Bench::new("profile-erase");
    let fake = &bench.fake;
    let history_file = bench.folder.path("ow-presence/career-history.json");
    let history = Arc::new(CareerHistoryStore::new(Some(history_file.clone())));
    let profile = bench.profile_with(Some(BASE), Some(bench.file()), history.clone());
    fake.ok("/players/Player-1234/summary", summary(100));
    let competitive = mode(20, 10, 10, &[("reinhardt", 12000)]);
    fake.ok(
        "/players/Player-1234",
        whole_profile(&competitive, Some(&mode(10, 5, 5, &[]))),
    );
    fake.answer("/players/Typo-1234/summary", not_found());
    bench.look(&profile, "Player#1234", T0);
    bench.look(&profile, "Typo#1234", at(1.0));
    profile.session_ended(run(at(2.0), at(3.0), Some(1)));
    bench.settle(&profile);
    let (records, kept) = (std::fs::read(bench.file()).unwrap(), history.current());
    assert!(bench.on_disk("careerProfileParked").is_some());
    assert_eq!(kept.runs.len(), 1);

    let (done, wait) = mpsc::channel();
    profile.erase_keeping(move |erased| {
        let _ = done.send(erased);
    });
    let erased = wait.recv_timeout(LONG).unwrap();
    assert!(!bench.file().exists() && !history_file.exists());
    assert_eq!(*history.current(), CareerHistory::default());
    assert_eq!(
        bench.kept(&profile, "Player#1234"),
        (Status::None, None, None)
    );
    assert_eq!(profile.last_code(), None);

    let (done, wait) = mpsc::channel();
    profile.restore(erased, move || {
        let _ = done.send(());
    });
    wait.recv_timeout(LONG).unwrap();
    assert_eq!(std::fs::read(bench.file()).unwrap(), records);
    assert_eq!(history.current(), kept);
    assert_eq!(CareerHistoryStore::new(Some(history_file)).current(), kept);
    let (status, card, asked) = bench.kept(&profile, "Player#1234");
    assert!(matches!(status, Status::Found(Some(_))) && card.is_some());
    assert_eq!(asked, Some(T0));
    let (status, _, _) = bench.kept(&profile, "Typo#1234");
    assert!(matches!(status, Status::NotFound { .. }), "{status:?}");
    assert_eq!(fake.count(), 5, "nothing asked by any of it");

    // Erase without keeping, on the profile's thread.
    let (done, wait) = mpsc::channel();
    profile.erase(move || {
        let _ = done.send(());
    });
    wait.recv_timeout(LONG).unwrap();
    assert!(!bench.file().exists());
    assert_eq!(*history.current(), CareerHistory::default());
    // Ranks and all-time records come back with the next look; sessions don't.
    let (status, card) = bench.look(&profile, "Player#1234", at(5.0));
    assert!(matches!(status, Status::Found(Some(_))));
    assert_eq!(last_of(&card), None);
    assert_eq!(games(&card, COMPETITIVE), Some(20));
}

/// Closed: nothing more is asked or kept, and an Undo brings nothing back.
#[test]
fn closed() {
    let bench = Bench::new("profile-closed");
    let fake = &bench.fake;
    let profile = bench.profile();
    fake.ok("/players/Player-1234/summary", summary(100));
    bench.look(&profile, "Player#1234", T0);
    profile.session_ended(run(at(1.0), at(2.0), Some(2)));
    bench.settle(&profile);
    let (done, wait) = mpsc::channel();
    profile.erase_keeping(move |erased| {
        let _ = done.send(erased);
    });
    let erased = wait.recv_timeout(LONG).unwrap();
    bench.look(&profile, "Player#1234", at(11.0));
    let (records, asked) = (std::fs::read(bench.file()).unwrap(), fake.count());

    profile.close();
    let (status, card) = bench.look(&profile, "Player#1234", at(30.0));
    assert_eq!((status, card), (Status::None, None));
    assert_eq!(fake.count(), asked);
    profile.session_ended(run(at(31.0), at(32.0), Some(1)));
    profile.session_ended_now(run(at(33.0), at(34.0), Some(1)));
    let (done, wait) = mpsc::channel();
    profile.restore(erased, move || {
        let _ = done.send(());
    });
    wait.recv_timeout(LONG).unwrap();
    assert_eq!(std::fs::read(bench.file()).unwrap(), records);
    assert_eq!(*profile.history().current(), CareerHistory::default());
    // What was kept is still told.
    let (status, _, asked) = bench.kept(&profile, "Player#1234");
    assert!(matches!(status, Status::Found(Some(_))));
    assert_eq!(asked, Some(at(11.0)));
}

/// The profile gone, its thread ends: what was asked before is still done, but a look not begun asks nothing.
#[test]
fn the_thread_ends_with_the_profile() {
    let bench = Bench::new("profile-dropped");
    let fake = &bench.fake;
    let history = memory();
    let profile = bench.profile_with(Some(BASE), None, history.clone());
    fake.ok("/players/Player-1234/summary", summary(100));
    bench.look(&profile, "Player#1234", T0);
    assert_eq!(fake.count(), 3);
    // Held on an answer until the profile is gone, with more asked behind it.
    let (hold, held) = mpsc::channel::<()>();
    let (first, second) = (mpsc::channel(), mpsc::channel());
    profile.kept("Player#1234", move |status, _, _| {
        let _ = held.recv_timeout(LONG);
        let _ = first.0.send(status);
    });
    profile.session_ended(run(at(1.0), at(2.0), Some(2)));
    bench.time.store(at(11.0), Ordering::SeqCst);
    profile.look_up("Player#1234", move |status, _| {
        let _ = second.0.send(status);
    });
    let core = Arc::downgrade(&profile.core);
    drop(profile);
    hold.send(()).unwrap();
    let found = first.1.recv_timeout(LONG).unwrap();
    assert!(matches!(found, Status::Found(Some(_))), "{found:?}");
    assert_eq!(second.1.recv_timeout(LONG), Ok(Status::None));
    assert_eq!(history.current().runs.len(), 1, "the run is kept");
    assert_eq!(fake.count(), 3);
    // The thread lets go of what it shared once it has ended.
    let started = std::time::Instant::now();
    while core.strong_count() > 0 && started.elapsed() < LONG {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(core.strong_count(), 0);
}

/// Two seconds apart, and six times in ten minutes at most.
#[test]
fn the_pace() {
    let mut pace = Pace::default();
    assert_eq!(pace.wait(T0), None);
    pace.asked(T0);
    assert_eq!(pace.wait(T0), Some(T0 + 2_000));
    assert_eq!(pace.wait(T0 + 1_999), Some(T0 + 2_000));
    assert_eq!(pace.wait(T0 + 2_000), None);
    for n in 1..6 {
        pace.asked(at(f64::from(n)));
    }
    // Six asked: the seventh waits until the first is ten minutes old.
    assert_eq!(pace.wait(at(6.0)), Some(at(10.0)));
    assert_eq!(pace.wait(at(10.0) - 1), Some(at(10.0)));
    assert_eq!(pace.wait(at(10.0)), None);
    pace.asked(at(10.0));
    assert_eq!(
        pace.wait(at(10.5)),
        Some(at(11.0)),
        "the second, now the first"
    );
    // The clock set back: asks ahead of now don't count, and are let go at the next ask.
    assert_eq!(pace.wait(T0 - 60_000), None);
    pace.asked(T0 - 60_000);
    assert_eq!(pace.asks, [T0 - 60_000]);
    // Times no clock gives break nothing.
    assert_eq!(pace.wait(Millis::MAX), None);
    pace.asked(Millis::MAX);
    assert_eq!(pace.wait(Millis::MAX), Some(Millis::MAX));
    assert_eq!(pace.wait(Millis::MIN), None);
}

#[test]
fn names_whatever_their_capitals() {
    assert!(same_name("Twin", "tWIN"));
    assert!(same_name("AME\u{301}LIE", "Amélie"));
    assert!(!same_name("Twin", "Twins"));
    assert!(same("Player-1234", "Player-1234") && !same("Player-1234", "player-1234"));
}

#[test]
fn a_look_over_lets_its_way_out_rest() {
    // What a look asked over is let go once the look is told, and never between two asks of one look.
    let bench = Bench::new("profile-rests");
    let fake = &bench.fake;
    let profile = bench.profile();
    let (summary_path, whole) = ("/players/Player-1234/summary", "/players/Player-1234");
    let rested = || lock(&fake.rested).clone();
    assert!(rested().is_empty(), "nothing before anything is asked");
    fake.ok(summary_path, summary(100));
    let played = mode(20, 10, 10, &[("reinhardt", 12000)]);
    fake.ok(whole, whole_profile(&played, None));
    // The first look asks three times (the summary, the heroes, the whole profile), and rests after the third.
    let (status, card) = bench.look(&profile, "Player#1234", T0);
    assert!(matches!(status, Status::Found(_)) && card.is_some());
    assert_eq!(fake.requests(), [summary_path, HEROES, whole]);
    bench.settle(&profile);
    assert_eq!(rested().first(), Some(&3));
    // A run ended, and a look that asks nothing (the answer is fresh): nothing more asked, the card as it was.
    profile.session_ended(run(at(1.0), at(3.0), Some(2)));
    let (_, again) = bench.look(&profile, "Player#1234", at(5.0));
    assert_eq!((fake.count(), again.is_some()), (3, true));
    // The next look, later: the profile changed, so the summary and the whole of it; then rest again.
    fake.ok(summary_path, summary(200));
    let played = mode(23, 12, 11, &[("reinhardt", 13800)]);
    fake.ok(whole, whole_profile(&played, None));
    let (_, card) = bench.look(&profile, "Player#1234", at(22.0));
    assert_eq!(
        last_of(&card).map(|last| last.competitive),
        Some(Tally::new(3, 2, 1))
    );
    assert_eq!(fake.last(2), [summary_path, whole]);
    bench.settle(&profile);
    let rested = rested();
    // After each look's last ask, never in the middle of one.
    assert!(
        rested.contains(&5) && rested.iter().all(|asked| [3, 5].contains(asked)),
        "{rested:?}"
    );
    assert!(rested.is_sorted(), "{rested:?}");
    // The history the looks and the run changed is what it always was.
    let kept = profile.history().current();
    assert_eq!((kept.runs.len(), kept.changes.len()), (1, 1));
    assert_eq!(kept.runs[0].matches, Some(2));
}
