//! The history's file (Swift: CareerHistoryStore, and CareerHistory's init(from:)).

use super::history::CareerHistory;
use crate::design::template::{JsonValue, Readable, Saved, Skipped};
use crate::paths::write_atomic;
use crate::time::iso8601;
use crate::Millis;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

/// Keeps the history in its file: read once (again when it changed on disk), written whole after each change. Safe
/// from any thread; no file means memory only.
// Swift: `standardURL` names the file's place. Here whoever makes the store says where (paths.rs has the folders).
pub struct CareerHistoryStore {
    path: Option<PathBuf>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    history: Option<Arc<CareerHistory>>,
    /// The file as last read or written: one changed or gone since (put back, trashed) is read again.
    stamp: Option<Stamp>,
    /// Not written: the file couldn't be read (it's kept as it is), or a newer version wrote it.
    keep: bool,
    /// Some entries couldn't be read: a copy of the file is made before the first write.
    copy_first: bool,
    /// Nothing is read or written from now on.
    closed: bool,
}

impl CareerHistoryStore {
    /// The file's name in the program's data folder.
    pub const FILE: &'static str = "career-history.json";

    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            state: Mutex::default(),
        }
    }

    /// The history as it is now.
    // Swift: a copy (its arrays are shared until one is changed); here the one kept is shared.
    pub fn current(&self) -> Arc<CareerHistory> {
        self.loaded(&mut self.state())
    }

    pub fn update(&self, change: impl FnOnce(&mut CareerHistory)) {
        let mut state = self.state();
        if state.closed {
            return;
        }
        let mut value = CareerHistory::clone(&self.loaded(&mut state));
        change(&mut value);
        let value = Arc::new(value);
        state.history = Some(value.clone());
        let Some(path) = self.path.as_deref().filter(|_| !state.keep) else {
            return;
        };
        if state.copy_first {
            copy_beside(path);
            state.copy_first = false;
        }
        if write(path, &value) {
            state.stamp = Some(Stamp::of(path));
        }
    }

    /// Erase: everything goes, the file too.
    pub fn erase(&self) {
        let mut state = self.state();
        if state.closed {
            return;
        }
        state.history = Some(Arc::default());
        state.keep = false;
        state.copy_first = false;
        if let Some(path) = &self.path {
            let _ = fs::remove_file(path);
            let _ = fs::remove_file(aside(path));
        }
        state.stamp = self.path.as_deref().map(Stamp::of);
    }

    /// The history is let go and nothing more is written (its folder was taken away).
    pub fn close(&self) {
        let mut state = self.state();
        state.closed = true;
        state.history = Some(Arc::default());
    }

    /// A thread that stopped in the middle of a change leaves the state as it was: still good to use.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn loaded(&self, state: &mut State) -> Arc<CareerHistory> {
        if state.closed {
            return state.history.clone().unwrap_or_default();
        }
        let path = self.path.as_deref();
        if state.history.is_some() && path.is_some_and(|path| Some(Stamp::of(path)) != state.stamp)
        {
            state.history = None;
        }
        if let Some(history) = &state.history {
            return history.clone();
        }
        let mut value = CareerHistory::default();
        state.keep = false;
        state.copy_first = false;
        match path.map(|path| (path, fs::read(path))) {
            Some((path, Ok(data))) => match read(&data) {
                Some((read, skipped)) => {
                    state.copy_first = skipped.count > 0;
                    state.keep = read.v > CareerHistory::FORMAT;
                    value = read;
                }
                // A file that can't be read at all is set aside, not written over.
                None => {
                    let aside = aside(path);
                    let _ = fs::remove_file(&aside);
                    let _ = fs::rename(path, &aside);
                }
            },
            // No file yet (or it went): a fresh start. And none at all: memory only.
            Some((_, Err(error))) if error.kind() == ErrorKind::NotFound => {}
            None => {}
            // There but unreadable (permissions, a drive away): nothing is kept in memory or written; asked again
            // next time.
            Some((_, Err(_))) => {
                state.keep = true;
                state.stamp = None;
                return Arc::new(value);
            }
        }
        let value = Arc::new(value);
        state.history = Some(value.clone());
        state.stamp = path.map(Stamp::of);
        value
    }
}

