//! The presence's tests, on a clock of their own, with the cards kept instead of sent (Swift's own for this class
//! talk to a fake Discord: those are in tests/presence.rs).

use super::*;
use crate::career::model::CareerIdentity;
use crate::design::template::{CardLine, CardPiece, TonightLine};
use crate::paths::TempFolder;
use serde_json::json;
use std::fs;
use std::io::Write;

const OPENED: Millis = 1_792_000_000_000;
const READY: &str = "#=[VC] Auto-Join Enabled Flags 0000 -> 0005";
const JOIN: &str = "==[VC] Notified Lobby of Active channel NONE -> TEAM";
const LEAVE: &str = "==[VC] Notified Lobby of Active channel TEAM -> NONE";
const MATE: &str = "#=[VC] MemberAdded 603564719 23f9aaaf 0d4cbeb2@4a95b6d2 22f891df false";
const OVER: &str = "#=[VC] Channel Enabled Flags 0005 -> 0007";

/// Seconds after the game opened.
fn at(seconds: i64) -> Millis {
    OPENED + seconds * 1000
}

#[derive(Debug, PartialEq)]
enum Sent {
    Card(Value, bool),
    Hidden,
    Cleared,
}

#[derive(Default)]
struct Cards(Vec<Sent>);

impl Sink for Cards {
    fn show(&mut self, activity: &Value, profile: bool) {
        self.0.push(Sent::Card(activity.clone(), profile));
    }
    fn hide(&mut self) {
        self.0.push(Sent::Hidden);
    }
    fn clear(&mut self) {
        self.0.push(Sent::Cleared);
    }
}

impl Cards {
    fn last(&self) -> &Value {
        match self.0.last() {
            Some(Sent::Card(card, _)) => card,
            other => panic!("no card: {other:?}"),
        }
    }
    fn details(&self) -> Option<&str> {
        self.last()["details"].as_str()
    }
}

/// A log of the test's own, and a presence that isn't on a Mac, in UTC.
struct Bench {
    folder: TempFolder,
    history: Arc<CareerHistoryStore>,
}

impl Bench {
    fn new(name: &str) -> Self {
        Self {
            folder: TempFolder::new(name),
            history: Arc::new(CareerHistoryStore::new(None)),
        }
    }
    fn log(&self) -> PathBuf {
        self.folder.path("Overwatch.log")
    }
    fn add(&self, lines: &[(i64, &str)]) {
        let mut file = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(self.log())
            .unwrap();
        for (seconds, message) in lines {
            write!(
                file,
                "[1752] [ALW] [VoiceChat] [External(0)] [External()] [{}]: {message}\r\n",
                stamp(at(*seconds))
            )
            .unwrap();
        }
    }
    fn presence(&self, level: PresenceLevel) -> Presence<Cards> {
        let mut presence = Presence::new(Cards::default(), level, false, self.history.clone());
        presence.update_calendar(Calendar::utc(), at(0));
        presence
    }
    /// A run with one match played (from 60 to 500 seconds) and the menus after, read to 510 seconds.
    fn played(&self, level: PresenceLevel) -> Presence<Cards> {
        self.add(&[
            (26, READY),
            (60, MATE),
            (60, JOIN),
            (500, OVER),
            (505, LEAVE),
        ]);
        let mut presence = self.presence(level);
        presence.begin(Some(self.log()), Some(at(0)), at(510));
        presence
    }
}

fn card(details: &str, start: i64) -> Value {
    json!({"type": 0, "details": details, "timestamps": {"start": at(start) / 1000}})
}

