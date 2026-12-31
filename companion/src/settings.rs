//! The player's choices, kept in a file (Swift: UserDefaults keys in DiscordFeature).
//!
//! One JSON object in the config folder, under the names Recall keeps the same choices by. What this program doesn't
//! know in it (a newer one's, or the player's own notes) stays as it is and is written back.

use crate::paths;
use jiff::civil::Weekday;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The file's name in the config folder.
pub const FILE: &str = "settings.json";

/// The names in the file. The first group are Recall's own (its UserDefaults keys); the second is new here.
pub mod key {
    pub const LEVEL: &str = "discordPresenceLevel";
    pub const POWER: &str = "discordPresence";
    pub const BATTLE_TAG: &str = "battleTag";
    pub const ACCOUNT: &str = "discordAccount";
    pub const ACCOUNT_SALT: &str = "discordAccountSalt";
    pub const APPLICATION_ID: &str = "discordApplicationID";
    pub const OVERFAST_SERVER: &str = "overFastServer";
    /// The player's cards (Swift: DiscordCardShelf, as JSON in a Data; here the JSON itself).
    pub const CARDS: &str = "discordCards";
    pub const UNLOCKED: &str = "discordUnlocked";

    pub const LOG_PATH: &str = "logPath";
    pub const FIRST_WEEKDAY: &str = "firstWeekday";
}

/// How much the card shows (Swift: DiscordPresenceLevel, with its raw values).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PresenceLevel {
    /// What a PC player gets, "Playing Overwatch" and the time since the game opened.
    Normal,
    /// Adds the menus or a match, the match's timer and the group's voice, all from this computer.
    Live,
    /// Adds the career profile through OverFast: the Default card. Live until a BattleTag is entered.
    Full,
    /// The player's own card.
    Custom,
}

impl PresenceLevel {
    pub const ALL: [Self; 4] = [Self::Normal, Self::Live, Self::Full, Self::Custom];
    /// What a new install starts at.
    pub const STANDARD: Self = Self::Live;

    pub fn raw(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Live => "live",
            Self::Full => "full",
            Self::Custom => "custom",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.raw() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Normal => "Basic",
            Self::Live => "Live",
            Self::Full => "Full",
            Self::Custom => "Customize",
        }
    }

    /// The line under the choice.
    pub fn detail(self) -> &'static str {
        match self {
            // Swift: "…, and the Mac badge." The badge's own place isn't decided here; the words stay Recall's.
            Self::Normal => "Playing Overwatch, for how long, and the Mac badge.",
            Self::Live => {
                "Plus menus or match, a match timer, and how many are in your group’s voice."
            }
            Self::Full => {
                "Plus your in-game name, rank, last session, and a Career Profile button."
            }
            Self::Custom => "Pick what your card shows, part by part.",
        }
    }
}

/// Blizzard's Overwatch listing, so the card reads "Playing Overwatch" (Swift: DiscordAssets.standardID).
pub const STANDARD_APPLICATION_ID: &str = "356875221078245376";

const WEEKDAYS: [(&str, Weekday); 7] = [
    ("monday", Weekday::Monday),
    ("tuesday", Weekday::Tuesday),
    ("wednesday", Weekday::Wednesday),
    ("thursday", Weekday::Thursday),
    ("friday", Weekday::Friday),
    ("saturday", Weekday::Saturday),
    ("sunday", Weekday::Sunday),
];

/// The file as it was when read or written, to notice a change made by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    changed: Option<SystemTime>,
    length: Option<u64>,
}

impl Stamp {
    fn of(path: &Path) -> Self {
        let meta = fs::metadata(path).ok();
        Self {
            changed: meta.as_ref().and_then(|meta| meta.modified().ok()),
            length: meta.map(|meta| meta.len()),
        }
    }
}

/// Why the file's values aren't what the file holds, as the last read left it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Not settings at all: moved to settings.unreadable.json, in place of one set aside before.
    SetAside,
    /// There, but it couldn't be read, or couldn't be moved out of the way: left as it is, and nothing is written.
    Unreadable,
}

impl Trouble {
    /// In words, for whoever runs the program. Only the two files' names: a folder has the account's name in it.
    pub fn said(self) -> &'static str {
        match self {
            Trouble::SetAside => {
                "settings.json could not be read and was set aside as settings.unreadable.json"
            }
            Trouble::Unreadable => "settings.json could not be read, and is left as it is",
        }
    }
}

