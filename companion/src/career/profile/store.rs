//! What the looks learned of each player, and the file it is kept in (Swift: CareerProfile.Record, and the settings
//! it keeps its records in).
//!
//! Swift: the records are in the app's settings (UserDefaults), each as JSON under a key of its own. Here they are
//! one JSON object in a file of its own, each record under the same key and in the same shape.

use super::Status;
use crate::career::model::{CareerCard, CareerIdentity, CareerRank, Heroes, LastSession, Modes};
use crate::career::overfast;
use crate::design::template::{JsonValue, Saved};
use crate::paths::write_atomic;
use crate::Millis;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

type Object = serde_json::Map<String, JsonValue>;

/// The player whose profile the history holds (Swift: the `careerProfile` setting).
const MINE: &str = "careerProfile";
/// Another BattleTag's record while it wasn't found: an earlier build's single one, read and never written.
const OTHER: &str = "careerProfileOther";
/// Other players' records (set aside, or typed and not found yet), each with its own wait, by player.
const PARKED: &str = "careerProfileParked";
const KEYS: [&str; 3] = [MINE, OTHER, PARKED];
/// The most records set aside.
const MOST_PARKED: usize = 6;

/// What is kept of one player's profile. Fields added later must be optional or have a default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Record {
    /// The BattleTag as OverFast takes it ("Name-1234").
    pub player: String,
    /// A summary was read: the card has something to show.
    pub seen: bool,
    /// The profile's own time of its last change, in seconds.
    pub updated: Option<i64>,
    pub modes: Modes,
    pub ranks: Vec<CareerRank>,
    pub season: Option<i64>,
    pub identity: Option<CareerIdentity>,
    pub last: Option<LastSession>,
    /// Matches the log saw since the totals were taken; none once a session went by without it.
    pub matches: Option<i64>,
    pub heroes: Heroes,
    pub heroes_at: Option<Millis>,
    pub asked: Option<Millis>,
    pub wait_until: Option<Millis>,
    pub not_public: bool,
    pub not_found: bool,
    /// Not found, with others named the same (`not_found` is set too).
    pub same_name: bool,
    /// The last answer's HTTP code.
    pub code: Option<i64>,
    /// Each best ever read (the highest, over every mode and season), so a season's lower ones aren't news.
    pub bests: Option<BTreeMap<String, i64>>,
    /// The last whole profile looked wrong (a mode gone or emptied, Quick Play going down): kept back once.
    pub doubted: bool,
    /// Blizzard's id for this BattleTag, found by name when OverFast can't find the tag (another player has the
    /// same name): asked by it from then on.
    pub blizzard_id: Option<String>,
}

impl Record {
    pub fn new(player: &str) -> Self {
        Self {
            player: player.to_string(),
            seen: false,
            updated: None,
            modes: Modes::new(),
            ranks: Vec::new(),
            season: None,
            identity: None,
            last: None,
            matches: None,
            heroes: Heroes::new(),
            heroes_at: None,
            asked: None,
            wait_until: None,
            not_public: false,
            not_found: false,
            same_name: false,
            code: None,
            bests: None,
            doubted: false,
            blizzard_id: None,
        }
    }

    /// What OverFast is asked by: Blizzard's id once known, else the BattleTag.
    pub fn address(&self) -> &str {
        self.blizzard_id.as_deref().unwrap_or(&self.player)
    }

    /// What a wait is for.
    pub fn waiting(&self, until: Millis) -> Status {
        if self.not_public {
            Status::NotPublic { until }
        } else if self.same_name && self.not_found {
            Status::SameName { until }
        } else if self.not_found {
            Status::NotFound { until }
        } else {
            Status::Unavailable
        }
    }

    /// What the card can show (none before a summary was read).
    // Swift: a copy of the record's parts; here the record itself becomes the card, once it is kept.
    pub fn into_card(self) -> Option<CareerCard> {
        if !self.seen {
            return None;
        }
        let page = overfast::career_page(self.address());
        let played = self.last.as_ref().and_then(|last| last.hero.as_ref());
        let hero = played.and_then(|hero| self.heroes.get(hero)).cloned();
        Some(CareerCard {
            identity: self.identity,
            ranks: self.ranks,
            season: self.season,
            last: self.last,
            hero,
            page: Some(page),
            totals: self.modes,
            heroes: self.heroes,
            bests: self.bests.unwrap_or_default(),
        })
    }
}