/// The file's history and what it had to leave out; none when it isn't one at all.
fn read(data: &[u8]) -> Option<(CareerHistory, Skipped)> {
    let json = serde_json::from_slice::<JsonValue>(data).ok()?;
    let mut skipped = Skipped::default();
    let history = CareerHistory::read_counting(&json, &mut skipped)?;
    Some((history, skipped))
}

/// Where a file that can't be read at all is put.
fn aside(path: &Path) -> PathBuf {
    path.with_extension("unreadable.json")
}

/// A copy of the file beside it, named by the day. A copy already made that day is left as it is.
fn copy_beside(path: &Path) {
    let today = iso8601::text(crate::now_millis());
    let day = today.get(..10).unwrap_or_default();
    let copy = path.with_extension(format!("kept-{day}.json"));
    if !copy.exists() {
        let _ = fs::copy(path, copy);
    }
}

/// Dates as text, so the file reads plainly to anyone who opens it. Whole and atomically; false when it wasn't.
fn write(path: &Path, history: &CareerHistory) -> bool {
    let data = if history.v < CareerHistory::FORMAT {
        let mut current = history.clone();
        current.v = CareerHistory::FORMAT;
        serde_json::to_vec(&current)
    } else {
        serde_json::to_vec(history)
    };
    data.is_ok_and(|data| write_atomic(path, &data).is_ok())
}

/// A file's identity and last change, or that it isn't there.
#[derive(PartialEq, Eq)]
struct Stamp {
    id: Option<u64>,
    changed: Option<SystemTime>,
}

impl Stamp {
    fn of(path: &Path) -> Self {
        let info = fs::symlink_metadata(path).ok();
        Self {
            id: info.as_ref().map(identity),
            changed: info.and_then(|info| info.modified().ok()),
        }
    }
}

#[cfg(unix)]
fn identity(info: &fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::ino(info)
}

// Swift: the file's number on its drive. Windows doesn't give one this way: the file's length stands in.
#[cfg(not(unix))]
fn identity(info: &fs::Metadata) -> u64 {
    info.len()
}

// A history from an earlier or later version still reads: what's missing is empty, and an unreadable entry is left
// out, not the file.

type Object = serde_json::Map<String, JsonValue>;

impl CareerHistory {
    /// The history as the file keeps it, counting what had to be left out (Swift: init(from:) with the decoder's
    /// `userInfo[.skipped]`). None when it isn't a history at all.
    pub fn read_counting(json: &JsonValue, skipped: &mut Skipped) -> Option<Self> {
        let kept = json.as_object()?;
        Some(Self {
            runs: list(kept, "runs", skipped),
            changes: list(kept, "changes", skipped),
            season: whole(kept, "season", skipped),
            season_seen: date(kept, "seasonSeen", skipped),
            season_follows: value(kept, "seasonFollows", skipped).unwrap_or(false),
            season_first: list(kept, "seasonFirst", skipped),
            season_peak: list(kept, "seasonPeak", skipped),
            last_season: value(kept, "lastSeason", skipped),
            looked: date(kept, "looked", skipped),
            hours: value(kept, "hours", skipped),
            player: value(kept, "player", skipped),
            parked: parked(kept, skipped),
            v: whole(kept, "v", skipped).unwrap_or(1),
        })
    }
}

/// A field that is there (and not null).
fn present<'a>(kept: &'a Object, key: &str) -> Option<&'a JsonValue> {
    kept.get(key).filter(|json| !json.is_null())
}

/// A field that may be missing: none then, and none (and counted) when it's there but can't be read.
fn value<T: DeserializeOwned>(kept: &Object, key: &str, skipped: &mut Skipped) -> Option<T> {
    let read = T::deserialize(present(kept, key)?).ok();
    skipped.count += usize::from(read.is_none());
    read
}

/// A whole number, also when written as "2.0" (Swift's decoder takes that for an Int): a newer format has to be
/// known for one.
fn whole(kept: &Object, key: &str, skipped: &mut Skipped) -> Option<i64> {
    let read = i64::read(present(kept, key)?);
    skipped.count += usize::from(read.is_none());
    read
}

fn date(kept: &Object, key: &str, skipped: &mut Skipped) -> Option<Millis> {
    let read = present(kept, key)?.as_str().and_then(iso8601::read);
    skipped.count += usize::from(read.is_none());
    read
}