pub struct Settings {
    /// None: kept in memory only (the tests, a dry run).
    path: Option<PathBuf>,
    values: Map<String, Value>,
    /// Something was set since the file was read or written.
    changed: bool,
    /// The file is there but couldn't be read, or set aside: it is left as it is, and nothing is written.
    keep: bool,
    /// What went wrong at the last read, if anything did.
    trouble: Option<Trouble>,
    stamp: Option<Stamp>,
}

impl Settings {
    /// Nothing chosen yet, and no file.
    pub fn in_memory() -> Self {
        Self {
            path: None,
            values: Map::new(),
            changed: false,
            keep: false,
            trouble: None,
            stamp: None,
        }
    }

    /// Reads the file. No file is a fresh start; one that isn't settings at all is set aside as
    /// settings.unreadable.json before anything could be saved over it (Swift: CareerHistoryStore does the same).
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let mut settings = Self::in_memory();
        settings.path = Some(path.into());
        settings.read();
        settings
    }

    fn read(&mut self) {
        self.read_with(|path| fs::read(path));
    }

    /// Reads the file with `read`, which the tests give their own of. A file that can't be read, or isn't settings,
    /// leaves the values as they were (none, the first time): a slip in a file edited by hand doesn't take the
    /// level, the BattleTag and the cards from a program that is running. `trouble` says so. After one that was
    /// set aside, the values from before count as not saved yet.
    fn read_with(&mut self, read: impl FnOnce(&Path) -> io::Result<Vec<u8>>) {
        let Some(path) = self.path.as_deref() else {
            return;
        };
        // The stamp before the file: a write that lands while it is read is seen at the next look, not missed.
        self.stamp = Some(Stamp::of(path));
        let (values, trouble) = match read(path) {
            Ok(bytes) => match parse(&bytes) {
                Some(values) => (Some(values), None),
                None if set_aside(path) => {
                    // The file is gone from its place now, and what is held from before is in no file: `save`
                    // writes it again.
                    self.stamp = Some(Stamp::of(path));
                    self.changed |= !self.values.is_empty();
                    (None, Some(Trouble::SetAside))
                }
                None => (None, Some(Trouble::Unreadable)),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => (Some(Map::new()), None),
            // There but unreadable (permissions, a drive away).
            Err(_) => (None, Some(Trouble::Unreadable)),
        };
        if let Some(values) = values {
            self.values = values;
            self.changed = false;
        }
        self.keep = trouble == Some(Trouble::Unreadable);
        self.trouble = trouble;
    }

    /// What went wrong when the file was last read: its values are then the ones from before (none at the first
    /// read).
    pub fn trouble(&self) -> Option<Trouble> {
        self.trouble
    }

    /// Reads the file again if it changed since it was read or written (the player edited it): true when it did.
    /// One look at the file's date; what was set and not saved is let go, unless the file couldn't be read.
    pub fn reload_if_changed(&mut self) -> bool {
        let Some(path) = self.path.as_deref() else {
            return false;
        };
        if self.stamp == Some(Stamp::of(path)) {
            return false;
        }
        self.read();
        true
    }

    /// Writes the file if something changed: true when it was written. Whole or not at all (paths::write_atomic).
    pub fn save(&mut self) -> io::Result<bool> {
        let Some(path) = self.path.as_deref() else {
            return Ok(false);
        };
        if !self.changed || self.keep {
            return Ok(false);
        }
        // Spread out, so the file reads plainly to anyone who opens it.
        let mut text = serde_json::to_vec_pretty(&self.values)?;
        text.push(b'\n');
        paths::write_atomic(path, &text)?;
        self.changed = false;
        self.stamp = Some(Stamp::of(path));
        Ok(true)
    }

    /// Whether something was set that `save` hasn't written yet.
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// Any value by its name: what other parts keep here (the cards, the profile's records).
    pub fn value(&self, key: &str) -> Option<&Value> {
        self.values.get(key)
    }

    /// Sets or (with None) removes a value. Setting what is already there changes nothing.
    pub fn set_value(&mut self, key: &str, value: Option<Value>) {
        match value {
            Some(value) => {
                if self.values.get(key) != Some(&value) {
                    self.values.insert(key.to_string(), value);
                    self.changed = true;
                }
            }
            None => {
                if self.values.remove(key).is_some() {
                    self.changed = true;
                }
            }
        }
    }

    /// Swift: UserDefaults also hands a number back as its text. In a JSON file a number where words belong is a
    /// slip, and reads as not there (but for the application's id, which is all digits: `application_id`).
    fn text(&self, key: &str) -> Option<&str> {
        self.values.get(key)?.as_str()
    }

    fn set_text(&mut self, key: &str, text: Option<&str>) {
        self.set_value(key, text.map(Value::from));
    }

    /// A new install starts at Live. A level this program doesn't know (a newer one's) shows least.
    /// Swift: Recall writes the level down the first time it is asked, to tell an update from a new install; here
    /// there is no earlier version to update from, so nothing is written until the player chooses.
    pub fn level(&self) -> PresenceLevel {
        match self.values.get(key::LEVEL) {
            Some(Value::String(kept)) => {
                PresenceLevel::from_raw(kept).unwrap_or(PresenceLevel::Normal)
            }
            // Swift: UserDefaults reads a number, or a yes or no, as its text, which is no level.
            Some(Value::Number(_) | Value::Bool(_)) => PresenceLevel::Normal,
            _ => PresenceLevel::STANDARD,
        }
    }

    pub fn set_level(&mut self, level: PresenceLevel) {
        self.set_text(key::LEVEL, Some(level.raw()));
    }

    /// The power button: off, nothing runs. On unless the file says false.
    pub fn power(&self) -> bool {
        match self.values.get(key::POWER) {
            Some(Value::Bool(on)) => *on,
            // Swift: `as? Bool` takes a 0 or a 1 too, and nothing else.
            Some(Value::Number(number)) => number.as_f64() != Some(0.0),
            _ => true,
        }
    }

    pub fn set_power(&mut self, on: bool) {
        self.set_value(key::POWER, Some(Value::Bool(on)));
    }

    /// "Name#1234", typed once; empty when none. Only OverFast gets it.
    pub fn battle_tag(&self) -> &str {
        self.text(key::BATTLE_TAG).unwrap_or("")
    }

    pub fn set_battle_tag(&mut self, tag: &str) {
        self.set_text(key::BATTLE_TAG, Some(tag));
    }

    /// The Discord account the profile belongs to, scrambled; none until one signs in with a BattleTag set.
    pub fn discord_account(&self) -> Option<&str> {
        self.text(key::ACCOUNT)
    }

    pub fn set_discord_account(&mut self, account: Option<&str>) {
        self.set_text(key::ACCOUNT, account);
    }

    /// What the account's id is scrambled with, made the first time it is asked for and kept: it tells two accounts
    /// apart on this computer and nothing more (Swift: DiscordIPC.scrambled).
    pub fn account_salt(&mut self) -> String {
        if let Some(kept) = self.text(key::ACCOUNT_SALT) {
            return kept.to_string();
        }
        let made = crate::random_id().to_uppercase();
        self.set_text(key::ACCOUNT_SALT, Some(&made));
        made
    }

    /// The Discord application the card runs under: Blizzard's listing, unless the file names another (17 to 20
    /// digits, in quotes or as a bare number; anything else is ignored).
    pub fn application_id(&self) -> Cow<'_, str> {
        let named = match self.values.get(key::APPLICATION_ID) {
            Some(Value::String(id)) => Some(Cow::Borrowed(id.as_str())),
            Some(Value::Number(id)) => id.as_u64().map(|id| Cow::Owned(id.to_string())),
            _ => None,
        };
        named
            .filter(|id| (17..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()))
            .unwrap_or(Cow::Borrowed(STANDARD_APPLICATION_ID))
    }

    /// Another OverFast server, as written in the file; none for the public one. Whether it is a server at all is
    /// OverFast's to say (Swift: OverFast.server): one that isn't means no lookups, never the public one.
    pub fn over_fast_server(&self) -> Option<&str> {
        // Swift: trimmingCharacters(in:.whitespaces), which is spaces and tabs, not line ends.
        let blank = |c: char| {
            c == '\t'
                || (c.is_whitespace() && !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}'))
        };
        self.text(key::OVERFAST_SERVER)
            .filter(|text| !text.trim_matches(blank).is_empty())
    }

    /// Overwatch.log's own path, when the player names it instead of having it looked for.
    pub fn log_path(&self) -> Option<PathBuf> {
        self.text(key::LOG_PATH)
            .filter(|path| !path.trim().is_empty())
            .map(PathBuf::from)
    }

    pub fn set_log_path(&mut self, path: Option<&Path>) {
        // A path that isn't text can't go in a JSON file as it is: it is not kept.
        let text = path.map(|path| path.to_str());
        match text {
            Some(Some(text)) => self.set_text(key::LOG_PATH, Some(text)),
            Some(None) => {}
            None => self.set_text(key::LOG_PATH, None),
        }
    }

    /// The day the player's week starts on, when the file names one ("sunday"); none when it names none, or no day.
    pub fn named_first_weekday(&self) -> Option<Weekday> {
        let kept = self.text(key::FIRST_WEEKDAY)?.trim();
        WEEKDAYS
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(kept))
            .map(|(_, day)| *day)
    }

    /// The same, with Monday when the file names none. Whoever shows a week asks the system first
    /// (app::first_weekday).
    pub fn first_weekday(&self) -> Weekday {
        self.named_first_weekday().unwrap_or(Weekday::Monday)
    }

    pub fn set_first_weekday(&mut self, day: Weekday) {
        let name = WEEKDAYS.iter().find(|(_, known)| *known == day);
        self.set_text(key::FIRST_WEEKDAY, name.map(|(name, _)| *name));
    }

    /// The player's cards, as they are in the file: whoever knows cards reads them.
    pub fn cards(&self) -> Option<&Value> {
        self.value(key::CARDS)
    }

    pub fn set_cards(&mut self, cards: Option<Value>) {
        self.set_value(key::CARDS, cards);
    }

    /// The card parts the player has unlocked, as they are in the file.
    pub fn unlocked(&self) -> Option<&Value> {
        self.value(key::UNLOCKED)
    }

    pub fn set_unlocked(&mut self, unlocked: Option<Value>) {
        self.set_value(key::UNLOCKED, unlocked);
    }
}