// Swift's shape: its synthesized encoding (what is none is left out) and its own init(from:), where only the player
// has to be there, a field that is missing or can't be read takes its default, and one it doesn't know is skipped.
impl Saved for Record {
    fn read(json: &JsonValue) -> Option<Self> {
        let kept = json.as_object()?;
        Some(Self {
            player: kept.get("player")?.as_str()?.to_string(),
            seen: value(kept, "seen").unwrap_or(false),
            updated: whole(kept, "updated"),
            modes: value(kept, "modes").unwrap_or_default(),
            ranks: value(kept, "ranks").unwrap_or_default(),
            season: whole(kept, "season"),
            identity: value(kept, "identity"),
            last: value(kept, "last"),
            matches: whole(kept, "matches"),
            heroes: value(kept, "heroes").unwrap_or_default(),
            heroes_at: date(kept, "heroesAt"),
            asked: date(kept, "asked"),
            wait_until: date(kept, "waitUntil"),
            not_public: value(kept, "notPublic").unwrap_or(false),
            not_found: value(kept, "notFound").unwrap_or(false),
            same_name: value(kept, "sameName").unwrap_or(false),
            code: whole(kept, "code"),
            bests: value(kept, "bests"),
            doubted: value(kept, "doubted").unwrap_or(false),
            blizzard_id: value(kept, "blizzardID"),
        })
    }

    fn write(&self) -> JsonValue {
        let mut kept = Object::new();
        put(&mut kept, "player", Some(&self.player));
        put(&mut kept, "seen", Some(self.seen));
        put(&mut kept, "updated", self.updated);
        put(&mut kept, "modes", Some(&self.modes));
        put(&mut kept, "ranks", Some(&self.ranks));
        put(&mut kept, "season", self.season);
        put(&mut kept, "identity", self.identity.as_ref());
        put(&mut kept, "last", self.last.as_ref());
        put(&mut kept, "matches", self.matches);
        put(&mut kept, "heroes", Some(&self.heroes));
        put(&mut kept, "heroesAt", self.heroes_at.map(since_2001));
        put(&mut kept, "asked", self.asked.map(since_2001));
        put(&mut kept, "waitUntil", self.wait_until.map(since_2001));
        put(&mut kept, "notPublic", Some(self.not_public));
        put(&mut kept, "notFound", Some(self.not_found));
        put(&mut kept, "sameName", Some(self.same_name));
        put(&mut kept, "code", self.code);
        put(&mut kept, "bests", self.bests.as_ref());
        put(&mut kept, "doubted", Some(self.doubted));
        put(&mut kept, "blizzardID", self.blizzard_id.as_ref());
        JsonValue::Object(kept)
    }
}

/// A field as it is kept; none when it is missing, null, or of another kind.
fn value<T: DeserializeOwned>(kept: &Object, key: &str) -> Option<T> {
    T::deserialize(kept.get(key)?).ok()
}

/// A whole number, also when written as "200.0" (Swift's decoder takes that for an Int).
fn whole(kept: &Object, key: &str) -> Option<i64> {
    i64::read(kept.get(key)?)
}

fn put(kept: &mut Object, key: &str, value: Option<impl Serialize>) {
    if let Some(value) = value.and_then(|value| serde_json::to_value(value).ok()) {
        kept.insert(key.to_string(), value);
    }
}

/// 2001 began: Swift keeps a Date in JSON as its seconds since then (JSONEncoder's default), with a fraction.
const YEAR_2001: Millis = 978_307_200_000;

fn since_2001(time: Millis) -> JsonValue {
    let since = time.saturating_sub(YEAR_2001);
    // Whole seconds without ".0", as Swift writes them.
    if since % 1_000 == 0 {
        (since / 1_000).into()
    } else {
        (since as f64 / 1_000.0).into()
    }
}

fn date(kept: &Object, key: &str) -> Option<Millis> {
    let number = kept.get(key)?.as_number()?;
    let since = match number.as_i64() {
        Some(seconds) => seconds.saturating_mul(1_000),
        // A number no time can be is still read (the cast keeps it in range): the record stays readable.
        None => (number.as_f64()? * 1_000.0).round() as Millis,
    };
    Some(since.saturating_add(YEAR_2001))
}

/// The records' file: read once (again when it changed on disk), written whole after a change. Safe from any
/// thread; no file means memory only.
pub(super) struct Records {
    path: Option<PathBuf>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// Each key's JSON as it is kept. What this version doesn't know in the file stays, and is written back.
    values: Object,
    /// The file as last read or written; none before the first read, and while it can't be read.
    stamp: Option<Stamp>,
    /// The file is there and couldn't be read: nothing is written over it.
    unreadable: bool,
}