/// A list keeps the entries it can read; one that is no list is empty (and counted).
fn list<T: DeserializeOwned>(kept: &Object, key: &str, skipped: &mut Skipped) -> Vec<T> {
    let Some(json) = present(kept, key) else {
        return Vec::new();
    };
    let Some(items) = json.as_array() else {
        skipped.count += 1;
        return Vec::new();
    };
    let read = |item: &JsonValue| T::deserialize(item).ok();
    let entries = items
        .iter()
        .map(|item| Readable::read_counting(item, skipped, read));
    entries.filter_map(|entry| entry.value).collect()
}

/// The other players' parts: all of them, or none when one isn't a history at all.
fn parked(kept: &Object, skipped: &mut Skipped) -> Option<BTreeMap<String, CareerHistory>> {
    let json = present(kept, "parked")?;
    let read = json.as_object().and_then(|parts| {
        let part = |(player, part): (&String, &JsonValue)| {
            Some((player.clone(), CareerHistory::read_counting(part, skipped)?))
        };
        parts.iter().map(part).collect()
    });
    skipped.count += usize::from(read.is_none());
    read
}

impl Saved for CareerHistory {
    fn read(json: &JsonValue) -> Option<Self> {
        Self::read_counting(json, &mut Skipped::default())
    }
    fn write(&self) -> JsonValue {
        serde_json::to_value(self).unwrap_or_default()
    }
}