/// The file's object. An empty file is an empty one (nothing to lose); anything else that isn't an object is none.
fn parse(bytes: &[u8]) -> Option<Map<String, Value>> {
    // Notepad's mark at the start of a file it saved.
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Some(Map::new());
    }
    match serde_json::from_slice(bytes) {
        Ok(Value::Object(values)) => Some(values),
        _ => None,
    }
}

/// settings.json becomes settings.unreadable.json, in place of an earlier one. False when it couldn't be moved.
fn set_aside(path: &Path) -> bool {
    fs::rename(path, path.with_extension("unreadable.json")).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::TempFolder;
    use serde_json::json;

    fn file(folder: &TempFolder) -> PathBuf {
        folder.path("config/settings.json")
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn kept(path: &Path) -> Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    /// Swift: DiscordPresenceLevel's raw values, titles and standard.
    #[test]
    fn the_four_levels() {
        let raws: Vec<_> = PresenceLevel::ALL.iter().map(|level| level.raw()).collect();
        assert_eq!(raws, ["normal", "live", "full", "custom"]);
        let titles: Vec<_> = PresenceLevel::ALL
            .iter()
            .map(|level| level.title())
            .collect();
        assert_eq!(titles, ["Basic", "Live", "Full", "Customize"]);
        assert_eq!(PresenceLevel::STANDARD, PresenceLevel::Live);
        for level in PresenceLevel::ALL {
            assert_eq!(PresenceLevel::from_raw(level.raw()), Some(level));
            assert_eq!(serde_json::to_value(level).unwrap(), json!(level.raw()));
            assert_eq!(
                serde_json::from_value::<PresenceLevel>(json!(level.raw())).ok(),
                Some(level)
            );
            assert!(!level.detail().is_empty());
        }
        assert_eq!(PresenceLevel::from_raw("gone"), None);
        assert_eq!(PresenceLevel::from_raw("Live"), None);
        assert_eq!(PresenceLevel::from_raw(""), None);
        assert!(PresenceLevel::Live.detail().contains("group’s voice"));
    }

    #[test]
    fn a_new_install() {
        let folder = TempFolder::new("settings-new");
        let path = file(&folder);
        let mut settings = Settings::load(&path);
        assert_eq!(settings.level(), PresenceLevel::Live);
        assert!(settings.power());
        assert_eq!(settings.battle_tag(), "");
        assert_eq!(settings.discord_account(), None);
        assert_eq!(settings.application_id(), "356875221078245376");
        assert_eq!(settings.over_fast_server(), None);
        assert_eq!(settings.log_path(), None);
        assert_eq!(settings.first_weekday(), Weekday::Monday);
        assert_eq!((settings.cards(), settings.unlocked()), (None, None));
        // Nothing chosen, nothing written: not even the folder.
        assert!(!settings.changed());
        assert!(!settings.save().unwrap());
        assert!(!path.parent().unwrap().exists());
    }

    #[test]
    fn choices_are_kept_under_recalls_names() {
        let folder = TempFolder::new("settings-kept");
        let path = file(&folder);
        let mut settings = Settings::load(&path);
        settings.set_level(PresenceLevel::Custom);
        settings.set_power(false);
        settings.set_battle_tag("Name#1234");
        settings.set_discord_account(Some("0a1b2c3d4e5f6a7b8c9d0e1f"));
        settings.set_log_path(Some(Path::new("/games/Overwatch.log")));
        settings.set_first_weekday(Weekday::Sunday);
        settings.set_cards(Some(json!({"chosen": "default", "mine": [], "hidden": []})));
        settings.set_unlocked(Some(json!(["rank", "voice"])));
        settings.set_value("careerProfile", Some(json!({"player": "Name-1234"})));
        assert!(settings.changed());
        assert!(settings.save().unwrap());
        assert_eq!(
            kept(&path),
            json!({
                "discordPresenceLevel": "custom",
                "discordPresence": false,
                "battleTag": "Name#1234",
                "discordAccount": "0a1b2c3d4e5f6a7b8c9d0e1f",
                "logPath": "/games/Overwatch.log",
                "firstWeekday": "sunday",
                "discordCards": {"chosen": "default", "mine": [], "hidden": []},
                "discordUnlocked": ["rank", "voice"],
                "careerProfile": {"player": "Name-1234"},
            })
        );
        let again = Settings::load(&path);
        assert_eq!(again.level(), PresenceLevel::Custom);
        assert!(!again.power());
        assert_eq!(again.battle_tag(), "Name#1234");
        assert_eq!(again.discord_account(), Some("0a1b2c3d4e5f6a7b8c9d0e1f"));
        assert_eq!(
            again.log_path(),
            Some(PathBuf::from("/games/Overwatch.log"))
        );
        assert_eq!(again.first_weekday(), Weekday::Sunday);
        assert_eq!(again.unlocked(), Some(&json!(["rank", "voice"])));
        assert_eq!(
            again.value("careerProfile"),
            Some(&json!({"player": "Name-1234"}))
        );
    }

    #[test]
    fn written_only_when_something_changed() {
        let folder = TempFolder::new("settings-quiet");
        let path = file(&folder);
        let mut settings = Settings::load(&path);
        settings.set_level(PresenceLevel::Full);
        assert!(settings.save().unwrap());
        assert!(!settings.save().unwrap(), "nothing new");
        // The same choice again is no change; the file isn't touched.
        let before = fs::metadata(&path).unwrap().modified().unwrap();
        settings.set_level(PresenceLevel::Full);
        settings.set_discord_account(None);
        settings.set_unlocked(None);
        assert!(!settings.changed());
        assert!(!settings.save().unwrap());
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);
        // Taking a choice back is one.
        settings.set_discord_account(Some("abc"));
        settings.set_discord_account(None);
        settings.set_level(PresenceLevel::Normal);
        assert!(settings.save().unwrap());
        assert_eq!(kept(&path), json!({"discordPresenceLevel": "normal"}));
        // The file ends with a line end, and no copy is left beside it.
        assert!(fs::read(&path).unwrap().ends_with(b"}\n"));
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn reads_what_it_can() {
        let folder = TempFolder::new("settings-lenient");
        let path = file(&folder);
        let load = |text: &str| {
            write(&path, text);
            Settings::load(&path)
        };
        // Swift: a level this Recall doesn't know shows least; none kept is a new install.
        assert_eq!(
            load(r#"{"discordPresenceLevel":"ultra"}"#).level(),
            PresenceLevel::Normal
        );
        assert_eq!(
            load(r#"{"discordPresenceLevel":"LIVE"}"#).level(),
            PresenceLevel::Normal
        );
        assert_eq!(
            load(r#"{"discordPresenceLevel":3}"#).level(),
            PresenceLevel::Normal
        );
        assert_eq!(
            load(r#"{"discordPresenceLevel":true}"#).level(),
            PresenceLevel::Normal
        );
        assert_eq!(
            load(r#"{"discordPresenceLevel":null}"#).level(),
            PresenceLevel::Live
        );
        assert_eq!(
            load(r#"{"discordPresenceLevel":["full"]}"#).level(),
            PresenceLevel::Live
        );
        assert_eq!(
            load(r#"{"discordPresenceLevel":"full"}"#).level(),
            PresenceLevel::Full
        );
        // Swift: `object(forKey:) as? Bool ?? true`.
        assert!(!load(r#"{"discordPresence":false}"#).power());
        assert!(!load(r#"{"discordPresence":0}"#).power());
        assert!(load(r#"{"discordPresence":1}"#).power());
        assert!(load(r#"{"discordPresence":"false"}"#).power());
        assert!(load(r#"{"discordPresence":null}"#).power());
        // Swift: DiscordAssets.override, 17 to 20 digits.
        let id = |text: &str| {
            load(&json!({"discordApplicationID": text}).to_string())
                .application_id()
                .to_string()
        };
        assert_eq!(id("12345678901234567"), "12345678901234567");
        assert_eq!(id("12345678901234567890"), "12345678901234567890");
        for ignored in [
            "1234567890123456",
            "123456789012345678901",
            "1234567890123456x",
            "１２３４５６７８９０１２３４５６７",
            " 12345678901234567",
            "",
        ] {
            assert_eq!(id(ignored), STANDARD_APPLICATION_ID, "{ignored:?}");
        }
        // Written as a number, as ids often are; one too large to be a whole number is none.
        let number = |text: &str| {
            load(&format!("{{\"discordApplicationID\":{text}}}"))
                .application_id()
                .into_owned()
        };
        assert_eq!(number("12345678901234567"), "12345678901234567");
        assert_eq!(number("1234567890123456"), STANDARD_APPLICATION_ID);
        assert_eq!(number("99999999999999999999"), STANDARD_APPLICATION_ID);
        assert_eq!(number("-12345678901234567"), STANDARD_APPLICATION_ID);
        assert_eq!(number("1.2345678901234567e17"), STANDARD_APPLICATION_ID);
        assert_eq!(number("true"), STANDARD_APPLICATION_ID);
        // A server only when one is written.
        let server = |text: &str| {
            load(&json!({"overFastServer": text}).to_string())
                .over_fast_server()
                .map(str::to_string)
        };
        assert_eq!(server(""), None);
        assert_eq!(server(" \t "), None);
        assert_eq!(
            server(" https://my.server "),
            Some(" https://my.server ".into())
        );
        assert_eq!(server("not a server"), Some("not a server".into()));
        // The week's first day, in any case; anything else is Monday.
        let day = |text: &str| load(&json!({"firstWeekday": text}).to_string()).first_weekday();
        assert_eq!(day("sunday"), Weekday::Sunday);
        assert_eq!(day(" Saturday "), Weekday::Saturday);
        assert_eq!(day("someday"), Weekday::Monday);
        assert_eq!(
            load(r#"{"firstWeekday":7}"#).first_weekday(),
            Weekday::Monday
        );
        // Named or not: only a day that is named stands in the way of the system's own.
        let named =
            |text: &str| load(&json!({"firstWeekday": text}).to_string()).named_first_weekday();
        assert_eq!(named("Sunday"), Some(Weekday::Sunday));
        assert_eq!(named("monday"), Some(Weekday::Monday));
        assert_eq!(named("someday"), None);
        assert_eq!(load(r#"{"firstWeekday":7}"#).named_first_weekday(), None);
        assert_eq!(load("{}").named_first_weekday(), None);
        assert_eq!(load(r#"{"logPath":"  "}"#).log_path(), None);
        assert_eq!(load(r#"{"battleTag":12}"#).battle_tag(), "");
        // An empty file, and one Notepad saved.
        assert_eq!(load("").level(), PresenceLevel::Live);
        assert_eq!(load(" \n").level(), PresenceLevel::Live);
        assert_eq!(
            load("\u{FEFF}{\"discordPresenceLevel\":\"full\"}").level(),
            PresenceLevel::Full
        );
        assert!(!folder.path("config/settings.unreadable.json").exists());
    }

    #[test]
    fn what_it_doesnt_know_is_written_back() {
        let folder = TempFolder::new("settings-unknown");
        let path = file(&folder);
        write(
            &path,
            r#"{"discordPresenceLevel":"ultra","fromTheFuture":{"a":[1,2.5,null]},"note":"mine","discordCards":{"chosen":"x","new":true}}"#,
        );
        let mut settings = Settings::load(&path);
        assert!(!settings.save().unwrap(), "reading changes nothing");
        settings.set_battle_tag("Name#1234");
        assert!(settings.save().unwrap());
        assert_eq!(
            kept(&path),
            json!({
                // The level it couldn't read stays until the player picks one.
                "discordPresenceLevel": "ultra",
                "fromTheFuture": {"a": [1, 2.5, null]},
                "note": "mine",
                "discordCards": {"chosen": "x", "new": true},
                "battleTag": "Name#1234",
            })
        );
        settings.set_level(PresenceLevel::Live);
        settings.save().unwrap();
        assert_eq!(kept(&path)["discordPresenceLevel"], "live");
        assert_eq!(kept(&path)["note"], "mine");
    }

    #[test]
    fn a_file_that_isnt_settings_is_set_aside() {
        let folder = TempFolder::new("settings-aside");
        let path = file(&folder);
        let aside = folder.path("config/settings.unreadable.json");
        for (broken, level) in [
            ("{\"discordPresenceLevel\": \"full\"", PresenceLevel::Full),
            ("[1, 2]", PresenceLevel::Custom),
            ("\"text\"", PresenceLevel::Normal),
            ("\u{0}\u{1}not json", PresenceLevel::Full),
        ] {
            write(&path, broken);
            let mut settings = Settings::load(&path);
            assert_eq!(settings.level(), PresenceLevel::Live, "{broken:?}");
            assert!(!path.exists());
            // As it was, in place of the one set aside before.
            assert_eq!(fs::read_to_string(&aside).unwrap(), broken);
            // And the player goes on from a fresh start.
            settings.set_level(level);
            assert!(settings.save().unwrap());
            assert_eq!(Settings::load(&path).level(), level);
            assert_eq!(fs::read_to_string(&aside).unwrap(), broken);
        }
    }

    /// The file can't be read, or can't be moved out of the way: it is never written over.
    #[test]
    fn a_file_in_the_way_is_left_alone() {
        let folder = TempFolder::new("settings-way");
        // A folder where the file should be: reading fails, and it isn't "no file".
        let path = file(&folder);
        fs::create_dir_all(path.join("inside")).unwrap();
        let mut settings = Settings::load(&path);
        assert_eq!(settings.level(), PresenceLevel::Live);
        settings.set_level(PresenceLevel::Full);
        assert!(!settings.save().unwrap());
        assert!(path.join("inside").is_dir());
        // Not settings, and a folder with something in it where it would be set aside: it can't be moved.
        let other = folder.path("other/settings.json");
        write(&other, "not json");
        fs::create_dir_all(folder.path("other/settings.unreadable.json/inside")).unwrap();
        let mut settings = Settings::load(&other);
        settings.set_level(PresenceLevel::Full);
        assert!(!settings.save().unwrap());
        assert_eq!(fs::read_to_string(&other).unwrap(), "not json");
    }

    /// While the program runs: a file that stops being settings, or can't be read, doesn't take away what was read
    /// before, and what happened is there to be told.
    #[test]
    fn a_file_that_cant_be_read_later_keeps_what_was_read() {
        let folder = TempFolder::new("settings-later");
        let path = file(&folder);
        let aside = folder.path("config/settings.unreadable.json");
        let good = r#"{"discordPresenceLevel":"full","battleTag":"Name#1234"}"#;
        write(&path, good);
        let mut settings = Settings::load(&path);
        assert_eq!(settings.trouble(), None);
        // A slip of the hand: a comma too many.
        let broken = r#"{"discordPresenceLevel":"custom","battleTag":"Name#1234",}"#;
        write(&path, broken);
        assert!(settings.reload_if_changed());
        assert_eq!(settings.trouble(), Some(Trouble::SetAside));
        assert_eq!(
            (settings.level(), settings.battle_tag()),
            (PresenceLevel::Full, "Name#1234")
        );
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(&aside).unwrap(), broken);
        assert!(!settings.reload_if_changed(), "told once");
        // What was kept is in no file now: it is written again, with the next choice or without one.
        assert!(settings.changed());
        settings.set_power(false);
        assert!(settings.save().unwrap());
        assert_eq!(
            kept(&path),
            json!({"discordPresenceLevel": "full", "battleTag": "Name#1234", "discordPresence": false})
        );
        // Mended by hand: read as any change.
        write(&path, good);
        assert!(settings.reload_if_changed());
        assert_eq!(settings.trouble(), None);
        assert!(settings.power());
        // There, but not to be read (a folder in its place): the values stay, and nothing is written.
        fs::remove_file(&path).unwrap();
        fs::create_dir_all(path.join("inside")).unwrap();
        assert!(settings.reload_if_changed());
        assert_eq!(settings.trouble(), Some(Trouble::Unreadable));
        assert_eq!(settings.level(), PresenceLevel::Full);
        settings.set_level(PresenceLevel::Live);
        assert!(!settings.save().unwrap());
        assert!(!settings.reload_if_changed());
        // Gone is no trouble: a fresh start.
        fs::remove_dir_all(&path).unwrap();
        assert!(settings.reload_if_changed());
        assert_eq!(settings.trouble(), None);
        assert_eq!(settings.battle_tag(), "");
        // Read for the first time (a command), there is nothing from before.
        write(&path, broken);
        let mut first = Settings::load(&path);
        assert_eq!(first.trouble(), Some(Trouble::SetAside));
        assert_eq!(first.level(), PresenceLevel::Live);
        assert!(!first.changed() && !first.save().unwrap() && !path.exists());
        // Neither line names a folder.
        for trouble in [Trouble::SetAside, Trouble::Unreadable] {
            let said = trouble.said();
            assert!(said.contains("settings.json") && !said.contains(['/', '\\']));
        }
    }

    /// A write that lands just after the file was read is seen at the next look: the file's stamp is taken first.
    #[test]
    fn a_write_while_reading_is_not_missed() {
        let folder = TempFolder::new("settings-race");
        let path = file(&folder);
        write(&path, r#"{"discordPresenceLevel":"full"}"#);
        let mut settings = Settings::in_memory();
        settings.path = Some(path.clone());
        settings.read_with(|path| {
            let bytes = fs::read(path);
            // Another length, so the change shows whatever the clock's grain.
            write(path, r#"{"discordPresenceLevel":"normal"}"#);
            bytes
        });
        assert_eq!(settings.level(), PresenceLevel::Full);
        assert!(settings.reload_if_changed());
        assert_eq!(settings.level(), PresenceLevel::Normal);
        assert!(!settings.reload_if_changed());
    }

    #[test]
    fn follows_a_change_made_by_hand() {
        let folder = TempFolder::new("settings-hand");
        let path = file(&folder);
        let mut settings = Settings::load(&path);
        assert!(!settings.reload_if_changed());
        // The file appears.
        write(&path, r#"{"discordPresence":false}"#);
        assert!(settings.reload_if_changed());
        assert!(!settings.power());
        assert!(!settings.reload_if_changed());
        // Its own writing is no change.
        settings.set_power(true);
        settings.save().unwrap();
        assert!(!settings.reload_if_changed());
        // Edited: another length, whatever the clock's grain.
        write(
            &path,
            r#"{"discordPresence":false,"battleTag":"Name#1234"}"#,
        );
        assert!(settings.reload_if_changed());
        assert_eq!(
            (settings.power(), settings.battle_tag()),
            (false, "Name#1234")
        );
        // Gone: a fresh start.
        fs::remove_file(&path).unwrap();
        assert!(settings.reload_if_changed());
        assert!(settings.power());
        assert!(!Settings::in_memory().reload_if_changed());
    }

    #[test]
    fn the_salt_is_made_once() {
        let folder = TempFolder::new("settings-salt");
        let path = file(&folder);
        let mut settings = Settings::load(&path);
        let salt = settings.account_salt();
        assert_eq!(salt.len(), 36);
        assert_eq!(settings.account_salt(), salt);
        assert!(settings.save().unwrap());
        assert_eq!(Settings::load(&path).account_salt(), salt);
        assert_ne!(Settings::in_memory().account_salt(), salt);
    }

    #[test]
    fn in_memory_keeps_nothing_on_disk() {
        let mut settings = Settings::in_memory();
        settings.set_level(PresenceLevel::Normal);
        settings.set_log_path(Some(Path::new("/a/Overwatch.log")));
        assert_eq!(settings.level(), PresenceLevel::Normal);
        assert_eq!(settings.log_path(), Some(PathBuf::from("/a/Overwatch.log")));
        settings.set_log_path(None);
        assert_eq!(settings.log_path(), None);
        assert!(!settings.save().unwrap());
    }
}