impl Records {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            state: Mutex::default(),
        }
    }

    /// The record of the player whose profile the history holds.
    pub fn mine(&self) -> Option<Record> {
        record(&self.state().values, MINE)
    }

    /// Another player's record, while it waits apart.
    pub fn waiting(&self, player: &str) -> Option<Record> {
        let state = self.state();
        let other = record(&state.values, OTHER).filter(|other| other.player == player);
        other.or_else(|| parked(&state.values).remove(player))
    }

    pub fn save_mine(&self, record: &Record) {
        self.set(&mut self.state(), MINE, record.write());
    }

    /// Changes the records set aside. Six at most: ones never found go first, then the longest unasked.
    pub fn set_aside(&self, change: impl FnOnce(&mut BTreeMap<String, Record>)) {
        let mut state = self.state();
        let mut aside = parked(&state.values);
        change(&mut aside);
        while aside.len() > MOST_PARKED {
            // Swift: of two alike, whichever its dictionary gives first; here the first by name.
            let order = |record: &Record| (record.seen, record.asked.unwrap_or(Millis::MIN));
            let least = aside.iter().min_by_key(|(_, record)| order(record));
            let Some(gone) = least.map(|(player, _)| player.clone()) else {
                break;
            };
            aside.remove(&gone);
        }
        let written = aside
            .iter()
            .map(|(player, record)| (player.clone(), record.write()));
        self.set(&mut state, PARKED, JsonValue::Object(written.collect()));
    }

    /// The earlier build's single record goes once its player is found.
    pub fn forget_other(&self, player: &str) {
        let mut state = self.state();
        let found = record(&state.values, OTHER).is_some_and(|other| other.player == player);
        if found {
            state.values.remove(OTHER);
            self.write(&mut state);
        }
    }

    /// The HTTP code of the answer to the latest ask (the first of two asked at once).
    pub fn last_code(&self) -> Option<i64> {
        let state = self.state();
        let single = [MINE, OTHER].into_iter();
        let single = single.filter_map(|key| glance(state.values.get(key)?));
        let aside = state.values.get(PARKED).and_then(JsonValue::as_object);
        // All of the records set aside read, or none of them, as when they are read whole.
        let aside = aside.and_then(|aside| aside.values().map(glance).collect::<Option<Vec<_>>>());
        let mut latest: Option<(Millis, Option<i64>)> = None;
        for (asked, code) in single.chain(aside.unwrap_or_default()) {
            if latest.is_none_or(|(most, _)| most < asked) {
                latest = Some((asked, code));
            }
        }
        latest?.1
    }

    /// Every record as it is kept, for an erase to hand back.
    pub fn all(&self) -> Vec<(&'static str, JsonValue)> {
        let state = self.state();
        let kept = KEYS.into_iter();
        kept.filter_map(|key| Some((key, state.values.get(key)?.clone())))
            .collect()
    }

    /// What `all` gave comes back.
    pub fn put_back(&self, records: Vec<(&'static str, JsonValue)>) {
        let mut state = self.state();
        let mut changed = false;
        for (key, value) in records {
            changed |= state.values.get(key) != Some(&value);
            state.values.insert(key.to_string(), value);
        }
        if changed {
            self.write(&mut state);
        }
    }

    /// Every record goes, and the file with them when nothing else is in it.
    pub fn erase(&self) {
        let mut state = self.state();
        let before = state.values.len();
        for key in KEYS {
            state.values.remove(key);
        }
        if state.values.len() != before || state.values.is_empty() {
            self.write(&mut state);
        }
    }

    /// The state, read from the file first when that changed (or was never read). A thread that stopped in the
    /// middle of a change leaves the state as it was: still good to use.
    fn state(&self) -> MutexGuard<'_, State> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(path) = &self.path {
            let stamp = Stamp::of(path);
            if state.stamp.as_ref() != Some(&stamp) {
                match fs::read(path) {
                    // A file that isn't this: nothing kept, and the next change is written in its place.
                    Ok(data) => {
                        state.values = object(&data).unwrap_or_default();
                        (state.stamp, state.unreadable) = (Some(stamp), false);
                    }
                    // No file (or it went): nothing kept.
                    Err(error) if error.kind() == ErrorKind::NotFound => {
                        state.values.clear();
                        (state.stamp, state.unreadable) = (Some(stamp), false);
                    }
                    // There but unreadable (permissions, a drive away), as the history's file is told apart: what
                    // is in memory stays, the file is left as it is, and it is read again next time.
                    Err(_) => (state.stamp, state.unreadable) = (None, true),
                }
            }
        }
        state
    }

    /// Keeps a value under its key. One that is the same as before is not written again: a look that asked nothing
    /// costs the drive nothing.
    fn set(&self, state: &mut State, key: &str, value: JsonValue) {
        if state.values.get(key) == Some(&value) {
            return;
        }
        state.values.insert(key.to_string(), value);
        self.write(state);
    }

    /// The whole file, atomically; no file when there is nothing to keep. What can't be written stays in memory.
    fn write(&self, state: &mut State) {
        let Some(path) = &self.path else {
            return;
        };
        if state.values.is_empty() {
            let _ = fs::remove_file(path);
        } else if state.unreadable {
            // It may hold records this run never saw: they aren't written over.
        } else if let Ok(data) = serde_json::to_vec(&state.values) {
            let _ = write_atomic(path, &data);
        }
        // One that couldn't be read is looked at again next time.
        state.stamp = (!state.unreadable).then(|| Stamp::of(path));
    }
}