impl<'de> Deserialize<'de> for CareerHistory {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let json = JsonValue::deserialize(deserializer)?;
        Self::read(&json).ok_or_else(|| serde::de::Error::custom("not a history"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::career::history::{HeroHours, Milestone, ProfileChange, SeasonStory};
    use crate::career::model::{CareerRank, LastSession, Modes, Role, Tally};
    use crate::paths::TempFolder;
    use crate::tracker::PlayedRun;
    use serde_json::json;

    /// 2027-01-15T08:00:00Z.
    const START: Millis = 1_800_000_000_000;
    const HOUR: Millis = 3_600_000;

    fn run(matches: Option<i64>) -> PlayedRun {
        PlayedRun {
            start: START,
            end: START + HOUR,
            matches,
            slept: None,
        }
    }
    fn rank() -> CareerRank {
        CareerRank::new(Role::Tank, "gold", 2, "https://x/r.png")
    }
    fn numbers(entries: &[(&str, i64)]) -> BTreeMap<String, i64> {
        let named = entries.iter().map(|(key, value)| (key.to_string(), *value));
        named.collect()
    }
    fn counted(text: &str) -> Option<(CareerHistory, usize)> {
        read(text.as_bytes()).map(|(history, skipped)| (history, skipped.count))
    }
    /// A store's folder and its file, in a folder of its own as Recall's is.
    fn place(name: &str) -> (TempFolder, PathBuf) {
        let folder = TempFolder::new(name);
        let file = folder.path("org.overwatch2mac.launcher/career-history.json");
        (folder, file)
    }
    fn open(file: &Path) -> CareerHistoryStore {
        CareerHistoryStore::new(Some(file.to_path_buf()))
    }
    /// The file replaced whole, as another program (or the player, putting it back) would.
    fn put(file: &Path, text: &str) {
        write_atomic(file, text.as_bytes()).unwrap();
    }
    fn on_disk(file: &Path) -> String {
        fs::read_to_string(file).unwrap_or_default()
    }
    fn beside(file: &Path) -> Vec<String> {
        let entries = fs::read_dir(file.parent().unwrap()).unwrap().flatten();
        let mut names: Vec<String> = entries
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    // Swift: CareerProfileTests.historyStore.

    #[test]
    fn written_as_plain_json_and_read_back() {
        let (_folder, file) = place("history-written");
        let store = open(&file);
        assert_eq!(*store.current(), CareerHistory::default());
        assert!(!file.exists() && !file.parent().unwrap().exists());
        store.update(|history| history.ran(run(Some(4)), START + HOUR));
        // Dates as text, and read back by the next launch.
        let text = on_disk(&file);
        assert!(text.contains("2027-01-15T08:00:00Z"), "{text}");
        let written = r#"{"runs":[{"start":"2027-01-15T08:00:00Z","end":"2027-01-15T09:00:00Z","matches":4}],"changes":[],"seasonFollows":false,"seasonFirst":[],"seasonPeak":[],"v":1}"#;
        assert_eq!(text, written);
        assert_eq!(open(&file).current().runs, [run(Some(4))]);
        assert_eq!(beside(&file), ["career-history.json"]);
        // Erase: the file goes.
        store.erase();
        assert_eq!(*store.current(), CareerHistory::default());
        assert!(!file.exists());
        store.update(|history| history.season = Some(3));
        assert_eq!(open(&file).current().season, Some(3), "and it starts again");
    }

    #[test]
    fn a_file_that_cannot_be_read_at_all_is_set_aside() {
        // A fresh start, rather than written over.
        let (_folder, file) = place("history-aside");
        let aside = file.with_file_name("career-history.unreadable.json");
        for unreadable in ["not json", "[1,2]", "{\"runs\":[]", "", "5"] {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, unreadable).unwrap();
            let fresh = open(&file);
            assert_eq!(*fresh.current(), CareerHistory::default());
            assert_eq!(fs::read_to_string(&aside).ok().as_deref(), Some(unreadable));
            assert!(!file.exists());
            // What comes next is written in its place, and the one set aside stays.
            fresh.update(|history| history.season = Some(9));
            assert_eq!(open(&file).current().season, Some(9));
            assert!(aside.exists());
            fresh.erase();
            assert!(!aside.exists() && !file.exists(), "Erase takes it too");
        }
    }

    #[test]
    fn a_file_with_entries_left_out_is_copied_before_it_is_written() {
        // Some entries this version can't read: the rest is kept.
        let (_folder, file) = place("history-copied");
        let partly = r#"{"runs":[{"start":"2027-01-15T08:00:00Z","end":"2027-01-15T09:00:00Z","matches":2},{"start":"soon"}],"later":true}"#;
        put(&file, partly);
        let some = open(&file);
        assert_eq!(some.current().runs.len(), 1);
        assert_eq!(beside(&file), ["career-history.json"], "not before a write");
        some.update(|history| history.looked = Some(START));
        let copies: Vec<String> = beside(&file)
            .into_iter()
            .filter(|name| name.starts_with("career-history.kept-"))
            .collect();
        let today = iso8601::text(crate::now_millis());
        assert_eq!(copies.len(), 1, "{copies:?}");
        // Named by the day (by the one before, should midnight have just passed).
        let named = copies[0].strip_prefix("career-history.kept-").unwrap();
        let day = named.strip_suffix(".json").unwrap();
        assert!(day.len() == 10 && day <= &today[..10], "{copies:?}");
        let copy = file.with_file_name(&copies[0]);
        assert_eq!(on_disk(&copy), partly);
        assert!(on_disk(&file).contains(r#""looked":"2027-01-15T08:00:00Z""#));
        assert!(!on_disk(&file).contains("soon") && !on_disk(&file).contains("later"));
        // Once: the next writes copy nothing more, and a copy made that day is never written over.
        some.update(|history| history.season = Some(4));
        assert_eq!(on_disk(&copy), partly);
        let again = r#"{"runs":[5],"season":8}"#;
        put(&file, again);
        let next = open(&file);
        next.update(|history| history.looked = Some(START));
        assert_eq!(next.current().season, Some(8));
        if beside(&file).len() == 2 {
            assert_eq!(on_disk(&copy), partly);
        }
        // Changed on disk (put back): read again. Gone (thrown away): a fresh start, not the old history
        // written back.
        put(&file, r#"{"runs":[]}"#);
        assert!(some.current().runs.is_empty() && some.current().looked.is_none());
        fs::remove_file(&file).unwrap();
        assert_eq!(*some.current(), CareerHistory::default());
        assert!(!file.exists());
    }

    #[test]
    fn a_newer_versions_file_is_never_written_over() {
        // Read, and kept as it is.
        let (_folder, file) = place("history-newer");
        let later = r#"{"v":2,"runs":[],"season":30}"#;
        put(&file, later);
        let newer = open(&file);
        newer.update(|history| history.looked = Some(START));
        assert_eq!(newer.current().season, Some(30));
        assert_eq!(newer.current().looked, Some(START));
        assert_eq!((newer.current().v, on_disk(&file).as_str()), (2, later));
        assert_eq!(beside(&file), ["career-history.json"]);
        // Written by a decimal's name, it is still newer.
        put(&file, r#"{"v":3.0,"season":31}"#);
        newer.update(|history| history.looked = Some(START));
        assert_eq!(
            (newer.current().v, on_disk(&file).as_str()),
            (3, r#"{"v":3.0,"season":31}"#)
        );
        // An older format (or one that says none) is written as this one.
        for older in [
            r#"{"v":0,"season":7}"#,
            r#"{"season":7}"#,
            r#"{"v":-4,"season":7}"#,
        ] {
            put(&file, older);
            let kept = open(&file);
            kept.update(|history| history.looked = Some(START));
            assert_eq!(kept.current().season, Some(7));
            let written: JsonValue = serde_json::from_str(&on_disk(&file)).unwrap();
            assert_eq!(
                (&written["v"], &written["season"]),
                (&json!(1), &json!(7)),
                "{older}"
            );
        }
        // Erase takes a newer one too, and what follows is written.
        put(&file, later);
        let erased = open(&file);
        assert_eq!(erased.current().v, 2);
        erased.erase();
        assert!(!file.exists());
        erased.update(|history| history.season = Some(1));
        assert!(on_disk(&file).contains(r#""season":1"#));
    }

    #[test]
    fn there_but_unreadable_nothing_is_kept_or_written_over_it() {
        // A folder in the file's place can be read by no one (the tests may run as one who reads any file).
        let (_folder, file) = place("history-locked");
        fs::create_dir_all(file.join("inside")).unwrap();
        let locked = open(&file);
        locked.update(|history| history.looked = Some(START));
        assert!(file.is_dir() && beside(&file) == ["career-history.json"]);
        assert_eq!(
            *locked.current(),
            CareerHistory::default(),
            "nothing kept in memory"
        );
        fs::remove_dir_all(&file).unwrap();
        put(&file, r#"{"runs":[],"season":31}"#);
        assert_eq!(locked.current().season, Some(31), "read once it can be");
        assert_eq!(locked.current().looked, None);
        // Swift's own: the file's permissions taken away.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let allow =
                |mode| fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            let kept = r#"{"runs":[],"season":32}"#;
            put(&file, kept);
            allow(0o000);
            if fs::read(&file).is_err() {
                let locked = open(&file);
                locked.update(|history| history.looked = Some(START));
                allow(0o644);
                assert_eq!(on_disk(&file), kept);
                assert_eq!(locked.current().season, Some(32), "read once it can be");
            }
            allow(0o644);
        }
        // Uninstall: let go, and nothing more is written.
        let before = on_disk(&file);
        locked.close();
        locked.update(|history| history.season = Some(99));
        locked.erase();
        assert_eq!(*locked.current(), CareerHistory::default());
        assert_eq!(on_disk(&file), before);
        put(&file, r#"{"season":40}"#);
        assert_eq!(*locked.current(), CareerHistory::default(), "nor read");
    }

    #[test]
    fn in_memory_only() {
        // The tests, a preview: nothing is written.
        let memory = CareerHistoryStore::new(None);
        memory.update(|history| history.ran(run(None), START));
        assert_eq!(memory.current().runs.len(), 1);
        memory.update(|history| history.season = Some(2));
        assert_eq!(
            (memory.current().runs.len(), memory.current().season),
            (1, Some(2))
        );
        memory.erase();
        assert_eq!(*memory.current(), CareerHistory::default());
        memory.update(|history| history.season = Some(3));
        memory.close();
        memory.update(|history| history.season = Some(4));
        assert_eq!(*memory.current(), CareerHistory::default());
    }

    #[test]
    fn two_stores_and_many_threads() {
        // Another store's write is seen (the file changed on disk), and changes from many threads all land.
        let (_folder, file) = place("history-shared");
        let (one, other) = (open(&file), open(&file));
        one.update(|history| history.season = Some(1));
        assert_eq!(other.current().season, Some(1));
        other.update(|history| history.season = Some(2));
        assert_eq!(one.current().season, Some(2));
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let one = &one;
                scope.spawn(move || {
                    for step in 0..5 {
                        let start = START + (thread * 5 + step) * HOUR;
                        let run = PlayedRun {
                            start,
                            end: start + 60_000,
                            matches: Some(step),
                            slept: None,
                        };
                        one.update(|history| history.ran(run, START));
                        let _ = one.current();
                    }
                });
            }
        });
        assert_eq!(one.current().runs.len(), 20);
        assert_eq!(open(&file).current().runs.len(), 20);
        assert_eq!(beside(&file), ["career-history.json"]);
        // A change that stops in the middle (a failed check in it) leaves the store good to use.
        let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            one.update(|_| panic!("stopped in the middle"));
        }));
        assert!(stopped.is_err());
        one.update(|history| history.season = Some(5));
        assert_eq!(
            (one.current().season, one.current().runs.len()),
            (Some(5), 20)
        );
    }

    // The file's shape: Swift's Codable, with dates as text.

    /// A history with every field told.
    fn whole() -> CareerHistory {
        let session = LastSession {
            competitive: Tally::new(2, 1, 1),
            ..LastSession::default()
        };
        let bare = ProfileChange::new(START, None, session.clone(), &Modes::new(), &Modes::new());
        let told = ProfileChange {
            season: Some(25),
            heroes: numbers(&[("ana", 600)]),
            rank_steps: Some(1),
            since: Some(START - HOUR),
            rank_moves: Some(numbers(&[("tank", 1)])),
            season_high: Some(rank()),
            milestone: Some(Milestone {
                hero: "ana".into(),
                hours: 10,
            }),
            ranked: Some(BTreeMap::from([(
                "tank".to_string(),
                vec!["gold 3".to_string(), "gold 2".to_string()],
            )])),
            ..ProfileChange::new(START + HOUR, None, session, &Modes::new(), &Modes::new())
        };
        let hours = HeroHours {
            heroes: numbers(&[("ana", 600)]),
            seen_games: numbers(&[("competitive", 2)]),
            seen: BTreeMap::from([("competitive".to_string(), numbers(&[("ana", 600)]))]),
            roles: Some(numbers(&[("support", 600)])),
            ..HeroHours::new(START)
        };
        let parked = CareerHistory {
            season: Some(24),
            player: Some("Alt-5678".into()),
            ..CareerHistory::default()
        };
        CareerHistory {
            runs: vec![run(Some(4))],
            changes: vec![bare, told],
            season: Some(25),
            season_seen: Some(START),
            season_follows: true,
            season_first: vec![rank()],
            season_peak: vec![rank()],
            last_season: Some(SeasonStory {
                season: 24,
                first: vec![],
                peak: vec![rank()],
                from: None,
                to: START,
            }),
            looked: Some(START + HOUR),
            hours: Some(hours),
            player: Some("Player-1234".into()),
            parked: Some(BTreeMap::from([("Alt-5678".to_string(), parked)])),
            v: 1,
        }
    }

    #[test]
    fn saved_as_swift_saves_it() {
        let rank =
            json!({"role": "tank", "division": "gold", "tier": 2, "icon": "https://x/r.png"});
        let nothing = json!({"played": 0, "won": 0, "lost": 0});
        let session = json!({
            "competitive": {"played": 2, "won": 1, "lost": 1}, "quickplay": nothing,
            "eliminations": 0, "deaths": 0, "damage": 0, "healing": 0, "promoted": false
        });
        let expected = json!({
            "runs": [{"start": "2027-01-15T08:00:00Z", "end": "2027-01-15T09:00:00Z", "matches": 4}],
            "changes": [
                {"at": "2027-01-15T08:00:00Z", "session": session, "heroes": {}},
                {"at": "2027-01-15T09:00:00Z", "season": 25, "session": session, "heroes": {"ana": 600},
                 "rankSteps": 1, "since": "2027-01-15T07:00:00Z", "rankMoves": {"tank": 1}, "seasonHigh": rank,
                 "milestone": {"hero": "ana", "hours": 10}, "ranked": {"tank": ["gold 3", "gold 2"]}}
            ],
            "season": 25, "seasonSeen": "2027-01-15T08:00:00Z", "seasonFollows": true,
            "seasonFirst": [rank], "seasonPeak": [rank],
            "lastSeason": {"season": 24, "first": [], "peak": [rank], "to": "2027-01-15T08:00:00Z"},
            "looked": "2027-01-15T09:00:00Z",
            "hours": {"since": "2027-01-15T08:00:00Z", "heroes": {"ana": 600}, "seenGames": {"competitive": 2},
                      "seen": {"competitive": {"ana": 600}}, "roles": {"support": 600}},
            "player": "Player-1234",
            "parked": {"Alt-5678": {"runs": [], "changes": [], "season": 24, "seasonFollows": false,
                                    "seasonFirst": [], "seasonPeak": [], "player": "Alt-5678", "v": 1}},
            "v": 1
        });
        let history = whole();
        assert_eq!(history.write(), expected);
        assert_eq!(serde_json::to_value(&history).unwrap(), expected);
        // And read back whole, nothing left out, through serde as through `Saved`.
        let mut skipped = Skipped::default();
        assert_eq!(
            CareerHistory::read_counting(&expected, &mut skipped),
            Some(history.clone())
        );
        assert_eq!(skipped.count, 0);
        assert_eq!(
            serde_json::from_value::<CareerHistory>(expected).unwrap(),
            history
        );
        // Nothing kept: what isn't known isn't written.
        let empty = json!({"runs": [], "changes": [], "seasonFollows": false, "seasonFirst": [], "seasonPeak": [], "v": 1});
        assert_eq!(CareerHistory::default().write(), empty);
        assert_eq!(CareerHistory::read(&empty), Some(CareerHistory::default()));
        assert_eq!(
            CareerHistory::read(&json!({})),
            Some(CareerHistory::default())
        );
        // Through the file too, parts set aside and all.
        let (_folder, file) = place("history-whole");
        open(&file).update(|kept| *kept = history.clone());
        assert_eq!(*open(&file).current(), history);
        assert_eq!(
            read(on_disk(&file).as_bytes()).map(|(_, skipped)| skipped.count),
            Some(0)
        );
    }

    #[test]
    fn what_an_older_version_kept_still_reads() {
        // Swift: CareerProfileTests.heroHours. A history from before the hours were kept reads as it was, with
        // none.
        let older = r#"{"runs":[{"start":"2027-01-15T08:00:00Z","end":"2027-01-15T09:00:00Z","matches":4}],"changes":[],"seasonFollows":false,"seasonFirst":[],"seasonPeak":[],"looked":"2027-01-15T09:00:00Z"}"#;
        let (read, skipped) = counted(older).unwrap();
        assert_eq!((read.runs.len(), &read.hours, skipped), (1, &None, 0));
        assert_eq!(
            (read.looked, read.v, &read.player),
            (Some(START + HOUR), 1, &None)
        );
        // An entry that can't be read is left out, not the whole history; what the file doesn't have is empty.
        let damaged = r#"{"runs":[{"start":"2027-01-15T08:00:00Z","end":"2027-01-15T09:00:00Z","matches":4},{"start":"not a date"}],"changes":[{"at":5}],"looked":"2027-01-15T09:00:00Z"}"#;
        let (partly, skipped) = counted(damaged).unwrap();
        assert_eq!((partly.runs.len(), partly.changes.len()), (1, 0));
        assert!(partly.looked.is_some() && !partly.season_follows);
        assert_eq!(skipped, 2);
        assert_eq!(
            serde_json::from_str::<CareerHistory>(damaged).unwrap(),
            partly
        );
        // Not a history at all.
        for other in ["[]", "5", "null", "\"history\"", "not json", ""] {
            assert_eq!(counted(other), None, "{other}");
            assert!(serde_json::from_str::<CareerHistory>(other).is_err());
        }
    }

    #[test]
    fn each_field_is_read_on_its_own() {
        // One of another kind than expected is left at its default, and counted; null is as good as missing.
        let odd = r#"{"runs":5,"changes":{"at":1},"season":"x","seasonSeen":12,"seasonFollows":"yes",
            "seasonFirst":"gold","seasonPeak":true,"lastSeason":{},"looked":"yesterday","hours":[],"player":7,
            "parked":[],"v":"2"}"#;
        assert_eq!(counted(odd), Some((CareerHistory::default(), 13)));
        let nulls = r#"{"runs":null,"changes":null,"season":null,"seasonSeen":null,"seasonFollows":null,
            "seasonFirst":null,"seasonPeak":null,"lastSeason":null,"looked":null,"hours":null,"player":null,
            "parked":null,"v":null,"later":null}"#;
        assert_eq!(counted(nulls), Some((CareerHistory::default(), 0)));
        // The rest still reads beside one that doesn't, whole numbers by a decimal's name too.
        let mixed = r#"{"season":26.0,"seasonSeen":"2027-01-15T08:00:00.250Z","seasonFollows":true,"looked":5,
            "seasonPeak":[{"role":"tank","division":"ultimate","tier":2,"icon":"https://x/r.png"},
                          {"role":"flex","division":"gold","tier":2,"icon":"https://x/r.png"}, null],
            "player":"Player-1234","v":1.5}"#;
        let (read, skipped) = counted(mixed).unwrap();
        assert_eq!(
            (read.season, read.season_seen, read.season_follows),
            (Some(26), Some(START + 250), true)
        );
        assert_eq!(
            (read.looked, read.player.as_deref(), read.v),
            (None, Some("Player-1234"), 1)
        );
        assert_eq!(
            read.season_peak,
            [CareerRank::new(
                Role::Tank,
                "champion",
                2,
                "https://x/r.png"
            )]
        );
        assert_eq!(skipped, 4);
        // A change needs its time, its session and its heroes, as in Swift; the rest may be missing, or more.
        let session = r#"{"competitive":{"played":1,"won":1,"lost":0},"quickplay":{"played":0,"won":0,"lost":0},
            "eliminations":0,"deaths":0,"damage":0,"healing":0,"promoted":false}"#;
        let changes = format!(
            r#"{{"changes":[{{"at":"2027-01-15T08:00:00Z","session":{session},"heroes":{{}},"later":[1]}},
                {{"at":"2027-01-15T08:00:00Z","session":{session}}},
                {{"at":"2027-01-15T08:00:00Z","heroes":{{}}}},
                {{"session":{session},"heroes":{{}}}},
                {{"at":"2027-01-15T08:00:00Z","session":{session},"heroes":{{}},"since":7}},
                {{"at":"2027-01-15T08:00:00Z","session":{session},"heroes":{{}},"since":null,"ranked":{{"tank":["gold 3"]}}}}]}}"#
        );
        let (read, skipped) = counted(&changes).unwrap();
        assert_eq!((read.changes.len(), skipped), (2, 4));
        assert_eq!(read.changes[0].session.competitive, Tally::new(1, 1, 0));
        assert_eq!(read.changes[1].ranked.as_ref().map(BTreeMap::len), Some(1));
        // The hours need all they count from.
        let hours = r#"{"hours":{"since":"2027-01-15T08:00:00Z","heroes":{"ana":5},"seenGames":{},"seen":{}}}"#;
        let (read, skipped) = counted(hours).unwrap();
        assert_eq!(
            (read.hours.map(|hours| hours.heroes), skipped),
            (Some(numbers(&[("ana", 5)])), 0)
        );
        let hours = r#"{"hours":{"since":"2027-01-15T08:00:00Z","heroes":{"ana":5},"seen":{}}}"#;
        assert_eq!(counted(hours), Some((CareerHistory::default(), 1)));
    }

    #[test]
    fn the_parts_set_aside_read_together() {
        // Each as a history of its own, what it leaves out counted with the rest.
        let parts = r#"{"parked":{"A-1":{"season":3,"runs":[1,2]},"B-2":{"v":7,"parked":{"C-3":{"looked":"2027-01-15T08:00:00Z"}}}}}"#;
        let (read, skipped) = counted(parts).unwrap();
        let parked = read.parked.unwrap();
        assert_eq!(skipped, 2);
        assert_eq!(
            (
                parked["A-1"].season,
                parked["A-1"].runs.len(),
                parked["B-2"].v
            ),
            (Some(3), 0, 7)
        );
        let inner = parked["B-2"].parked.as_ref().unwrap();
        assert_eq!(inner["C-3"].looked, Some(START));
        assert_eq!(read.v, 1, "a part's format is its own");
        // One that isn't a history at all: none of them is read.
        let (read, skipped) =
            counted(r#"{"parked":{"A-1":{"season":3},"B-2":5},"season":4}"#).unwrap();
        assert_eq!((read.parked, read.season, skipped), (None, Some(4), 1));
        assert_eq!(
            counted(r#"{"parked":{}}"#).unwrap().0.parked,
            Some(BTreeMap::new())
        );
        // Nested deeper than anything real: not read, and nothing breaks.
        let deep = "{\"parked\":{\"a\":".repeat(500) + "{}" + &"}}".repeat(500);
        assert_eq!(counted(&deep), None);
    }

    #[test]
    fn a_files_stamp() {
        let (_folder, file) = place("history-stamp");
        let gone = Stamp::of(&file);
        assert!(gone.id.is_none() && gone.changed.is_none() && gone == Stamp::of(&file));
        put(&file, "{}");
        let first = Stamp::of(&file);
        assert!(first.id.is_some() && first.changed.is_some());
        assert!(first != gone && first == Stamp::of(&file));
        // Replaced whole: another file under the same name.
        put(&file, "{\"runs\":[]}");
        assert!(Stamp::of(&file) != first);
        assert_eq!(
            aside(&file),
            file.with_file_name("career-history.unreadable.json")
        );
        assert_eq!(CareerHistoryStore::FILE, "career-history.json");
    }
}