/// The prototype's runner test: the whole path but Discord. A log not made yet, an earlier run's lines, the
/// ten-second hold, results, the game closing.
#[test]
fn log_to_cards() {
    let bench = Bench::new("presence-log");
    let mut presence = bench.presence(PresenceLevel::Live);
    presence.begin(None, Some(at(0)), at(3));
    assert_eq!(presence.log_report(), LogState::Missing);
    assert!(presence.wants_log());
    // An earlier run's log is still there: it says nothing.
    bench.add(&[(-600, READY), (-500, MATE), (-500, JOIN)]);
    presence.follow(Some(&bench.log()), at(4));
    presence.tick(at(4));
    assert_eq!(presence.sink.0, [Sent::Card(card("In a Match", 0), false)]);
    assert!(presence.wants_log(), "nothing of this run was read yet");
    // The game starts the log over.
    fs::remove_file(bench.log()).unwrap();
    bench.add(&[(26, READY)]);
    presence.follow(Some(&bench.log()), at(27));
    presence.tick(at(27));
    assert_eq!(presence.sink.last(), &card("In Menus", 0));
    assert!(!presence.wants_log());
    assert_eq!(presence.log_report(), LogState::Found { events: 1 });
    bench.add(&[(60, MATE), (60, JOIN)]);
    presence.tick(at(61));
    assert_eq!(presence.sink.0.len(), 2, "still loading");
    assert_eq!(presence.next_change(at(61)), Some(9_000));
    presence.tick(at(70));
    assert_eq!(presence.sink.last(), &card("In a Match", 60));
    assert_eq!(presence.shown(), Some(&card("In a Match", 60)));
    let live = presence.live().unwrap();
    assert_eq!((live.matches, live.launched), (1, at(0)));
    bench.add(&[(500, OVER)]);
    presence.tick(at(501));
    let changes = presence.changes();
    presence.tick(at(502));
    assert_eq!(presence.sink.last(), &card("In Menus", 0));
    assert_eq!(presence.sink.0.len(), 4, "a card goes only when it changes");
    assert_eq!(
        presence.changes(),
        changes,
        "and nothing is told with nothing new"
    );
    assert_eq!(
        presence.next_change(at(502)),
        None,
        "only a new line changes it"
    );
    let run = presence.end(at(600)).unwrap();
    let whole = PlayedRun {
        start: at(0),
        end: at(600),
        matches: Some(1),
        slept: None,
    };
    assert_eq!(run, whole);
    assert_eq!(presence.end(at(601)), None);
    assert_eq!(presence.sink.0[4..], [Sent::Cleared]);
    assert_eq!(presence.log_report(), LogState::NotRunning);
    assert!(presence.live().is_none() && presence.shown().is_none() && !presence.running());
}

/// Swift: DiscordPresence.end. A crash at launch isn't a session; matches are known only when the log told them.
#[test]
fn the_run_it_reports() {
    let bench = Bench::new("presence-run");
    // Closed within two minutes, the menus never reached: nothing to keep.
    let mut crashed = bench.presence(PresenceLevel::Live);
    crashed.begin(None, Some(at(0)), at(1));
    assert_eq!(crashed.end(at(119)), None);
    assert_eq!(crashed.sink.0.last(), Some(&Sent::Cleared));
    // Two minutes: a session, its matches unknown with no log.
    let mut short = bench.presence(PresenceLevel::Live);
    short.begin(None, Some(at(0)), at(1));
    let run = short.end(at(120)).unwrap();
    assert_eq!((run.start, run.end, run.matches), (at(0), at(120), None));
    // The menus reached: a session however short.
    bench.add(&[(26, READY)]);
    let mut quick = bench.presence(PresenceLevel::Live);
    quick.begin(Some(bench.log()), Some(at(0)), at(30));
    assert_eq!(quick.end(at(40)).unwrap().matches, Some(0));
    // Basic reads no log: the same run counts as a crash, and a longer one has no matches to tell.
    let mut basic = bench.presence(PresenceLevel::Normal);
    basic.begin(Some(bench.log()), Some(at(0)), at(30));
    assert_eq!(basic.end(at(40)), None);
    basic.begin(Some(bench.log()), Some(at(0)), at(30));
    assert_eq!(basic.end(at(400)).unwrap().matches, None);
    // When it opened isn't known: counted from now, to the second.
    let mut unknown = bench.presence(PresenceLevel::Live);
    unknown.begin(Some(bench.log()), None, at(30) + 250);
    assert_eq!(unknown.live().unwrap().launched, at(30));
    assert_eq!(unknown.end(at(200)).unwrap().start, at(30));
}

/// Swift: DiscordPresence.erased and slept.
#[test]
fn erased_and_asleep_while_the_game_runs() {
    let bench = Bench::new("presence-erase");
    let mut presence = bench.played(PresenceLevel::Live);
    assert_eq!(presence.sink.details(), Some("In Menus"));
    // Erased at 520 seconds: the run counts from then, with the matches after.
    presence.erased(Some(at(520)));
    bench.add(&[(600, MATE), (600, JOIN), (900, OVER), (905, LEAVE)]);
    presence.tick(at(906));
    let mut undone = bench.presence(PresenceLevel::Live);
    undone.begin(Some(bench.log()), Some(at(0)), at(906));
    undone.erased(Some(at(520)));
    undone.erased(None);
    let run = presence.end(at(1000)).unwrap();
    assert_eq!((run.start, run.matches), (at(520), Some(1)));
    // Undone: from its start again, with every match.
    let run = undone.end(at(1000)).unwrap();
    assert_eq!((run.start, run.matches), (at(0), Some(2)));

    // Asleep: not play. A short nap leaves the match on; a long one ends it.
    let mut asleep = bench.presence(PresenceLevel::Live);
    asleep.begin(Some(bench.log()), Some(at(0)), at(906));
    bench.add(&[(1000, MATE), (1000, JOIN)]);
    asleep.tick(at(1011));
    assert_eq!(asleep.sink.details(), Some("In a Match"));
    asleep.slept(at(1020), at(1050), at(1050));
    assert_eq!(asleep.sink.details(), Some("In a Match"));
    asleep.slept(at(1100), at(1300), at(1300));
    assert_eq!(asleep.sink.details(), Some("In Menus"));
    asleep.slept(at(1400), at(1400), at(1400));
    let run = asleep.end(at(1500)).unwrap();
    assert_eq!(run.slept, Some(230_000));
    assert_eq!(run.matches, Some(3));
}

