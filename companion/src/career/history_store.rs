//! The history's file (Swift: CareerHistoryStore, and CareerHistory's init(from:)).

use super::history::{CareerHistory, ProfileChange};
use crate::design::template::{JsonValue, Readable, Saved, Skipped};
use crate::paths::write_atomic;
use crate::time::iso8601;
use crate::tracker::PlayedRun;
use crate::Millis;
use serde::de::value::MapAccessDeserializer;
use serde::de::{DeserializeOwned, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::collections::BTreeMap;
use std::fmt;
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
    /// The last write failed: what is in memory is not in the file yet.
    unsaved: bool,
    /// Nothing is read or written from now on.
    closed: bool,
    /// The file was read since `current` last gave its memory back.
    read: bool,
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
        let mut state = self.state();
        let history = self.loaded(&mut state);
        let read = std::mem::take(&mut state.read);
        drop(state);
        // The file's text and what reading it took are let go: back to the system at once, not held for the hours
        // until the next read.
        if read {
            crate::give_back();
        }
        history
    }

    pub fn update(&self, change: impl FnOnce(&mut CareerHistory)) {
        let mut state = self.state();
        if state.closed {
            return;
        }
        let mut value = self.loaded(&mut state);
        // Changed where it is when nobody else holds it, and copied only when someone does (who then keeps the
        // history as it was). For that the store lets go of its own hold, but only where the file tells the same
        // history again: should `change` stop in the middle, what it left half changed is dropped and the file is
        // read at the next look. A store without a file to write (none, or one it may not write over), or whose last
        // write failed, keeps its hold, so the change is made on a copy, and one that stops leaves the history as
        // it was.
        if self.path.is_some() && !state.keep && !state.unsaved {
            state.history = None;
        }
        let history = Arc::make_mut(&mut value);
        change(history);
        // No room kept for entries to come: the next is a session away.
        history.runs.shrink_to_fit();
        history.changes.shrink_to_fit();
        state.history = Some(value.clone());
        let Some(path) = self.path.as_deref().filter(|_| !state.keep) else {
            return;
        };
        if state.copy_first {
            copy_beside(path);
            state.copy_first = false;
        }
        state.unsaved = !write(path, &value);
        if !state.unsaved {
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
        state.unsaved = false;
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
        state.unsaved = false;
        match path.map(|path| (path, fs::read(path))) {
            Some((path, Ok(data))) => {
                state.read = true;
                match read(&data) {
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
                }
            }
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
///
/// A year's file is nearly all its two long lists, the runs and the changes. Those are read an entry at a time, each
/// held as values only until the history has it; the little that is left is read as values, as all of it was. So
/// the file is never held whole as values beside the history made from it. What is read, what is left out and what
/// is refused are as `whole::read` has them, the reading this took the place of (the tests hold one against the
/// other).
fn read(data: &[u8]) -> Option<(CareerHistory, Skipped)> {
    let (mut runs, mut changes) = (Long::default(), Long::default());
    let file = File {
        runs: &mut runs,
        changes: &mut changes,
    };
    let mut json = serde_json::Deserializer::from_slice(data);
    let rest = json.deserialize_any(file).ok()?;
    json.end().ok()?;
    let mut skipped = Skipped::default();
    // The long lists aren't in the rest, so they read as empty there, with nothing counted.
    let mut history = CareerHistory::read_counting(&JsonValue::Object(rest?), &mut skipped)?;
    skipped.count += runs.left_out + changes.left_out;
    history.runs = runs.entries;
    history.changes = changes.entries;
    history.runs.shrink_to_fit();
    history.changes.shrink_to_fit();
    Some((history, skipped))
}

/// One of the file's long lists as `list` reads it: the entries that could be read, and how many values were left
/// out.
struct Long<T> {
    entries: Vec<T>,
    left_out: usize,
}

impl<T> Default for Long<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            left_out: 0,
        }
    }
}

impl<T: DeserializeOwned> Long<T> {
    /// The value under the list's name. Under a name that is there twice the last one counts, as in an object
    /// read whole: what an earlier one gave is forgotten.
    fn read<'de, A: MapAccess<'de>>(&mut self, object: &mut A) -> Result<(), A::Error> {
        *self = Self::default();
        let mut entry = |item: JsonValue| match T::deserialize(&item) {
            Ok(entry) => self.entries.push(entry),
            Err(_) => self.left_out += 1,
        };
        let listed = object.next_value_seed(Entries(&mut entry))?;
        // Null is as good as missing; anything else that is no list is empty, and counted.
        if matches!(listed, Listed::Other) {
            self.left_out = 1;
        }
        Ok(())
    }
}

/// Reads the file's outermost value: an object's long lists into `runs` and `changes`, and its other members as
/// values, the last of each name. None when it isn't an object (and so no history).
struct File<'a> {
    runs: &'a mut Long<PlayedRun>,
    changes: &'a mut Long<ProfileChange>,
}