fn object(data: &[u8]) -> Option<Object> {
    match serde_json::from_slice(data).ok()? {
        JsonValue::Object(object) => Some(object),
        _ => None,
    }
}

fn record(values: &Object, key: &str) -> Option<Record> {
    Record::read(values.get(key)?)
}

/// The records set aside: all of them, or none when one can't be read (Swift decodes them as one dictionary).
fn parked(values: &Object) -> BTreeMap<String, Record> {
    let kept = values.get(PARKED).and_then(JsonValue::as_object);
    let read = kept.and_then(|kept| {
        let entry =
            |(player, kept): (&String, &JsonValue)| Some((player.clone(), Record::read(kept)?));
        kept.iter().map(entry).collect()
    });
    read.unwrap_or_default()
}

/// A record's last ask (the distant past when it never was) and its answer's code, without reading the rest.
fn glance(json: &JsonValue) -> Option<(Millis, Option<i64>)> {
    let kept = json.as_object()?;
    kept.get("player")?.as_str()?;
    let asked = date(kept, "asked").unwrap_or(Millis::MIN);
    Some((asked, whole(kept, "code")))
}

/// A file's identity, size and last change, or that it isn't there (as the history's file is told apart).
#[derive(PartialEq, Eq)]
struct Stamp {
    id: Option<u64>,
    size: Option<u64>,
    changed: Option<SystemTime>,
}

impl Stamp {
    fn of(path: &Path) -> Self {
        let info = fs::symlink_metadata(path).ok();
        Self {
            id: info.as_ref().and_then(identity),
            size: info.as_ref().map(fs::Metadata::len),
            changed: info.and_then(|info| info.modified().ok()),
        }
    }
}

#[cfg(unix)]
fn identity(info: &fs::Metadata) -> Option<u64> {
    Some(std::os::unix::fs::MetadataExt::ino(info))
}