/// Swift: update(quiet:). Turned off while the game runs: the card comes down, the run is still followed.
#[test]
fn turned_off_while_the_game_runs() {
    let bench = Bench::new("presence-quiet");
    let mut presence = bench.played(PresenceLevel::Live);
    assert_eq!(presence.sink.0.len(), 1);
    presence.update_quiet(true, at(511));
    presence.update_quiet(true, at(512));
    assert_eq!(presence.sink.0[1..], [Sent::Hidden]);
    assert!(presence.shown().is_none() && presence.running());
    // The log is still read, and nothing is sent.
    bench.add(&[(600, MATE), (600, JOIN)]);
    presence.tick(at(611));
    presence.update_level(PresenceLevel::Normal, at(612));
    presence.update_level(PresenceLevel::Live, at(613));
    assert_eq!(presence.sink.0.len(), 2);
    assert_eq!(presence.live().unwrap().matches, 2);
    // On again: the card as it is now.
    presence.update_quiet(false, at(620));
    assert_eq!(presence.sink.0.len(), 3);
    assert_eq!(presence.sink.last(), &card("In a Match", 600));
    presence.update_quiet(true, at(621));
    assert_eq!(presence.end(at(700)).unwrap().matches, Some(2));
    assert_eq!(presence.sink.0[3..], [Sent::Hidden, Sent::Cleared]);
}

/// Swift: update(level:). Basic says nothing the game says; back at Live the log is read again before anything
/// shows.
#[test]
fn the_level_changes_while_the_game_runs() {
    let bench = Bench::new("presence-level");
    let mut presence = bench.played(PresenceLevel::Live);
    presence.update_level(PresenceLevel::Normal, at(511));
    let plain = json!({"type": 0, "timestamps": {"start": at(0) / 1000}});
    assert_eq!(presence.sink.last(), &plain);
    assert!(!presence.wants_log());
    presence.update_level(PresenceLevel::Live, at(512));
    assert_eq!(
        presence.sink.0.len(),
        3,
        "the right card at once, no empty one before it"
    );
    assert_eq!(presence.sink.last(), &card("In Menus", 0));
    // Full: the standard card, marked as showing the profile.
    presence.update_career(None, Some("pyxee"), at(513));
    assert_eq!(
        presence.sink.0.len(),
        3,
        "Live shows nothing of the profile"
    );
    presence.update_level(PresenceLevel::Full, at(514));
    assert_eq!(presence.sink.details(), Some("pyxee · In Menus"));
    assert!(matches!(presence.sink.0.last(), Some(Sent::Card(_, true))));
    let named = CareerCard {
        identity: Some(CareerIdentity {
            name: "Pyxee".into(),
            title: None,
            endorsement: None,
            avatar: None,
            namecard: None,
        }),
        ..CareerCard::default()
    };
    presence.update_career(Some(named), Some("pyxee"), at(515));
    assert_eq!(presence.sink.details(), Some("Pyxee · In Menus"));
    // The player's own card shows at Custom only.
    let mut mine = DiscordCardDesign::new("mine", "Mine");
    mine.line_two = vec![CardLine::new(CardPiece::Tonight(TonightLine::Matches))];
    let sent = presence.sink.0.len();
    presence.update_design(mine, at(516));
    assert_eq!(
        presence.sink.0.len(),
        sent,
        "Full's card is the standard one"
    );
    presence.update_level(PresenceLevel::Custom, at(517));
    assert_eq!(presence.sink.last()["state"], "1 match tonight");
    presence.end(at(600));
}