impl<'de> Visitor<'de> for File<'_> {
    type Value = Option<Object>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, _: A) -> Result<Self::Value, A::Error> {
        // A list is no history, whatever is in it: read or refused, the file is none.
        Ok(None)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Value, A::Error> {
        let mut rest = Object::new();
        while let Some(key) = object.next_key::<String>()? {
            match key.as_str() {
                "runs" => self.runs.read(&mut object)?,
                "changes" => self.changes.read(&mut object)?,
                _ => {
                    let value = object.next_value()?;
                    rest.insert(key, value);
                }
            }
        }
        Ok(Some(rest))
    }
}

/// What was under a long list's name.
enum Listed {
    Null,
    List,
    Other,
}

/// Reads the value under a long list's name: each entry of a list is handed over as values and then let go.
struct Entries<'a>(&'a mut dyn FnMut(JsonValue));

impl<'de> DeserializeSeed<'de> for Entries<'_> {
    type Value = Listed;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Listed, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Entries<'_> {
    type Value = Listed;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Listed, E> {
        Ok(Listed::Other)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Listed, E> {
        Ok(Listed::Other)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Listed, E> {
        Ok(Listed::Other)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Listed, E> {
        Ok(Listed::Other)
    }

    fn visit_str<E>(self, _: &str) -> Result<Listed, E> {
        Ok(Listed::Other)
    }

    fn visit_unit<E>(self) -> Result<Listed, E> {
        Ok(Listed::Null)
    }

    fn visit_map<A: MapAccess<'de>>(self, object: A) -> Result<Listed, A::Error> {
        // Read to its end as values are, so that what is wrong in it is found as before.
        JsonValue::deserialize(MapAccessDeserializer::new(object))?;
        Ok(Listed::Other)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Listed, A::Error> {
        while let Some(item) = list.next_element::<JsonValue>()? {
            (self.0)(item);
        }
        Ok(Listed::List)
    }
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
    use crate::career::overfast::broken::{self, Dice, Maker, Part};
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
    // The file read an entry at a time, held against the reading it took the place of (`whole::read`).

    /// Both readings of one file, which have to agree; what they read.
    fn both(data: &[u8], case: &str) -> Option<(CareerHistory, Skipped)> {
        let (by_entry, whole) = (read(data), whole::read(data));
        if by_entry != whole {
            let shown = String::from_utf8_lossy(&data[..data.len().min(3000)]);
            panic!("{case}: read by entry {by_entry:?}\nread whole {whole:?}\nfrom {shown}");
        }
        by_entry
    }

    /// How many files both readings were given, how many of them they read, and what those left out.
    #[derive(Default)]
    struct Compared {
        all: usize,
        read: usize,
        /// Files read with something left out, and how much in all.
        partly: usize,
        left_out: usize,
    }

    impl Compared {
        fn check(&mut self, data: &[u8], case: &str) {
            self.all += 1;
            if let Some((_, skipped)) = both(data, case) {
                self.read += 1;
                self.partly += usize::from(skipped.count > 0);
                self.left_out += skipped.count;
            }
        }

        /// Enough of each kind for the comparison to mean something: read whole, read in part, refused.
        fn every_kind(&self, least: usize) -> bool {
            self.read - self.partly >= least
                && self.partly >= least
                && self.all - self.read >= least
        }
    }

    fn run_at(hour: i64, matches: Option<i64>) -> PlayedRun {
        PlayedRun {
            start: START + hour * HOUR,
            end: START + hour * HOUR + HOUR / 2,
            matches,
            slept: (hour % 7 == 3).then_some(90_500),
        }
    }

    /// A change as a look keeps it, with more or less told.
    fn change_at(hour: i64, dice: &mut Dice) -> ProfileChange {
        let session = LastSession {
            competitive: Tally::new(dice.below(9) as i64, dice.below(5) as i64, 1),
            hero: dice.one_in(2).then(|| "soldier-76".to_string()),
            rank: dice.one_in(3).then(rank),
            promoted: dice.one_in(4),
            ..LastSession::default()
        };
        let at = START + hour * HOUR;
        ProfileChange {
            season: dice.one_in(2).then_some(25),
            heroes: numbers(&[("ana", dice.below(4000) as i64), ("juno", 60)]),
            rank_steps: dice.one_in(3).then_some(1),
            since: dice.one_in(2).then_some(at - HOUR),
            rank_moves: dice.one_in(3).then(|| numbers(&[("tank", 1)])),
            season_high: dice.one_in(5).then(rank),
            milestone: dice.one_in(6).then(|| Milestone {
                hero: "ana".into(),
                hours: 10,
            }),
            ranked: dice.one_in(3).then(|| {
                BTreeMap::from([(
                    "tank".to_string(),
                    vec!["gold 3".to_string(), "gold 2".to_string()],
                )])
            }),
            ..ProfileChange::new(at, None, session, &Modes::new(), &Modes::new())
        }
    }

    /// One thing a session does to the history.
    #[derive(Clone)]
    enum Step {
        Ran(PlayedRun),
        Looked(Option<Box<ProfileChange>>, i64),
        Switched(&'static str),
        Put(Box<CareerHistory>),
    }

    impl Step {
        fn any(hour: i64, dice: &mut Dice) -> Self {
            match dice.below(12) {
                0..=4 => {
                    let matches = dice.one_in(3).then_some(dice.below(9) as i64);
                    // Now and then the game opened again within the second: the run kept is replaced.
                    let again = if dice.one_in(8) { 1 } else { 0 };
                    Step::Ran(run_at(hour - again, matches))
                }
                5..=9 => {
                    let change = dice.one_in(4).then(|| Box::new(change_at(hour, dice)));
                    Step::Looked(change, 24 + dice.below(3) as i64)
                }
                10 => Step::Switched(dice.pick(&["Player-1234", "Alt-5678", "Third-9"])),
                _ => Step::Put(Box::new(whole())),
            }
        }

        fn make(&self, history: &mut CareerHistory, hour: i64) {
            let now = START + hour * HOUR + HOUR;
            match self.clone() {
                Step::Ran(run) => history.ran(run, now),
                Step::Looked(change, season) => {
                    let found = [rank()];
                    let change = change.map(|change| *change);
                    history.looked(now, Some(season), &found, change, true, now);
                }
                Step::Switched(player) => history.switch_player(None, player),
                Step::Put(whole) => *history = *whole,
            }
        }
    }

    /// A history kept for so many sessions, as its file has it.
    fn kept_for(sessions: i64, dice: &mut Dice) -> Vec<u8> {
        let mut history = CareerHistory::default();
        for hour in 0..sessions {
            Step::Ran(run_at(hour * 24, Some(hour % 5))).make(&mut history, hour * 24);
            let change = Box::new(change_at(hour * 24, dice));
            Step::Looked(Some(change), 25).make(&mut history, hour * 24);
        }
        serde_json::to_vec(&history).unwrap()
    }

    // Files shaped like a history's, written with what no real one has (`broken::Maker`).

    /// The names a member is now and then given in place of its own.
    const NAMES: [&str; 18] = [
        "runs",
        "changes",
        "season",
        "seasonSeen",
        "seasonFollows",
        "seasonFirst",
        "seasonPeak",
        "lastSeason",
        "looked",
        "hours",
        "player",
        "parked",
        "v",
        "start",
        "end",
        "at",
        "session",
        "",
    ];

    /// A date, now and then one that is none.
    fn odd_date(maker: &mut Maker) {
        let dates = [
            "2027-01-15T08:00:00Z",
            "2027-01-15T09:00:00.250Z",
            "2026-03-01T23:59:59Z",
            "2027-06-30T00:00:00Z",
        ];
        let none = ["2027-01-15 08:00", "soon", "2027-02-30T08:00:00Z"];
        let wrong = maker.dice.one_in(15);
        let date = *maker.dice.pick(if wrong { &none[..] } else { &dates[..] });
        maker.text(date);
    }
    /// A small whole number, now and then one of any sort.
    fn odd_count(maker: &mut Maker) {
        if maker.dice.one_in(15) {
            maker.number();
        } else {
            let small = maker.dice.below(40).to_string();
            maker.put(&small);
        }
    }
    fn odd_numbers(maker: &mut Maker) {
        maker.object(&|maker| {
            for name in ["ana", "juno", "tank", "competitive"] {
                if maker.dice.one_in(2) {
                    maker.member(name, &odd_count);
                }
            }
        });
    }
    fn odd_flag(maker: &mut Maker) {
        let flag = *maker.dice.pick(&["true", "false"]);
        maker.put(flag);
    }
    fn odd_run(maker: &mut Maker) {
        maker.object(&|maker| {
            maker.member("start", &odd_date);
            maker.member("end", &odd_date);
            if maker.dice.one_in(2) {
                maker.member("matches", &odd_count);
            }
            if maker.dice.one_in(4) {
                maker.member("slept", &odd_count);
            }
        });
    }
    fn odd_tally(maker: &mut Maker) {
        maker.object(&|maker| {
            for name in ["played", "won", "lost"] {
                maker.member(name, &odd_count);
            }
        });
    }
    fn odd_rank(maker: &mut Maker) {
        let role = *maker
            .dice
            .pick(&["tank", "damage", "support", "open", "flex"]);
        let division = *maker.dice.pick(&["gold", "ultimate", "champion", "mythic"]);
        maker.object(&|maker| {
            maker.member("role", &|maker| maker.text(role));
            maker.member("division", &|maker| maker.text(division));
            maker.member("tier", &odd_count);
            maker.member("icon", &|maker| maker.text("https://x/r.png"));
        });
    }
    fn odd_ranks(maker: &mut Maker) {
        let count = maker.dice.below(3);
        maker.list(count, &odd_rank);
    }
    fn odd_session(maker: &mut Maker) {
        maker.object(&|maker| {
            maker.member("competitive", &odd_tally);
            maker.member("quickplay", &odd_tally);
            for name in ["eliminations", "deaths", "damage", "healing"] {
                maker.member(name, &odd_count);
            }
            maker.member("promoted", &odd_flag);
            if maker.dice.one_in(3) {
                maker.member("rank", &odd_rank);
            }
            if maker.dice.one_in(3) {
                maker.member("hero", &|maker| maker.text("soldier-76"));
            }
        });
    }
    fn odd_change(maker: &mut Maker) {
        maker.object(&|maker| {
            maker.member("at", &odd_date);
            maker.member("session", &odd_session);
            maker.member("heroes", &odd_numbers);
            if maker.dice.one_in(2) {
                maker.member("season", &odd_count);
            }
            if maker.dice.one_in(3) {
                maker.member("since", &odd_date);
            }
            if maker.dice.one_in(3) {
                maker.member("rankMoves", &odd_numbers);
            }
            if maker.dice.one_in(4) {
                maker.member("seasonHigh", &odd_rank);
            }
            if maker.dice.one_in(4) {
                maker.member("ranked", &|maker| {
                    maker.object(&|maker| {
                        maker.member("tank", &|maker| {
                            maker.list(2, &|maker| maker.text("gold 3"))
                        });
                    });
                });
            }
        });
    }
    fn odd_hours(maker: &mut Maker) {
        maker.object(&|maker| {
            maker.member("since", &odd_date);
            maker.member("heroes", &odd_numbers);
            maker.member("seenGames", &odd_numbers);
            maker.member("seen", &|maker| {
                maker.object(&|maker| maker.member("competitive", &odd_numbers));
            });
            if maker.dice.one_in(2) {
                maker.member("roles", &odd_numbers);
            }
        });
    }
    fn odd_story(maker: &mut Maker) {
        maker.object(&|maker| {
            maker.member("season", &odd_count);
            maker.member("first", &odd_ranks);
            maker.member("peak", &odd_ranks);
            maker.member("to", &odd_date);
        });
    }
    /// A history, with other players' parts down to `parts` deep.
    fn odd_history(maker: &mut Maker, parts: usize) {
        maker.object(&|maker| {
            let sometimes: [(&str, Part); 10] = [
                ("season", &odd_count),
                ("seasonSeen", &odd_date),
                ("seasonFollows", &odd_flag),
                ("seasonFirst", &odd_ranks),
                ("seasonPeak", &odd_ranks),
                ("lastSeason", &odd_story),
                ("looked", &odd_date),
                ("hours", &odd_hours),
                ("player", &|maker| maker.text("Player-1234")),
                ("v", &|maker| {
                    let format = *maker.dice.pick(&["1", "1", "0", "2", "1.0", "2.0", "-4"]);
                    maker.put(format);
                }),
            ];
            // The long lists first, last or in the middle, and now and then not at all.
            let lists_at = maker.dice.below(sometimes.len() + 1);
            for (at, (name, value)) in sometimes.iter().enumerate() {
                if at == lists_at {
                    odd_lists(maker);
                }
                if maker.dice.one_in(2) {
                    maker.member(name, value);
                }
            }
            if lists_at == sometimes.len() {
                odd_lists(maker);
            }
            if parts > 0 && maker.dice.one_in(3) {
                maker.member("parked", &|maker| {
                    maker.object(&|maker| {
                        for player in ["Alt-5678", "Third-9"] {
                            if maker.dice.one_in(2) {
                                maker.member(player, &|maker| odd_history(maker, parts - 1));
                            }
                        }
                    });
                });
            }
        });
    }
    fn odd_lists(maker: &mut Maker) {
        if !maker.dice.one_in(6) {
            let count = maker.dice.below(7);
            maker.member("runs", &|maker| maker.list(count, &odd_run));
        }
        if !maker.dice.one_in(6) {
            let count = maker.dice.below(5);
            maker.member("changes", &|maker| maker.list(count, &odd_change));
        }
    }

    #[test]
    fn entries_one_at_a_time_read_the_files_no_real_history_is() {
        // Written by hand: the long lists missing, null, of another kind, twice; what the reading itself refuses,
        // before, in and after them; the depth past which nothing is read.
        let run = r#"{"start":"2027-01-15T08:00:00Z","end":"2027-01-15T09:00:00Z","matches":4}"#;
        let mut cases: Vec<Vec<u8>> = [
            "",
            " ",
            "{}",
            "[]",
            "[1,{\"a\":[]}]",
            "[1,{\"a\":[]},1e999]",
            "[\"\\ud800\"]",
            "null",
            "3",
            "true",
            "\"runs\"",
            r#"{"runs":null,"changes":7}"#,
            r#"{"runs":7,"changes":null}"#,
            r#"{"runs":{"a":1},"changes":"x"}"#,
            r#"{"runs":{"a":1e999}}"#,
            r#"{"runs":{"a":1,}}"#,
            r#"{"runs":{"a":"\ud800"}}"#,
            r#"{"runs":{1:2}}"#,
            r#"{"runs":true,"changes":2.5}"#,
            r#"{"runs":[1,null,{},"x",[],true],"changes":[{},3]}"#,
            r#"{"runs":[],"runs":4,"v":2}"#,
            r#"{"runs":4,"runs":[],"v":"2.0"}"#,
            r#"{"runs":[{}],"runs":null}"#,
            r#"{"runs":null,"runs":[{}]}"#,
            r#"{"runs":[{},{}],"changes":[3],"runs":[{}],"changes":null}"#,
            r#"{"v":99,"runs":[1e999]}"#,
            r#"{"runs":[1e999],"v":99}"#,
            r#"{"runs":[1,2,"#,
            r#"{"runs":[1,2],"#,
            r#"{"runs":[1,2]"#,
            r#"{"runs":[1 2]}"#,
            r#"{"runs":[1,]}"#,
            r#"{"runs":["\ud800"]}"#,
            r#"{"runs":[]} x"#,
            r#"{"runs":[]}{}"#,
            r#"{"runs":[],}"#,
            r#"{"changes":[{"at":"2027-01-15T08:00:00Z"}],"season":1e999}"#,
            r#"{"parked":{"a":{"runs":[1]}}}"#,
            r#"{"parked":{"a":{"runs":[1],"changes":{}}},"runs":[1],"changes":[2,3]}"#,
            r#"{"parked":{"a":3},"changes":[1]}"#,
            r#"{"changes":true,"season":"x","hours":[1]}"#,
            "\u{feff}{\"runs\":[]}",
            " {\r\n\t\"runs\" : [ ] , \"changes\" : [ ] } \n",
        ]
        .into_iter()
        .map(|case| case.as_bytes().to_vec())
        .collect();
        for case in [
            format!(r#"{{"runs":[{run}]}}"#),
            format!(r#"{{"runs":[{run},{run},7,{run}]}}"#),
            format!(r#"{{"runs":[{run}],"runs":[]}}"#),
            format!(r#"{{"runs":[],"runs":[{run}]}}"#),
            format!(r#"{{"runs":[{run},5],"runs":{{}}}}"#),
            format!(r#"{{"changes":[{run}],"runs":[{run}]}}"#),
            format!(r#"{{"runs":[[{run}]]}}"#),
            format!(r#"{{"runs":{run}}}"#),
            format!(r#"{{"Runs":[{run}],"runs ":[{run}]}}"#),
        ] {
            cases.push(case.into_bytes());
        }
        // Text that isn't, in an entry and in a name.
        cases.push(b"{\"runs\":[\"\xff\"]}".to_vec());
        cases.push(b"{\"runs\":[{\"\xff\":1}]}".to_vec());
        cases.push(b"{\"\xff\":1,\"runs\":[]}".to_vec());
        // Lists in lists: read down to a depth and no further, in a long list as anywhere else.
        for deep in [
            1, 2, 100, 119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 130, 300,
        ] {
            let nest = "[".repeat(deep) + &"]".repeat(deep);
            let objects = "{\"a\":".repeat(deep) + "1" + &"}".repeat(deep);
            for inside in [nest, objects] {
                cases.push(format!(r#"{{"runs":[{inside}]}}"#).into_bytes());
                cases.push(format!(r#"{{"runs":{inside}}}"#).into_bytes());
                cases.push(format!(r#"{{"changes":[1,{inside}],"runs":[]}}"#).into_bytes());
                cases.push(format!(r#"{{"hours":{inside}}}"#).into_bytes());
                cases.push(format!(r#"{{"parked":{{"a":{{"runs":[{inside}]}}}}}}"#).into_bytes());
                cases.push(inside.into_bytes());
            }
        }
        let mut compared = Compared::default();
        for case in &cases {
            compared.check(case, "by hand");
        }
        assert!(
            compared.every_kind(20),
            "{} and {} of {}",
            compared.read,
            compared.partly,
            compared.all
        );
        // The reading by itself, where the answer is known.
        let counted = |text: &str| {
            read(text.as_bytes()).map(|(history, skipped)| (history.runs.len(), skipped.count))
        };
        assert_eq!(
            counted(&format!(r#"{{"runs":[{run},{run},7,{run}]}}"#)),
            Some((3, 1))
        );
        assert_eq!(
            counted(&format!(r#"{{"runs":[{run},5],"runs":{{}}}}"#)),
            Some((0, 1))
        );
        assert_eq!(
            counted(&format!(r#"{{"runs":[5,6],"runs":[{run}]}}"#)),
            Some((1, 0))
        );
        assert_eq!(
            counted(&format!(
                r#"{{"runs":[5,6],"runs":null,"changes":[{run}]}}"#
            )),
            Some((0, 1))
        );
        assert_eq!(counted(r#"{"runs":[1e999],"v":99}"#), None);
        assert_eq!(counted(r#"[1,{"a":[]},1e999]"#), None);
    }

    #[test]
    fn entries_one_at_a_time_read_as_the_whole_file_was_read() {
        // The same inputs on every run and every system: the dice start where they are told to.
        let mut dice = Dice::new(0x0415_7027_2026);
        // Files as the program writes them (a few sessions, and a year of them), and the files of the tests above.
        let year = kept_for(330, &mut dice);
        assert!(year.len() > 100_000, "{}", year.len());
        let (history, skipped) = both(&year, "a year").expect("a year's history");
        assert_eq!(
            (history.runs.len(), history.changes.len(), skipped.count),
            (330, 330, 0)
        );
        let mut samples = vec![
            serde_json::to_vec(&whole()).unwrap(),
            kept_for(3, &mut dice),
            kept_for(12, &mut dice),
        ];
        let texts = [
            r#"{"runs":[{"start":"2027-01-15T08:00:00Z","end":"2027-01-15T09:00:00Z","matches":2},{"start":"soon"}],"later":true}"#,
            r#"{"runs":[{"start":"2027-01-15T08:00:00Z","end":"2027-01-15T09:00:00Z","matches":4},{"start":"not a date"}],"changes":[{"at":5}],"looked":"2027-01-15T09:00:00Z"}"#,
            r#"{"runs":5,"changes":{"at":1},"season":"x","seasonSeen":12,"seasonFollows":"yes","seasonFirst":"gold","seasonPeak":true,"lastSeason":{},"looked":"yesterday","hours":[],"player":7,"parked":[],"v":"2"}"#,
            r#"{"parked":{"A-1":{"season":3,"runs":[1,2]},"B-2":{"v":7,"parked":{"C-3":{"looked":"2027-01-15T08:00:00Z"}}}}}"#,
            r#"{"v":2,"runs":[],"season":30}"#,
        ];
        samples.extend(texts.map(|text| text.as_bytes().to_vec()));
        // Each broken: cut, doubled, a byte or a bit changed, a member or an entry gone or twice, a value of
        // another kind; once, or a few times over.
        let mut broken = Compared::default();
        for (at, sample) in samples.iter().enumerate() {
            broken.check(sample, "a sample file");
            for round in 0..1200 {
                let mut file = sample.clone();
                for _ in 0..1 + dice.below(3) {
                    broken::once(&mut dice, &mut file);
                }
                broken.check(&file, &format!("sample {at}, broken {round}"));
            }
        }
        assert!(
            broken.all > 9000 && broken.every_kind(500),
            "{} and {} of {}",
            broken.read,
            broken.partly,
            broken.all
        );
        // Files written wrong from the start: half of them still JSON, with kinds, names, dates and numbers no
        // history has; half with what isn't JSON too.
        let mut written = Compared::default();
        for round in 0..5000 {
            let faulty = round % 2 == 1;
            let mut file = Maker::write(&mut dice, faulty, &NAMES, &|maker| odd_history(maker, 2));
            written.check(&file, &format!("written {round}"));
            if round % 4 == 0 {
                broken::once(&mut dice, &mut file);
                written.check(&file, &format!("written {round}, broken"));
            }
        }
        // Nearly every one of these that reads leaves something out: the counts have to agree, not only the history.
        let refused = written.all - written.read;
        assert!(
            written.all == 6250 && written.partly > 2000 && refused > 2000,
            "{} and {} of {}",
            written.read,
            written.partly,
            written.all
        );
        assert!(written.left_out > 5000, "{} left out", written.left_out);
        // A year's file, broken.
        let mut long = Compared::default();
        for round in 0..30 {
            let mut file = year.clone();
            broken::once(&mut dice, &mut file);
            long.check(&file, &format!("a year, broken {round}"));
        }
        assert!(
            long.read >= 5 && long.all - long.read >= 5,
            "{} of {}",
            long.read,
            long.all
        );
    }

    // A change made where the history is, held against the copy every change used to make.

    /// The store's `update` as it was: the history copied, the copy changed, kept and written.
    fn update_on_a_copy(store: &CareerHistoryStore, change: impl FnOnce(&mut CareerHistory)) {
        let mut state = store.state();
        if state.closed {
            return;
        }
        let mut value = CareerHistory::clone(&store.loaded(&mut state));
        change(&mut value);
        let value = Arc::new(value);
        state.history = Some(value.clone());
        let Some(path) = store.path.as_deref().filter(|_| !state.keep) else {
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

    /// The files beside a history's, the day in a copy's name left out (midnight may pass between two stores).
    fn beside_whatever_the_day(file: &Path) -> Vec<String> {
        let named = beside(file).into_iter().map(|name| {
            let copy = name.strip_prefix("career-history.kept-");
            copy.map_or(name.clone(), |_| "career-history.kept".to_string())
        });
        named.collect()
    }

    #[test]
    fn a_change_writes_the_file_it_always_wrote() {
        let (_one, in_place_file) = place("history-in-place");
        let (_other, copied_file) = place("history-on-a-copy");
        let (in_place, copied) = (open(&in_place_file), open(&copied_file));
        let mut dice = Dice::new(0x0A9_2026);
        // Files from outside: an older format, entries this version can't read, a newer format (never written
        // over), nothing readable at all.
        let outside = [
            r#"{"v":0,"season":7,"runs":[{"start":"2027-01-15T08:00:00Z","end":"2027-01-15T09:00:00Z"}]}"#,
            r#"{"runs":[{"start":"2027-01-15T08:00:00Z","end":"2027-01-15T09:00:00Z","matches":2},{"start":"soon"}],"later":true}"#,
            r#"{"v":2,"runs":[],"season":30}"#,
            "not json",
            "{}",
        ];
        let mut readers: Vec<(Arc<CareerHistory>, CareerHistory)> = Vec::new();
        let (mut written, mut differing) = (0, std::collections::BTreeSet::new());
        for hour in 0..600 {
            match dice.below(30) {
                0 => {
                    let mut text = dice.pick(&outside).to_string();
                    // Windows tells a file replaced by its length and time: never the length it had.
                    let length = |file: &Path| fs::metadata(file).map(|file| file.len()).ok();
                    while [length(&in_place_file), length(&copied_file)]
                        .contains(&Some(text.len() as u64))
                    {
                        text.push(' ');
                    }
                    put(&in_place_file, &text);
                    put(&copied_file, &text);
                }
                1 => {
                    in_place.erase();
                    copied.erase();
                }
                2 => {
                    let _ = fs::remove_file(&in_place_file);
                    let _ = fs::remove_file(&copied_file);
                }
                _ => {}
            }
            // Now and then someone holds the history through the change (the card being made, an export).
            if dice.one_in(4) {
                let held = in_place.current();
                readers.push((held.clone(), CareerHistory::clone(&held)));
            }
            let step = Step::any(hour, &mut dice);
            in_place.update(|history| step.make(history, hour));
            update_on_a_copy(&copied, |history| step.make(history, hour));
            let (one, other) = (fs::read(&in_place_file).ok(), fs::read(&copied_file).ok());
            assert!(one == other, "the files differ after change {hour}");
            assert_eq!(
                *in_place.current(),
                *copied.current(),
                "after change {hour}"
            );
            assert_eq!(
                beside_whatever_the_day(&in_place_file),
                beside_whatever_the_day(&copied_file),
                "after change {hour}"
            );
            // Whoever held the history still has it as it was.
            assert!(
                readers.iter().all(|(held, was)| **held == *was),
                "after change {hour}"
            );
            if readers.len() > 3 {
                readers.clear();
            }
            written += usize::from(one.is_some());
            differing.extend(one);
        }
        // The comparison met hundreds of files, most of them different.
        assert!(
            written > 400 && differing.len() > 300,
            "{written} written, {} of them different",
            differing.len()
        );
    }

    #[test]
    fn a_change_is_made_where_the_history_is_unless_someone_holds_it() {
        let (_folder, file) = place("history-held");
        let store = open(&file);
        let place_of = |store: &CareerHistoryStore| Arc::as_ptr(&store.current());
        for hour in 0..40 {
            store.update(|history| history.ran(run_at(hour, None), START));
        }
        // Nobody holds it: changed where it is, with no copy made.
        // (Looked at after each single change: a copy is made while the old one is still there, so never where
        // the old one is.)
        let before = place_of(&store);
        store.update(|history| history.ran(run_at(40, None), START));
        assert_eq!(place_of(&store), before);
        store.update(|history| history.looked = Some(START));
        assert_eq!(place_of(&store), before);
        // Someone does: theirs stays as it was, the store's is another.
        let held = store.current();
        store.update(|history| history.ran(run_at(41, None), START));
        assert_eq!((held.runs.len(), store.current().runs.len()), (41, 42));
        assert_ne!(place_of(&store), Arc::as_ptr(&held));
        assert_eq!(*open(&file).current(), *store.current());
        // No room is kept for entries to come, after a change as after reading the file.
        let mut dice = Dice::new(41);
        store.update(|history| {
            for hour in 0..41 {
                history.looked(
                    START,
                    Some(25),
                    &[],
                    Some(change_at(hour, &mut dice)),
                    true,
                    START,
                );
            }
        });
        for kept in [store.current(), open(&file).current()] {
            assert_eq!((kept.runs.len(), kept.changes.len()), (42, 41));
            assert_eq!(kept.runs.capacity(), kept.runs.len());
            assert_eq!(kept.changes.capacity(), kept.changes.len());
        }
        // In memory only, or beside a file that isn't written over: a copy as before, and the same history.
        let memory = CareerHistoryStore::new(None);
        memory.update(|history| history.ran(run_at(0, None), START));
        let held = memory.current();
        memory.update(|history| history.ran(run_at(1, None), START));
        assert_eq!((held.runs.len(), memory.current().runs.len()), (1, 2));
    }

    #[test]
    fn a_change_that_stops_in_the_middle_leaves_the_history_as_it_was() {
        let stopped = |store: &CareerHistoryStore| {
            let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                store.update(|history| {
                    history.runs.clear();
                    history.season = Some(99);
                    panic!("stopped in the middle");
                });
            }));
            assert!(stopped.is_err());
        };
        // With a file: what the file has, which is the history as it was.
        let (_folder, file) = place("history-stopped");
        let store = open(&file);
        store.update(|history| history.ran(run_at(0, Some(2)), START));
        store.update(|history| history.season = Some(25));
        let (was, written) = (store.current(), on_disk(&file));
        stopped(&store);
        assert_eq!(*store.current(), *was);
        assert_eq!(on_disk(&file), written);
        store.update(|history| history.looked = Some(START));
        assert_eq!(store.current().runs, was.runs);
        assert_eq!(open(&file).current().season, Some(25));
        // After a write that failed: what only memory has stays.
        store.state().unsaved = true;
        store.state().history = Some(Arc::new(CareerHistory {
            season: Some(26),
            ..(*was).clone()
        }));
        stopped(&store);
        assert_eq!(store.current().season, Some(26));
        store.update(|history| history.looked = Some(START));
        assert_eq!(open(&file).current().season, Some(26));
        assert!(!store.state().unsaved);
        // In memory only: nothing half changed, nothing lost.
        let memory = CareerHistoryStore::new(None);
        memory.update(|history| history.ran(run_at(0, Some(2)), START));
        let was = memory.current();
        stopped(&memory);
        assert_eq!(*memory.current(), *was);
        // Beside a newer version's file, which is never written: what was changed in memory since stays.
        let later = r#"{"v":2,"runs":[],"season":30}"#;
        put(&file, later);
        let newer = open(&file);
        newer.update(|history| history.looked = Some(START));
        stopped(&newer);
        assert_eq!(
            (newer.current().season, newer.current().looked),
            (Some(30), Some(START))
        );
        assert_eq!(on_disk(&file), later);
    }

    /// The memory this program holds, in kB, where the system tells it this way.
    fn resident() -> Option<usize> {
        let status = fs::read_to_string("/proc/self/status").ok()?;
        let line = status
            .lines()
            .find_map(|line| line.strip_prefix("VmRSS:"))?;
        line.trim().strip_suffix("kB")?.trim().parse().ok()
    }

    #[test]
    fn what_was_freed_goes_back_to_the_system() {
        // Blocks of a size the allocator keeps in its own heap, each written to; then every other one freed, so
        // none of what is free is at the heap's end, where it would go back by itself.
        const BLOCK: usize = 64 * 1024;
        let filled = |number: usize| vec![(number % 251) as u8 + 1; BLOCK];
        let mut blocks: Vec<Vec<u8>> = (0..1024).map(filled).collect();
        let mut number = 0;
        blocks.retain(|_| {
            number += 1;
            number % 2 == 0
        });
        let before = resident();
        crate::give_back();
        let after = resident();
        // Whatever the system, what is still held is as it was.
        assert_eq!(blocks.len(), 512);
        for (at, block) in blocks.iter().enumerate() {
            assert!(*block == filled(2 * at + 1), "block {at}");
        }
        // With glibc on Linux the 32 MB freed are the system's again (most of them: other tests run beside this).
        if cfg!(all(target_os = "linux", target_env = "gnu")) {
            let (before, after) = (before.expect("/proc"), after.expect("/proc"));
            assert!(
                before > after + 16 * 1024,
                "{before} kB before, {after} kB after"
            );
        }
    }
}

/// The reading `read` took the place of: the whole file as values, then the history from them. Here as it was, for
/// the tests to hold the reading by entry against.
#[cfg(test)]
mod whole {
    use super::{CareerHistory, JsonValue, Skipped};

    /// The file's history and what it had to leave out; none when it isn't one at all.
    pub fn read(data: &[u8]) -> Option<(CareerHistory, Skipped)> {
        let json = serde_json::from_slice::<JsonValue>(data).ok()?;
        let mut skipped = Skipped::default();
        let history = CareerHistory::read_counting(&json, &mut skipped)?;
        Some((history, skipped))
    }
}