// Windows gives a file no number this way: its size and time tell it apart.
#[cfg(not(unix))]
fn identity(_: &fs::Metadata) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::career::model::{CareerHero, ModeStats, Role, Tally};
    use crate::paths::TempFolder;
    use serde_json::json;

    /// 2027-01-15T08:00:00Z, which is 821,692,800 seconds after 2001 began.
    const START: Millis = 1_800_000_000_000;
    const SINCE_2001: i64 = 821_692_800;

    fn rank() -> CareerRank {
        CareerRank::new(Role::Tank, "gold", 2, "https://x/r.png")
    }
    fn numbers(entries: &[(&str, i64)]) -> BTreeMap<String, i64> {
        let named = entries.iter().map(|(key, value)| (key.to_string(), *value));
        named.collect()
    }
    /// A record with every field told.
    fn whole_record() -> Record {
        let stats = ModeStats {
            games: Tally::new(3, 2, 1),
            ..ModeStats::default()
        };
        let ana = CareerHero {
            name: "Ana".into(),
            portrait: None,
            role: Some(Role::Support),
        };
        Record {
            seen: true,
            updated: Some(1_799_999_000),
            modes: Modes::from([("competitive".to_string(), stats)]),
            ranks: vec![rank()],
            season: Some(25),
            identity: Some(CareerIdentity {
                name: "Player".into(),
                ..CareerIdentity::default()
            }),
            last: Some(LastSession {
                competitive: Tally::new(1, 1, 0),
                hero: Some("ana".into()),
                ..LastSession::default()
            }),
            matches: Some(4),
            heroes: Heroes::from([("ana".to_string(), ana)]),
            heroes_at: Some(START),
            asked: Some(START + 60_500),
            wait_until: Some(START + 600_000),
            not_public: true,
            not_found: true,
            same_name: true,
            code: Some(404),
            bests: Some(numbers(&[("kill_streak_best", 12)])),
            doubted: true,
            blizzard_id: Some("d152a59a|1db8f872".into()),
            ..Record::new("Player-1234")
        }
    }
    fn place(name: &str) -> (TempFolder, PathBuf) {
        let folder = TempFolder::new(name);
        let file = folder.path("ow-presence/career-profile.json");
        (folder, file)
    }
    fn open(file: &Path) -> Records {
        Records::new(Some(file.to_path_buf()))
    }
    fn on_disk(file: &Path) -> JsonValue {
        serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
    }
    fn asked(player: &str, minutes: i64, code: i64) -> Record {
        Record {
            asked: Some(START + minutes * 60_000),
            code: Some(code),
            ..Record::new(player)
        }
    }

    #[test]
    fn saved_as_swift_saves_it() {
        let nothing = json!({"played": 0, "won": 0, "lost": 0});
        let expected = json!({
            "player": "Player-1234", "seen": true, "updated": 1_799_999_000,
            "modes": {"competitive": {"games": {"played": 3, "won": 2, "lost": 1}, "heroes": {},
                                      "eliminations": 0, "deaths": 0, "damage": 0, "healing": 0, "bests": {}}},
            "ranks": [{"role": "tank", "division": "gold", "tier": 2, "icon": "https://x/r.png"}],
            "season": 25, "identity": {"name": "Player"},
            "last": {"competitive": {"played": 1, "won": 1, "lost": 0}, "quickplay": nothing, "hero": "ana",
                     "eliminations": 0, "deaths": 0, "damage": 0, "healing": 0, "promoted": false},
            "matches": 4, "heroes": {"ana": {"name": "Ana", "role": "support"}},
            // Dates as Swift's JSONEncoder keeps them: seconds since 2001, whole ones with no fraction.
            "heroesAt": SINCE_2001, "asked": 821_692_860.5, "waitUntil": SINCE_2001 + 600,
            "notPublic": true, "notFound": true, "sameName": true, "code": 404,
            "bests": {"kill_streak_best": 12}, "doubted": true, "blizzardID": "d152a59a|1db8f872"
        });
        let record = whole_record();
        assert_eq!(record.write(), expected);
        assert_eq!(Record::read(&expected), Some(record));
        // A new one: what isn't known isn't written.
        let bare = json!({
            "player": "Player-1234", "seen": false, "modes": {}, "ranks": [], "heroes": {},
            "notPublic": false, "notFound": false, "sameName": false, "doubted": false
        });
        assert_eq!(Record::new("Player-1234").write(), bare);
        assert_eq!(Record::read(&bare), Some(Record::new("Player-1234")));
    }

    #[test]
    fn what_an_earlier_or_later_version_kept_still_reads() {
        // Swift: CareerProfileTests.keptRecords' record. A field it lacks or can't be read takes its default, one
        // it doesn't know is skipped.
        let kept = json!({"player": "Player-1234", "seen": true, "updated": 100, "modes": "not this",
                          "ranks": [], "later": {"x": 1}, "asked": 800_000_000});
        let read = Record::read(&kept).unwrap();
        let expected = Record {
            seen: true,
            updated: Some(100),
            // 2026-05-09T06:13:20Z.
            asked: Some(1_778_307_200_000),
            ..Record::new("Player-1234")
        };
        assert_eq!(read, expected);
        // Only the player has to be there.
        assert_eq!(
            Record::read(&json!({"player": "P-123"})),
            Some(Record::new("P-123"))
        );
        for none in [
            json!({"seen": true}),
            json!({"player": 5}),
            json!({"player": null}),
            json!([]),
            json!("Player-1234"),
            json!(null),
        ] {
            assert_eq!(Record::read(&none), None, "{none}");
        }
        // Each field on its own: another kind, or null, is its default, and the rest still reads.
        let odd = json!({
            "player": "P-123", "seen": 1, "updated": "100", "modes": [], "ranks": [{"role": "flex"}],
            "season": 25.5, "identity": {}, "last": 5, "matches": true, "heroes": {"ana": {}},
            "heroesAt": "2027-01-15T08:00:00Z", "asked": null, "waitUntil": [], "notPublic": "yes",
            "notFound": null, "sameName": 0, "code": {}, "bests": {"x": "y"}, "doubted": "no", "blizzardID": 7
        });
        assert_eq!(Record::read(&odd), Some(Record::new("P-123")));
        let mixed = json!({
            "player": "P-123", "seen": "yes", "updated": 200.0, "season": 26, "matches": null,
            "ranks": [{"role": "tank", "division": "ultimate", "tier": 2, "icon": "https://x/r.png"}],
            "asked": 821_692_800.25, "notFound": true, "code": 404.0
        });
        let read = Record::read(&mixed).unwrap();
        assert_eq!((read.updated, read.season), (Some(200), Some(26)));
        assert_eq!(
            (read.seen, read.not_found, read.code),
            (false, true, Some(404))
        );
        assert_eq!(read.asked, Some(START + 250));
        assert_eq!(read.ranks[0].division, "champion");
        // A date out of all reason is still a date, and breaks nothing.
        let far =
            json!({"player": "P-123", "asked": 1e300, "waitUntil": -1e300, "heroesAt": i64::MAX});
        let read = Record::read(&far).unwrap();
        assert_eq!(
            (read.asked, read.heroes_at),
            (Some(Millis::MAX), Some(Millis::MAX))
        );
        assert_eq!(read.wait_until, Some(Millis::MIN + YEAR_2001));
        assert!(read.write().is_object());
    }

    #[test]
    fn what_a_wait_is_for_and_what_is_asked_by() {
        let mut record = Record::new("Twin-1234");
        assert_eq!(record.waiting(5), Status::Unavailable);
        record.same_name = true;
        assert_eq!(
            record.waiting(5),
            Status::Unavailable,
            "not without not found"
        );
        record.not_found = true;
        assert_eq!(record.waiting(5), Status::SameName { until: 5 });
        record.same_name = false;
        assert_eq!(record.waiting(5), Status::NotFound { until: 5 });
        record.not_public = true;
        assert_eq!(record.waiting(5), Status::NotPublic { until: 5 });
        assert_eq!(record.address(), "Twin-1234");
        record.blizzard_id = Some("d152a59a|1db8f872".into());
        assert_eq!(record.address(), "d152a59a|1db8f872");
    }

    #[test]
    fn the_card_from_a_record() {
        assert_eq!(Record::new("Player-1234").into_card(), None, "nothing seen");
        let record = whole_record();
        let card = record.clone().into_card().unwrap();
        assert_eq!(card.identity, record.identity);
        assert_eq!((&card.ranks, card.season), (&record.ranks, Some(25)));
        assert_eq!((&card.last, &card.totals), (&record.last, &record.modes));
        assert_eq!(card.hero.map(|hero| hero.name).as_deref(), Some("Ana"));
        assert_eq!(card.bests, numbers(&[("kill_streak_best", 12)]));
        // The page by what OverFast is asked by: Blizzard's id once known, else the BattleTag.
        assert_eq!(
            card.page.as_deref(),
            Some("https://overwatch.blizzard.com/en-us/career/d152a59a%7C1db8f872/")
        );
        let by_tag = Record {
            seen: true,
            ..Record::new("Player-1234")
        };
        let card = by_tag.into_card().unwrap();
        assert_eq!(
            card.page.as_deref(),
            Some("https://overwatch.blizzard.com/en-us/career/Player-1234/")
        );
        assert!(card.bests.is_empty() && card.hero.is_none());
    }

    #[test]
    fn one_file_under_the_names_swift_keeps_them_by() {
        let (_folder, file) = place("records-file");
        let records = open(&file);
        assert_eq!((records.mine(), records.last_code()), (None, None));
        assert!(
            !file.parent().unwrap().exists(),
            "nothing kept, nothing written"
        );
        let record = whole_record();
        records.save_mine(&record);
        records.set_aside(|aside| {
            aside.insert("Alt-5678".into(), asked("Alt-5678", 5, 200));
        });
        let expected = json!({
            "careerProfile": record.write(),
            "careerProfileParked": {"Alt-5678": asked("Alt-5678", 5, 200).write()}
        });
        assert_eq!(on_disk(&file), expected);
        // The next launch reads it, and another store on the same file sees what this one writes.
        let other = open(&file);
        assert_eq!(other.mine(), Some(record.clone()));
        assert_eq!(other.waiting("Alt-5678"), Some(asked("Alt-5678", 5, 200)));
        assert_eq!(other.waiting("Player-1234"), None, "not set aside");
        other.save_mine(&asked("Player-1234", 9, 500));
        assert_eq!(records.mine(), Some(asked("Player-1234", 9, 500)));
        assert_eq!(records.last_code(), Some(500));
        // The same again is not written again.
        let before = Stamp::of(&file);
        records.save_mine(&asked("Player-1234", 9, 500));
        records.set_aside(|_| {});
        assert!(Stamp::of(&file) == before);
        // Erase: the file goes, and what comes next starts it again.
        records.erase();
        assert!(!file.exists());
        assert_eq!((records.mine(), other.mine()), (None, None));
        assert!(other.all().is_empty());
        records.save_mine(&record);
        assert_eq!(open(&file).mine(), Some(record));
    }

    #[test]
    fn a_file_that_is_not_this_or_holds_more() {
        let (_folder, file) = place("records-odd");
        // Not JSON, or not an object: nothing kept, and the next change is written in its place.
        for unreadable in ["not json", "[1,2]", "", "5"] {
            write_atomic(&file, unreadable.as_bytes()).unwrap();
            let records = open(&file);
            assert_eq!(records.mine(), None, "{unreadable}");
            records.save_mine(&Record::new("Player-1234"));
            assert_eq!(open(&file).mine(), Some(Record::new("Player-1234")));
        }
        // What this version doesn't know stays, through a change and an erase; a record that can't be read is none.
        let later =
            json!({"careerProfile": {"seen": true}, "careerProfileLater": {"x": 1}, "v": 2});
        write_atomic(&file, later.to_string().as_bytes()).unwrap();
        let records = open(&file);
        assert_eq!((records.mine(), records.last_code()), (None, None));
        records.save_mine(&asked("Player-1234", 1, 200));
        assert_eq!(on_disk(&file)["careerProfileLater"], json!({"x": 1}));
        records.erase();
        assert_eq!(
            on_disk(&file),
            json!({"careerProfileLater": {"x": 1}, "v": 2})
        );
        // Thrown away by hand: a fresh start, not the old records written back.
        records.save_mine(&asked("Player-1234", 1, 200));
        fs::remove_file(&file).unwrap();
        assert_eq!(records.mine(), None);
        // A folder in the file's place can't be written: what was learned stays in memory.
        fs::create_dir_all(file.join("inside")).unwrap();
        let held = open(&file);
        held.save_mine(&asked("Player-1234", 2, 404));
        assert_eq!(held.last_code(), Some(404));
        assert!(file.is_dir());
    }

    /// As the history's file (history_store.rs: there_but_unreadable_nothing_is_kept_or_written_over_it), but what
    /// was learned stays in memory, as above.
    #[test]
    fn there_but_unreadable_it_is_kept_and_nothing_is_written_over_it() {
        let (_folder, file) = place("records-locked");
        let records = open(&file);
        records.save_mine(&whole_record());
        records.set_aside(|aside| {
            aside.insert("Alt-5678".into(), asked("Alt-5678", 2, 404));
        });
        #[cfg(unix)]
        let kept = fs::read(&file).unwrap();
        // A folder in the file's place can be read by no one (the tests may run as one who reads any file): what was
        // read before it came stays.
        fs::remove_file(&file).unwrap();
        fs::create_dir_all(file.join("inside")).unwrap();
        assert_eq!(records.mine(), Some(whole_record()));
        assert_eq!(records.waiting("Alt-5678"), Some(asked("Alt-5678", 2, 404)));
        // The file again, changed meanwhile: read once it can be.
        fs::remove_dir_all(&file).unwrap();
        let other = json!({"careerProfile": asked("Player-1234", 5, 200).write()});
        write_atomic(&file, other.to_string().as_bytes()).unwrap();
        assert_eq!(records.mine(), Some(asked("Player-1234", 5, 200)));
        assert_eq!(records.waiting("Alt-5678"), None);
        // The file's permissions taken away (a run under sudo left it another's).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let allow =
                |mode| fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            write_atomic(&file, &kept).unwrap();
            allow(0o000);
            if fs::read(&file).is_err() {
                let locked = open(&file);
                assert_eq!(locked.mine(), None);
                locked.save_mine(&Record::new("Player-1234"));
                assert_eq!(locked.mine(), Some(Record::new("Player-1234")));
                allow(0o644);
                assert_eq!(fs::read(&file).unwrap(), kept, "not written over");
                assert_eq!(locked.mine(), Some(whole_record()), "read once it can be");
                assert_eq!(locked.waiting("Alt-5678"), Some(asked("Alt-5678", 2, 404)));
                // An erase is still one: the file goes, and what is learned after is written again.
                allow(0o000);
                locked.erase();
                assert!(!file.exists());
                locked.save_mine(&asked("Player-1234", 6, 200));
                assert_eq!(open(&file).mine(), Some(asked("Player-1234", 6, 200)));
            }
            allow(0o644);
        }
    }

    #[test]
    fn in_memory_only() {
        let records = Records::new(None);
        records.save_mine(&asked("Player-1234", 1, 200));
        records.set_aside(|aside| {
            aside.insert("Alt-5678".into(), asked("Alt-5678", 2, 404));
        });
        assert_eq!(records.mine(), Some(asked("Player-1234", 1, 200)));
        assert_eq!(records.last_code(), Some(404));
        // What an erase takes comes back as it was.
        let taken = records.all();
        assert_eq!(taken.len(), 2);
        records.erase();
        assert_eq!((records.mine(), records.waiting("Alt-5678")), (None, None));
        records.put_back(taken);
        assert_eq!(records.mine(), Some(asked("Player-1234", 1, 200)));
        assert_eq!(records.waiting("Alt-5678"), Some(asked("Alt-5678", 2, 404)));
    }

    #[test]
    fn six_set_aside_at_most() {
        // Ones never found go first, then the longest unasked.
        let records = Records::new(None);
        let found = |player: &str, minutes: i64| Record {
            seen: true,
            ..asked(player, minutes, 200)
        };
        let add = |record: Record| {
            records.set_aside(|aside| {
                aside.insert(record.player.clone(), record);
            })
        };
        let names = |records: &Records| -> Vec<String> {
            let state = records.state();
            parked(&state.values).into_keys().collect()
        };
        add(found("Old-111", 0));
        add(found("Main-111", 50));
        for (index, player) in ["A-111", "B-111", "C-111", "D-111"].into_iter().enumerate() {
            add(asked(player, 10 + index as i64, 404));
        }
        assert_eq!(names(&records).len(), 6);
        // A seventh: the typo asked longest ago goes, not the player found before it.
        add(asked("E-111", 20, 404));
        assert_eq!(
            names(&records),
            ["B-111", "C-111", "D-111", "E-111", "Main-111", "Old-111"]
        );
        // One never asked at all is the first to go, even as it comes.
        add(Record::new("Never-111"));
        assert_eq!(names(&records).len(), 6);
        assert!(!names(&records).contains(&"Never-111".to_string()));
        // Only found ones left: the longest unasked.
        for player in ["F-111", "G-111", "H-111", "I-111", "J-111"] {
            add(found(player, 60));
        }
        assert_eq!(
            names(&records),
            ["F-111", "G-111", "H-111", "I-111", "J-111", "Main-111"]
        );
        // One of them that can't be read: none is, and the next change starts them over (as Swift's dictionary).
        let mut state = records.state();
        state.values[PARKED]["F-111"] = json!({"seen": true});
        drop(state);
        assert_eq!(records.waiting("Main-111"), None);
        assert_eq!(records.last_code(), None);
        add(asked("K-111", 70, 404));
        assert_eq!(names(&records), ["K-111"]);
    }

    #[test]
    fn the_earlier_builds_single_record() {
        // Read where it waits, counted for the last code, and gone once its player is found.
        let records = Records::new(None);
        let mut state = records.state();
        state
            .values
            .insert(OTHER.into(), asked("Alt-5678", 9, 503).write());
        drop(state);
        records.save_mine(&asked("Player-1234", 1, 200));
        assert_eq!(records.waiting("Alt-5678"), Some(asked("Alt-5678", 9, 503)));
        assert_eq!(
            records.waiting("alt-5678"),
            None,
            "capitals tell players apart"
        );
        assert_eq!(records.last_code(), Some(503));
        records.forget_other("Player-1234");
        assert!(records.waiting("Alt-5678").is_some());
        records.forget_other("Alt-5678");
        assert_eq!(records.waiting("Alt-5678"), None);
        assert_eq!(records.last_code(), Some(200));
        // Two asked at the same moment: the first (the history's player, then the ones set aside by name).
        records.set_aside(|aside| {
            aside.insert("B-111".into(), asked("B-111", 1, 404));
            aside.insert("A-111".into(), asked("A-111", 2, 429));
            aside.insert("C-111".into(), asked("C-111", 2, 500));
        });
        assert_eq!(records.last_code(), Some(429));
        // One never asked has no code to tell, but is still the latest when it is all there is.
        let fresh = Records::new(None);
        fresh.save_mine(&Record::new("Player-1234"));
        assert_eq!(fresh.last_code(), None);
    }

    #[test]
    fn a_files_stamp() {
        let (_folder, file) = place("records-stamp");
        let gone = Stamp::of(&file);
        assert!(gone.size.is_none() && gone.changed.is_none() && gone == Stamp::of(&file));
        write_atomic(&file, b"{}").unwrap();
        let first = Stamp::of(&file);
        assert!(first != gone && first == Stamp::of(&file));
        write_atomic(&file, b"{\"v\":1}").unwrap();
        assert!(Stamp::of(&file) != first);
    }
}