/// Swift: DiscordPresence.owner and holdsBack. Another Discord account than the profile's gets no profile.
#[test]
fn another_account_gets_no_profile() {
    let bench = Bench::new("presence-account");
    let mut presence = bench.played(PresenceLevel::Full);
    presence.update_career(None, Some("pyxee"), at(511));
    assert_eq!(presence.sink.details(), Some("pyxee · In Menus"));
    let accounts = presence.accounts().clone();
    // No owner yet, or the owner signed in: the profile shows.
    assert!(!accounts.holds_back(Some("one")));
    accounts.set_owner(Some("one"));
    assert_eq!(accounts.owner().as_deref(), Some("one"));
    assert!(!accounts.holds_back(Some("one")) && !accounts.holds_back(None));
    let sent = presence.sink.0.len();
    presence.account_changed(at(512));
    assert_eq!(presence.sink.0.len(), sent);
    // Another account: the card goes again without the profile, and isn't marked as showing it.
    assert!(accounts.holds_back(Some("two")) && accounts.other());
    presence.account_changed(at(513));
    assert_eq!(presence.sink.details(), Some("In Menus"));
    assert!(matches!(presence.sink.0.last(), Some(Sent::Card(_, false))));
    presence.update_career(None, Some("pyxee"), at(514));
    assert_eq!(presence.sink.details(), Some("In Menus"));
    // The owner cleared (a new BattleTag): whoever is signed in is no other.
    accounts.set_owner(None);
    assert!(!accounts.other());
    presence.update_career(None, Some("pyxee"), at(515));
    assert_eq!(presence.sink.details(), Some("pyxee · In Menus"));
    presence.end(at(600));
}

/// Swift: refresh's `design.nextTurn`. A card whose lines take turns wakes for its next turn with no new line.
#[test]
fn the_cards_next_turn_wakes_it() {
    let bench = Bench::new("presence-turn");
    // Played the two nights before as well.
    let day = 24 * 3_600_000;
    for nights_ago in [2, 1] {
        let start = at(0) - nights_ago * day;
        let run = PlayedRun {
            start,
            end: start + 3_600_000,
            matches: Some(2),
            slept: None,
        };
        bench.history.update(|history| history.ran(run, at(0)));
    }
    let mut presence = bench.played(PresenceLevel::Full);
    assert_eq!(
        presence.next_change(at(510)),
        None,
        "the standard card has one line"
    );
    let mut mine = DiscordCardDesign::new("mine", "Mine");
    mine.line_two = [TonightLine::Matches, TonightLine::Nights]
        .map(|line| CardLine::new(CardPiece::Tonight(line)))
        .to_vec();
    presence.update_design(mine, at(511));
    presence.update_level(PresenceLevel::Custom, at(512));
    let first = presence.sink.last()["state"].clone();
    let wait = presence.next_change(at(512)).expect("the next turn");
    assert!(wait > 0 && wait <= 120_000, "{wait}");
    presence.tick(at(512) + wait - 1);
    assert_eq!(presence.sink.last()["state"], first, "not before its time");
    presence.tick(at(512) + wait);
    let second = presence.sink.last()["state"].clone();
    let mut both = [first.as_str().unwrap(), second.as_str().unwrap()];
    both.sort_unstable();
    assert_eq!(both, ["1 match tonight", "3 days in a row"]);
    presence.end(at(1000));
}

/// The words follow what the game is played with (Swift: always Recall, on a Mac).
#[test]
fn the_card_names_what_the_game_is_played_with() {
    let bench = Bench::new("presence-with");
    bench.add(&[(26, READY)]);
    let mut presence = Presence::new(
        Cards::default(),
        PresenceLevel::Live,
        true,
        bench.history.clone(),
    );
    presence.begin(Some(bench.log()), Some(at(0)), at(30));
    let assets = |presence: &Presence<Cards>| presence.sink.last()["assets"].clone();
    let badge = crate::design::assets::MAC_BADGE;
    assert_eq!(
        assets(&presence),
        json!({"small_image": badge, "small_text": "Playing on Mac"})
    );
    presence.update_played_with(Some(PlayedWith::RECALL), at(31));
    assert_eq!(
        assets(&presence),
        json!({"small_image": badge, "small_text": "Playing on Mac with Recall"})
    );
    let sent = presence.sink.0.len();
    presence.update_played_with(Some(PlayedWith::RECALL), at(32));
    assert_eq!(presence.sink.0.len(), sent);
    // Full: the first button is Recall's, word for word Swift's.
    presence.update_level(PresenceLevel::Full, at(33));
    assert_eq!(
        presence.sink.last()["buttons"],
        json!([{"label": "Get Recall for Mac", "url": "https://github.com/AsherJN/recall"}])
    );
    presence.update_played_with(None, at(34));
    assert!(presence.sink.last().get("buttons").is_none());
    presence.end(at(600));
}
