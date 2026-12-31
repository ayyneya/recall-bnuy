//! Where Overwatch.log is (Swift: OverwatchLogTail.logURL and InstallLocation), outside Recall too.
//!
//! The game writes Documents/Overwatch/Logs/Overwatch.log for its Windows user. The search goes in order: a path the
//! player gave, the Wine prefix the running game is in (process.rs reads it), then the known places of the system.
//! Nothing is ever written: folders are listed, a few small files of other programs are read (Recall's and
//! CrossOver's preferences, Steam's list of libraries), and the log's date is asked.
//!
//! Verified with the real game: Recall on a Mac, in its default data folder. Everything else is best effort, from
//! where each launcher keeps its prefixes by default, and not yet tried with a game: a moved Recall folder, CrossOver,
//! Whisky and plain Wine on a Mac; Steam (Proton), Lutris, Bottles, Heroic and plain Wine on Linux; Documents on
//! Windows. A game the known places miss is still found through its own prefix while it runs, or by the path the
//! player gives.

use crate::paths::{self, Env, Os};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

/// The log, below the Windows user's Documents.
const IN_DOCUMENTS: &str = "Overwatch/Logs/Overwatch.log";
/// Recall's data folder, in ~/Library/Application Support unless the player chose another place.
const RECALL_FOLDER: &str = "Overwatch2Mac";
/// The file Recall puts in a data folder it made (Swift: InstallLocation.root(forChosen:)).
const RECALL_MARKER: &str = ".overwatch-2-mac-owner";
/// Where Recall keeps the data folder's path when it isn't the default one (Swift: InstallLocation.savedKey).
const RECALL_SAVED: &str = "installLocation";
/// Recall's preferences, and those of the Bunni fork, which keeps its own.
const RECALL_PREFERENCES: [&str; 2] = [
    "org.overwatch2mac.launcher",
    "org.overwatch2mac.launcher.bunni",
];
/// Overwatch on Steam: its Proton prefix is named by this number.
const STEAM_APP: &str = "2357570";
/// Whisky's own folder in ~/Library/Containers.
const WHISKY: &str = "com.isaacmarovitz.Whisky";
/// The most of another program's file that is read: theirs are a few thousand bytes.
const SMALL_FILE: u64 = 4 << 20;

/// How the game is played, as far as the folder its log is in tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A log the player named.
    Chosen,
    Recall,
    CrossOver,
    Whisky,
    Steam,
    Lutris,
    Bottles,
    Heroic,
    /// A Wine prefix of no launcher known here.
    Wine,
    /// Windows itself.
    Windows,
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Kind::Chosen => "Chosen log",
            Kind::Recall => "Recall",
            Kind::CrossOver => "CrossOver",
            Kind::Whisky => "Whisky",
            Kind::Steam => "Steam",
            Kind::Lutris => "Lutris",
            Kind::Bottles => "Bottles",
            Kind::Heroic => "Heroic",
            Kind::Wine => "Wine",
            Kind::Windows => "Windows",
        }
    }
}

/// A place the log can be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub kind: Kind,
    /// Which of several: the bottle, the game's folder, the prefix.
    pub name: Option<String>,
    /// The log's own path, there or not yet.
    pub log: PathBuf,
}

impl Candidate {
    /// For a window to say where the player plays: "Recall", "CrossOver (Overwatch)".
    pub fn label(&self) -> String {
        match &self.name {
            Some(name) => format!("{} ({name})", self.kind.title()),
            None => self.kind.title().to_string(),
        }
    }
}

/// What the search starts from on this computer. The tests give a folder of their own.
pub struct Roots<'a> {
    pub os: Os,
    pub home: Option<PathBuf>,
    pub env: Env<'a>,
    /// Windows: the player's Documents as the system names it, which follows OneDrive and a moved folder.
    pub documents: Option<PathBuf>,
}

impl Roots<'static> {
    pub fn system() -> Self {
        let os = Os::current();
        Self {
            os,
            home: paths::home(os, &paths::system_env),
            env: &paths::system_env,
            documents: documents_folder(),
        }
    }
}

/// What is known beyond the usual places.
#[derive(Clone, Debug, Default)]
pub struct Hints {
    /// The log itself (`--log`, or the settings' logPath): taken as it is, there or not.
    pub log: Option<PathBuf>,
    /// Recall's data folder, or the folder it was put in (`--recall-root`): nowhere else is looked in then.
    pub recall_root: Option<PathBuf>,
    /// The Wine prefix the running game is in (process::Scanner::prefix).
    pub game_prefix: Option<PathBuf>,
}

/// The log to follow: its own path, or where it will be when only its folders are there yet. None when no place it
/// could be in exists. A later step is only looked into when the one before has nothing.
pub fn find(roots: &Roots, hints: &Hints) -> Option<Candidate> {
    if let Some(log) = &hints.log {
        return Some(chosen(log));
    }
    if let Some(root) = &hints.recall_root {
        return newest(in_recall(root));
    }
    hints
        .game_prefix
        .as_deref()
        .and_then(|prefix| newest(in_game_prefix(roots, prefix)))
        .or_else(|| newest(known_places(roots)))
}

/// Every place `find` would consider, in its order: for a window, or a report, to list.
pub fn candidates(roots: &Roots, hints: &Hints) -> Vec<Candidate> {
    if let Some(log) = &hints.log {
        return vec![chosen(log)];
    }
    if let Some(root) = &hints.recall_root {
        return in_recall(root);
    }
    let mut all = hints
        .game_prefix
        .as_deref()
        .map_or_else(Vec::new, |prefix| in_game_prefix(roots, prefix));
    for known in known_places(roots) {
        if !all.iter().any(|candidate| candidate.log == known.log) {
            all.push(known);
        }
    }
    all
}

fn chosen(log: &Path) -> Candidate {
    Candidate {
        kind: Kind::Chosen,
        name: None,
        log: log.to_path_buf(),
    }
}

/// What the game is played with, for the card's words: the place's own kind, and for a log the player named, the
/// kind of the prefix it lies in when it is where the game writes it in one. Naming Recall's own log by hand
/// doesn't make the card another's. The candidate itself stays "Chosen log" for whoever says where the log is.
// Swift: Recall knows its own folder and always names itself.
pub fn played_kind(roots: &Roots, found: &Candidate) -> Kind {
    if found.kind != Kind::Chosen {
        return found.kind;
    }
    // `--log` may name it from the folder the program was started in.
    let log = std::path::absolute(&found.log).unwrap_or_else(|_| found.log.clone());
    // <prefix>/drive_c/users/<user>/Documents/Overwatch/Logs/Overwatch.log
    let mut above = log.ancestors().skip(6);
    match (above.next(), above.next()) {
        (Some(drive), Some(prefix)) if drive.file_name().is_some_and(|name| name == "drive_c") => {
            kind_of(roots, prefix).0
        }
        _ => Kind::Chosen,
    }
}

/// `--recall-root` may name the data folder itself or the folder it was put in.
fn in_recall(root: &Path) -> Vec<Candidate> {
    let inside = root.join(RECALL_FOLDER);
    let root = if !root.join("environment").is_dir() && inside.is_dir() {
        inside
    } else {
        root.to_path_buf()
    };
    in_prefix(Kind::Recall, None, &root.join("environment"))
}

/// The prefix the running game is in, named by what its path looks like.
fn in_game_prefix(roots: &Roots, prefix: &Path) -> Vec<Candidate> {
    let (kind, name) = kind_of(roots, prefix);
    in_prefix(kind, name.as_deref(), prefix)
}

/// Which launcher a prefix is of, by its path: only for the label, never for finding anything.
fn kind_of(roots: &Roots, prefix: &Path) -> (Kind, Option<String>) {
    let parts: Vec<_> = prefix
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy()),
            _ => None,
        })
        .collect();
    // The part after two that follow each other: the bottle in ".../CrossOver/Bottles/<bottle>".
    let after = |first: &str, second: &str| {
        let at = parts
            .windows(2)
            .position(|pair| pair[0] == first && pair[1] == second)?;
        parts.get(at + 2).map(|name| name.to_string())
    };
    let last = parts.last().map(|name| name.to_string());
    let parent = prefix.parent();
    let recalls = parent.is_some_and(|root| {
        root.file_name().is_some_and(|name| name == RECALL_FOLDER)
            || root.join(RECALL_MARKER).exists()
    });
    if last.as_deref() == Some("environment") && recalls {
        (Kind::Recall, None)
    } else if let Some(bottle) = after("CrossOver", "Bottles") {
        (Kind::CrossOver, Some(bottle))
    } else if parts.iter().any(|part| part == WHISKY) {
        (Kind::Whisky, None)
    } else if after("steamapps", "compatdata").is_some() {
        (Kind::Steam, None)
    } else if let Some(bottle) = after("bottles", "bottles") {
        (Kind::Bottles, Some(bottle))
    } else if after("Heroic", "Prefixes").is_some() {
        (Kind::Heroic, last)
    } else if parent.is_some()
        && parent == roots.home.as_deref().map(|h| h.join("Games")).as_deref()
    {
        (Kind::Lutris, last)
    } else {
        (Kind::Wine, last)
    }
}

/// The usual places of the system, every one that is there. Several can hold a log: `newest` picks.
fn known_places(roots: &Roots) -> Vec<Candidate> {
    let mut places = Places::default();
    match (roots.os, roots.home.as_deref()) {
        (Os::Windows, _) => return windows_places(roots),
        (Os::Mac, Some(home)) => mac_places(roots, home, &mut places),
        (Os::Linux, Some(home)) => linux_places(roots, home, &mut places),
        (_, None) => {}
    }
    places.found
}

/// Wine prefixes gathered so far, each counted once however it was reached.
#[derive(Default)]
struct Places {
    found: Vec<Candidate>,
    seen: Vec<PathBuf>,
}

impl Places {
    fn prefix(&mut self, kind: Kind, name: Option<&str>, prefix: &Path) {
        // By its real path: ~/.steam/steam is a link to ~/.local/share/Steam. One that isn't there holds no one.
        let Ok(real) = fs::canonicalize(down(prefix, "drive_c/users")) else {
            return;
        };
        if !self.seen.contains(&real) {
            self.seen.push(real);
            self.found.extend(in_prefix(kind, name, prefix));
        }
    }

    /// Each folder in `folder` as a prefix of its own (a launcher's bottles).
    fn each(&mut self, kind: Kind, folder: &Path, named: bool) {
        for name in names(folder) {
            self.prefix(kind, named.then_some(name.as_str()), &folder.join(&name));
        }
    }

    /// Plain Wine: the prefix this program's own environment names, and the default one.
    fn wine(&mut self, roots: &Roots, home: &Path) {
        let own = paths::folder(roots.env, "WINEPREFIX");
        for prefix in own.into_iter().chain([home.join(".wine")]) {
            let name = prefix.file_name().map(|name| name.to_string_lossy());
            self.prefix(Kind::Wine, name.as_deref(), &prefix);
        }
    }
}

/// Recall's data folder (verified in its default place; a moved one is read from Recall's preferences the way Recall
/// reads it, best effort), CrossOver's and Whisky's bottles and plain Wine (best effort).
fn mac_places(roots: &Roots, home: &Path, places: &mut Places) {
    let library = home.join("Library");
    let support = library.join("Application Support");
    let preferences = library.join("Preferences");
    let saved = |program: &str, key: &str| {
        let file = preferences.join(format!("{program}.plist"));
        let folder = PathBuf::from(plist::text(&read_small(&file)?, key)?);
        folder.is_absolute().then_some(folder)
    };
    // The folder in use first, then the default one, should a moved installation have left its folder behind.
    let moved = RECALL_PREFERENCES
        .iter()
        .filter_map(|program| saved(program, RECALL_SAVED));
    for root in moved.chain([support.join(RECALL_FOLDER)]) {
        places.prefix(Kind::Recall, None, &root.join("environment"));
    }
    let bottles = saved("com.codeweavers.CrossOver", "BottleDir");
    for folder in bottles
        .into_iter()
        .chain([support.join("CrossOver/Bottles")])
    {
        places.each(Kind::CrossOver, &folder, true);
    }
    // Whisky names its bottles' folders by number, which says nothing to a player.
    let whisky = library.join("Containers").join(WHISKY).join("Bottles");
    places.each(Kind::Whisky, &whisky, false);
    places.wine(roots, home);
}

/// All best effort: Steam's Proton prefix for Overwatch in every library (Flatpak and Snap Steam too), Lutris's
/// ~/Games/<game>, Bottles' and Heroic's prefixes, and plain Wine. Battle.net added to Steam by hand gets a number
/// of its own there, which only the running game tells.
fn linux_places(roots: &Roots, home: &Path, places: &mut Places) {
    // Where programs keep their data: the folder this program's environment names, and the usual one.
    let usual = home.join(".local/share");
    let data = paths::folder(roots.env, "XDG_DATA_HOME").unwrap_or(usual.clone());
    let flatpak = home.join(".var/app");
    let steams = [
        data.join("Steam"),
        usual.join("Steam"),
        home.join(".steam/steam"),
        home.join(".steam/root"),
        home.join(".steam/debian-installation"),
        flatpak.join("com.valvesoftware.Steam/.local/share/Steam"),
        flatpak.join("com.valvesoftware.Steam/data/Steam"),
        home.join("snap/steam/common/.local/share/Steam"),
    ];
    for steam in &steams {
        let listed = ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"]
            .iter()
            .filter_map(|list| read_small(&steam.join(list)))
            .flat_map(|list| steam_libraries(&String::from_utf8_lossy(&list)));
        for library in [steam.clone()].into_iter().chain(listed) {
            let prefix = library.join("steamapps/compatdata").join(STEAM_APP);
            places.prefix(Kind::Steam, None, &prefix.join("pfx"));
        }
    }
    places.each(Kind::Lutris, &home.join("Games"), true);
    let bottles = flatpak.join("com.usebottles.bottles/data/bottles");
    for bottles in [data.join("bottles"), usual.join("bottles"), bottles] {
        places.each(Kind::Bottles, &bottles.join("bottles"), true);
    }
    // Heroic's prefixes, and the one prefix for everything its older versions made.
    let heroic = home.join("Games/Heroic/Prefixes");
    places.prefix(Kind::Heroic, Some("default"), &heroic.join("default"));
    places.each(Kind::Heroic, &heroic.join("default"), true);
    places.each(Kind::Heroic, &heroic, true);
    places.wine(roots, home);
}

/// Best effort: Documents as the system names it, then the guesses from the environment, should the system not say.
/// These are told whether there or not: the first is where the game will make its folders.
fn windows_places(roots: &Roots) -> Vec<Candidate> {
    let home = roots.home.as_deref();
    let cloud = |name: &str| paths::folder(roots.env, name).map(|drive| drive.join("Documents"));
    let guesses = [
        roots.documents.clone(),
        home.map(|home| home.join("Documents")),
        home.map(|home| home.join("OneDrive").join("Documents")),
        cloud("OneDrive"),
        cloud("OneDriveConsumer"),
        cloud("OneDriveCommercial"),
    ];
    let mut found: Vec<Candidate> = Vec::new();
    for documents in guesses.into_iter().flatten() {
        let log = down(&documents, IN_DOCUMENTS);
        if !found.iter().any(|candidate| candidate.log == log) {
            found.push(Candidate {
                kind: Kind::Windows,
                name: None,
                log,
            });
        }
    }
    found
}

/// The Documents folder, asked of Windows once (it doesn't move while the program runs).
#[cfg(windows)]
fn documents_folder() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_Documents, SHGetKnownFolderPath, KF_FLAG_DONT_VERIFY,
    };
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            let mut text: *mut u16 = std::ptr::null_mut();
            // SAFETY: the call fills `text` with a string it allocated, ended by a zero, or leaves it null; it is
            // read up to that zero and freed with the function the documentation names, whether the call worked
            // or not.
            unsafe {
                let result = SHGetKnownFolderPath(
                    &FOLDERID_Documents,
                    KF_FLAG_DONT_VERIFY as u32,
                    std::ptr::null_mut(),
                    &mut text,
                );
                let folder = (result >= 0 && !text.is_null()).then(|| {
                    let length = (0..).take_while(|at| *text.add(*at) != 0).count();
                    PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(
                        text, length,
                    )))
                });
                CoTaskMemFree(text.cast());
                folder.filter(|folder| folder.is_absolute())
            }
        })
        .clone()
}

#[cfg(not(windows))]
fn documents_folder() -> Option<PathBuf> {
    None
}

/// Each Windows user's log in a Wine prefix.
fn in_prefix(kind: Kind, name: Option<&str>, prefix: &Path) -> Vec<Candidate> {
    let users = down(prefix, "drive_c/users");
    // Public and dot-names are no one's. Documents may be a link to the player's real one (plain Wine makes it so):
    // nothing here asks about the link itself, so the log is found through it.
    names(&users)
        .filter(|user| user != "Public")
        .map(|user| Candidate {
            kind,
            name: name.map(str::to_string),
            log: down(&users.join(user).join("Documents"), IN_DOCUMENTS),
        })
        .collect()
}

/// `below`, written with slashes, under `base` in the system's own way of writing paths.
fn down(base: &Path, below: &str) -> PathBuf {
    below
        .split('/')
        .fold(base.to_path_buf(), |path, part| path.join(part))
}

/// What a folder holds, sorted, without dot-names; nothing when it can't be read.
fn names(folder: &Path) -> impl Iterator<Item = String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.starts_with('.'))
        .collect();
    names.sort();
    names.into_iter()
}

/// Several users or prefixes with a log (an old prefix's left behind): the one written last. With none, the first
/// whose Logs folder is there, or the first of all.
fn newest(found: Vec<Candidate>) -> Option<Candidate> {
    let mut best: Option<(SystemTime, usize)> = None;
    for (at, candidate) in found.iter().enumerate() {
        if let Ok(written) = fs::metadata(&candidate.log).and_then(|meta| meta.modified()) {
            if best.is_none_or(|(time, _)| written > time) {
                best = Some((written, at));
            }
        }
    }
    let has_folder = |candidate: &Candidate| candidate.log.parent().is_some_and(Path::is_dir);
    let at = best
        .map(|(_, at)| at)
        .or_else(|| found.iter().position(has_folder))
        .unwrap_or(0);
    found.into_iter().nth(at)
}

/// A file of another program, whole, unless it is far larger than theirs ever are.
fn read_small(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = fs::File::open(path).ok()?;
    file.take(SMALL_FILE + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= SMALL_FILE).then_some(bytes)
}

/// Each library's folder in Steam's libraryfolders.vdf: `"path" "/mnt/games/SteamLibrary"`, or in older files
/// `"1" "/mnt/games/SteamLibrary"`.
fn steam_libraries(list: &str) -> Vec<PathBuf> {
    list.lines()
        .filter_map(|line| {
            let mut quoted = Vec::new();
            let mut rest = line;
            while let Some((text, after)) = vdf_text(rest) {
                quoted.push(text);
                rest = after;
            }
            let [key, value] = quoted.as_slice() else {
                return None;
            };
            let numbered = !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit());
            let folder = Path::new(value);
            ((key.eq_ignore_ascii_case("path") || numbered) && folder.is_absolute())
                .then(|| folder.to_path_buf())
        })
        .collect()
}

/// The next text in quotes on a line, with what follows it; `\\` and `\"` inside stand for the one character.
fn vdf_text(line: &str) -> Option<(String, &str)> {
    let start = line.find('"')? + 1;
    let mut text = String::new();
    let mut letters = line[start..].char_indices();
    while let Some((at, letter)) = letters.next() {
        match letter {
            '"' => return Some((text, &line[start + at + 1..])),
            '\\' => text.push(letters.next()?.1),
            _ => text.push(letter),
        }
    }
    None
}

/// One text value from the top of a macOS preferences file, without the system's help (so it is the same code on
/// every system, and the tests run anywhere). Read-only, and nothing but text is understood.
mod plist {
    /// The value under `key`, when it is text. Preferences are kept in the binary form; the XML form is read too,
    /// should someone have converted the file.
    pub fn text(file: &[u8], key: &str) -> Option<String> {
        if file.starts_with(b"bplist0") {
            Binary::open(file)?.text_under(key)
        } else {
            xml(std::str::from_utf8(file).ok()?, key)
        }
    }

    /// The binary form: objects anywhere in the file, a table of where each starts, and at the very end how wide
    /// the table's numbers are and which object is the top one.
    struct Binary<'a> {
        file: &'a [u8],
        offset_width: usize,
        ref_width: usize,
        count: usize,
        top: usize,
        table: usize,
    }

    impl<'a> Binary<'a> {
        fn open(file: &'a [u8]) -> Option<Self> {
            let trailer = file.get(file.len().checked_sub(32)?..)?;
            let number = |at: usize| {
                Some(u64::from_be_bytes(
                    trailer.get(at..at + 8)?.try_into().ok()?,
                ))
            };
            let binary = Self {
                file,
                offset_width: trailer[6] as usize,
                ref_width: trailer[7] as usize,
                count: usize::try_from(number(8)?).ok()?,
                top: usize::try_from(number(16)?).ok()?,
                table: usize::try_from(number(24)?).ok()?,
            };
            let widths_fit =
                (1..=8).contains(&binary.offset_width) && (1..=8).contains(&binary.ref_width);
            widths_fit.then_some(binary)
        }

        /// A number of `width` bytes (eight at most) at `at`, most significant first.
        fn number(&self, at: usize, width: usize) -> Option<usize> {
            let bytes = self.file.get(at..at.checked_add(width)?)?;
            let value = bytes
                .iter()
                .fold(0u64, |value, byte| value << 8 | u64::from(*byte));
            usize::try_from(value).ok()
        }

        /// Where an object starts, with its first byte's two halves: what it is, and how long (or 15: told next).
        fn object(&self, index: usize) -> Option<(usize, u8, u8)> {
            if index >= self.count {
                return None;
            }
            let entry = self
                .table
                .checked_add(index.checked_mul(self.offset_width)?)?;
            let at = self.number(entry, self.offset_width)?;
            let marker = *self.file.get(at)?;
            Some((at, marker >> 4, marker & 0x0F))
        }

        /// How many items an object has and where they start: in the first byte, or in a whole number after it.
        fn length(&self, at: usize, short: u8) -> Option<(usize, usize)> {
            if short != 0x0F {
                return Some((short as usize, at + 1));
            }
            let marker = *self.file.get(at + 1)?;
            let width = 1usize.checked_shl(u32::from(marker & 0x0F))?;
            if marker >> 4 != 0x1 || width > 8 {
                return None;
            }
            Some((self.number(at + 2, width)?, at + 2 + width))
        }

        /// The bytes of a text object: `kind` 5 is ASCII, 6 is UTF-16 with two bytes a unit.
        fn text_bytes(&self, index: usize) -> Option<(u8, &'a [u8])> {
            let (at, kind, short) = self.object(index)?;
            let unit = match kind {
                0x5 => 1,
                0x6 => 2,
                _ => return None,
            };
            let (length, start) = self.length(at, short)?;
            let end = start.checked_add(length.checked_mul(unit)?)?;
            Some((kind, self.file.get(start..end)?))
        }

        fn text_under(&self, key: &str) -> Option<String> {
            let (at, kind, short) = self.object(self.top)?;
            if kind != 0xD {
                return None;
            }
            // A dictionary: the names' object numbers, then the values' in the same order.
            let (length, start) = self.length(at, short)?;
            let reference = |position: usize| {
                let at = start.checked_add(position.checked_mul(self.ref_width)?)?;
                self.number(at, self.ref_width)
            };
            // Both lists are inside the file: a count that lies stops here, not after a long walk.
            self.file.get(
                start..start.checked_add(length.checked_mul(2)?.checked_mul(self.ref_width)?)?,
            )?;
            let named = |position: &usize| {
                reference(*position)
                    .and_then(|name| self.text_bytes(name))
                    .is_some_and(|(kind, name)| kind == 0x5 && name == key.as_bytes())
            };
            let position = (0..length).find(named)?;
            let (kind, bytes) = self.text_bytes(reference(length.checked_add(position)?)?)?;
            if kind == 0x5 {
                return bytes
                    .is_ascii()
                    .then(|| String::from_utf8_lossy(bytes).into_owned());
            }
            let pairs = bytes.as_chunks::<2>().0;
            let units: Vec<u16> = pairs.iter().map(|pair| u16::from_be_bytes(*pair)).collect();
            String::from_utf16(&units).ok()
        }
    }

    /// The XML form: `<key>name</key>` and, right after it, `<string>value</string>`.
    fn xml(file: &str, key: &str) -> Option<String> {
        let after = file.split_once(&format!("<key>{}</key>", escaped(key)))?.1;
        let value = after.trim_start().strip_prefix("<string>")?;
        let value = value.split_once("</string>")?.0;
        let mut text = String::with_capacity(value.len());
        let mut rest = value;
        while let Some((before, entity)) = rest.split_once('&') {
            let (name, after) = entity.split_once(';')?;
            text.push_str(before);
            text.push(match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                _ => return None,
            });
            rest = after;
        }
        Some(text + rest)
    }

    pub(super) fn escaped(text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::TempFolder;
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::time::Duration;

    const USER_LOG: &str = "Documents/Overwatch/Logs/Overwatch.log";

    /// A fake computer: a home folder in the system's temporary place, and an environment of its own.
    struct Computer {
        folder: TempFolder,
        os: Os,
        env: HashMap<&'static str, OsString>,
        documents: Option<PathBuf>,
    }

    impl Computer {
        fn new(os: Os) -> Self {
            Self {
                folder: TempFolder::new("locate"),
                os,
                env: HashMap::new(),
                documents: None,
            }
        }

        fn home(&self) -> PathBuf {
            self.folder.path("home")
        }

        fn at(&self, below: &str) -> PathBuf {
            self.folder.path(&format!("home/{below}"))
        }

        fn folder(&self, below: &str) -> PathBuf {
            let folder = self.at(below);
            fs::create_dir_all(&folder).unwrap();
            folder
        }

        fn file(&self, below: &str, content: impl AsRef<[u8]>) -> PathBuf {
            let file = self.at(below);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, content).unwrap();
            file
        }

        /// A log written so many days ago.
        fn log(&self, below: &str, days_ago: u64) -> PathBuf {
            let log = self.file(below, "");
            written(&log, days_ago);
            log
        }

        fn search<T>(&self, hints: &Hints, search: impl Fn(&Roots, &Hints) -> T) -> T {
            let env = |name: &str| self.env.get(name).cloned();
            let roots = Roots {
                os: self.os,
                home: Some(self.home()),
                env: &env,
                documents: self.documents.clone(),
            };
            search(&roots, hints)
        }

        fn find(&self, hints: &Hints) -> Option<Candidate> {
            self.search(hints, find)
        }

        /// What is found with nothing known, as (label, log).
        fn found(&self) -> Option<(String, PathBuf)> {
            self.find(&Hints::default())
                .map(|found| (found.label(), found.log))
        }

        fn labels(&self, hints: &Hints) -> Vec<String> {
            let all = self.search(hints, candidates);
            all.iter().map(Candidate::label).collect()
        }
    }

    fn written(log: &Path, days_ago: u64) {
        let file = fs::File::options().write(true).open(log).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(days_ago * 86_400))
            .unwrap();
    }

    fn is(label: &str, log: PathBuf) -> Option<(String, PathBuf)> {
        Some((label.to_string(), log))
    }

    fn recall_hint(root: &Path) -> Hints {
        Hints {
            recall_root: Some(root.to_path_buf()),
            ..Hints::default()
        }
    }

    /// A log named by the player is still the launcher's whose prefix it lies in, for the card's words; its label
    /// stays the player's choice.
    #[test]
    fn a_named_log_in_a_known_prefix_is_that_launchers() {
        let computer = Computer::new(Os::Mac);
        let named = |log: PathBuf| {
            let hints = Hints {
                log: Some(log),
                ..Hints::default()
            };
            let found = computer.find(&hints).unwrap();
            assert_eq!(found.label(), "Chosen log");
            computer.search(&hints, |roots, _| played_kind(roots, &found))
        };
        let support = "Library/Application Support";
        let in_prefix = format!("drive_c/users/crossover/{USER_LOG}");
        let recall = computer.at(&format!("{support}/Overwatch2Mac/environment/{in_prefix}"));
        assert_eq!(named(recall.clone()), Kind::Recall);
        let bottle = format!("{support}/CrossOver/Bottles/Games/{in_prefix}");
        assert_eq!(named(computer.at(&bottle)), Kind::CrossOver);
        // A moved Recall folder is known by the file Recall leaves in it.
        computer.file("drive/Games/.overwatch-2-mac-owner", "");
        let moved = computer.at(&format!("drive/Games/environment/{in_prefix}"));
        assert_eq!(named(moved), Kind::Recall);
        // Anywhere else, or not where the game writes it in a prefix: the player's own, and no launcher's.
        assert_eq!(named(computer.at("Overwatch.log")), Kind::Chosen);
        assert_eq!(named(PathBuf::from("Overwatch.log")), Kind::Chosen);
        let copy = format!("{support}/Overwatch2Mac/environment/drive_c/Overwatch.log");
        assert_eq!(named(computer.at(&copy)), Kind::Chosen);
        let other = computer.at(&format!("Games/other/{in_prefix}"));
        assert_ne!(named(other), Kind::Recall);
        // A place found by itself keeps its own kind.
        fs::create_dir_all(recall.parent().unwrap()).unwrap();
        let found = computer.find(&Hints::default()).unwrap();
        assert_eq!(found.kind, Kind::Recall);
        assert_eq!(
            computer.search(&Hints::default(), |roots, _| played_kind(roots, &found)),
            Kind::Recall
        );
    }

    /// Swift: DiscordPresenceTests.location, with the folder Recall's was put in besides.
    #[test]
    fn the_newest_users_log_wins() {
        let computer = Computer::new(Os::Mac);
        let parent = computer.at("drive");
        let root = parent.join(RECALL_FOLDER);
        let users = root.join("environment/drive_c/users");
        let found = || computer.find(&recall_hint(&root)).map(|found| found.log);
        let is = |name: &str| found() == Some(users.join(name).join(USER_LOG));
        assert_eq!(found(), None);
        for nobody in ["Public", ".hidden"] {
            fs::create_dir_all(users.join(nobody)).unwrap();
        }
        assert_eq!(found(), None);
        fs::create_dir_all(users.join("crossover")).unwrap();
        assert!(is("crossover"));
        fs::create_dir_all(users.join("zed/Documents/Overwatch/Logs")).unwrap();
        assert!(is("zed"));
        // Two users with a log: the one written last, whatever the names' order.
        fs::create_dir_all(users.join("anna/Documents/Overwatch/Logs")).unwrap();
        for name in ["zed", "anna"] {
            fs::write(users.join(name).join(USER_LOG), "").unwrap();
        }
        written(&users.join("anna").join(USER_LOG), 1);
        assert!(is("zed"));
        written(&users.join("zed").join(USER_LOG), 2);
        assert!(is("anna"));
        // The folder the data folder was put in does too.
        let through_parent = computer.find(&recall_hint(&parent));
        assert_eq!(
            through_parent.as_ref().map(|found| &found.log),
            found().as_ref()
        );
        assert_eq!(
            through_parent.map(|found| found.label()),
            Some("Recall".into())
        );
        // Named by the player, nowhere else is looked in: not the default folder, not the running game's.
        computer.log("Library/Application Support/Overwatch2Mac/environment/drive_c/users/crossover/Documents/Overwatch/Logs/Overwatch.log", 0);
        let elsewhere = Hints {
            recall_root: Some(computer.folder("empty")),
            game_prefix: Some(computer.at("Library/Application Support/Overwatch2Mac/environment")),
            ..Hints::default()
        };
        assert_eq!(computer.find(&elsewhere), None);
        assert!(computer.labels(&elsewhere).is_empty());
    }

    /// The one place tried with the real game: Recall's default data folder on a Mac.
    #[test]
    fn recall_in_its_default_place() {
        let computer = Computer::new(Os::Mac);
        assert_eq!(computer.found(), None);
        let users = "Library/Application Support/Overwatch2Mac/environment/drive_c/users";
        computer.folder(&format!("{users}/Public"));
        assert_eq!(computer.found(), None);
        // Before the game's first run only the user's folder is there: the log's place is told all the same.
        computer.folder(&format!("{users}/crossover"));
        let log = computer.at(&format!("{users}/crossover/{USER_LOG}"));
        assert_eq!(computer.found(), is("Recall", log.clone()));
        computer.log(&format!("{users}/crossover/{USER_LOG}"), 0);
        assert_eq!(computer.found(), is("Recall", log));
        // On another system the same folders mean nothing.
        let mut elsewhere = computer;
        elsewhere.os = Os::Linux;
        assert_eq!(elsewhere.found(), None);
    }

    /// Recall keeps a moved data folder's path in its preferences (Swift: InstallLocation.savedKey, AppModel.init).
    #[test]
    fn recall_moved_to_another_drive() {
        let computer = Computer::new(Os::Mac);
        let users = "environment/drive_c/users/crossover";
        let preferences = |program: &str, root: &Path| {
            let text = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n\t<key>discordPresence</key>\n\t<true/>\n\t<key>installLocation</key>\n\t<string>{}</string>\n</dict>\n</plist>\n",
                plist::escaped(root.to_str().unwrap())
            );
            computer.file(&format!("Library/Preferences/{program}.plist"), text);
        };
        // A drive with & in its name, as XML writes it.
        let moved = computer.folder("Volumes/T7 & more/Overwatch2Mac");
        computer.log(
            &format!("Volumes/T7 & more/Overwatch2Mac/{users}/{USER_LOG}"),
            3,
        );
        assert_eq!(computer.found(), None, "nothing says where it is yet");
        preferences("org.overwatch2mac.launcher", &moved);
        let log = moved.join(users).join(USER_LOG);
        assert_eq!(computer.found(), is("Recall", log.clone()));
        // What the default folder still holds from before the move is older.
        let standard = "Library/Application Support/Overwatch2Mac";
        computer.log(&format!("{standard}/{users}/{USER_LOG}"), 30);
        assert_eq!(computer.found(), is("Recall", log.clone()));
        assert_eq!(computer.labels(&Hints::default()), ["Recall", "Recall"]);
        // The fork's own preferences count as well, and the same folder named twice is one place.
        preferences("org.overwatch2mac.launcher.bunni", &moved);
        assert_eq!(computer.labels(&Hints::default()), ["Recall", "Recall"]);
        let other = computer.folder("Volumes/Other/Overwatch2Mac");
        computer.log(
            &format!("Volumes/Other/Overwatch2Mac/{users}/{USER_LOG}"),
            1,
        );
        preferences("org.overwatch2mac.launcher.bunni", &other);
        assert_eq!(
            computer.found(),
            is("Recall", other.join(users).join(USER_LOG))
        );
        // Preferences that say nothing readable change nothing.
        computer.file(
            "Library/Preferences/org.overwatch2mac.launcher.bunni.plist",
            [0xFFu8; 64],
        );
        assert_eq!(computer.found(), is("Recall", log));
    }

    #[test]
    fn a_mac_without_recall() {
        let computer = Computer::new(Os::Mac);
        let bottle =
            "Library/Application Support/CrossOver/Bottles/Battle Net/drive_c/users/crossover";
        let whisky = "Library/Containers/com.isaacmarovitz.Whisky/Bottles/5F2B0C6E-1111-2222-3333-444455556666/drive_c/users/crossover";
        let wine = ".wine/drive_c/users/ana";
        let cross = computer.log(&format!("{bottle}/{USER_LOG}"), 5);
        assert_eq!(computer.found(), is("CrossOver (Battle Net)", cross));
        let other = computer.log(&format!("{whisky}/{USER_LOG}"), 2);
        assert_eq!(computer.found(), is("Whisky", other));
        let plain = computer.log(&format!("{wine}/{USER_LOG}"), 1);
        assert_eq!(computer.found(), is("Wine (.wine)", plain));
        // A bottle with no game in it is listed and never wins over a log.
        computer
            .folder("Library/Application Support/CrossOver/Bottles/Office/drive_c/users/crossover");
        assert_eq!(
            computer.labels(&Hints::default()),
            [
                "CrossOver (Battle Net)",
                "CrossOver (Office)",
                "Whisky",
                "Wine (.wine)"
            ]
        );
        // CrossOver's bottles moved, as its own preferences say (the binary form, as macOS keeps them).
        let moved = computer.folder("Volumes/Games/Bottles");
        let newest = computer.log(
            &format!("Volumes/Games/Bottles/Overwatch/drive_c/users/crossover/{USER_LOG}"),
            0,
        );
        computer.file(
            "Library/Preferences/com.codeweavers.CrossOver.plist",
            binary_plist(&[("Other", "x"), ("BottleDir", moved.to_str().unwrap())]),
        );
        assert_eq!(computer.found(), is("CrossOver (Overwatch)", newest));
    }

    #[test]
    fn linux_steam_in_every_library() {
        let computer = Computer::new(Os::Linux);
        let pfx = format!("steamapps/compatdata/2357570/pfx/drive_c/users/steamuser/{USER_LOG}");
        assert_eq!(computer.found(), None);
        // Steam's own library.
        let own = computer.log(&format!(".local/share/Steam/{pfx}"), 9);
        assert_eq!(computer.found(), is("Steam", own.clone()));
        // The same library through Steam's links is one place.
        #[cfg(unix)]
        {
            computer.folder(".steam");
            for link in ["steam", "root"] {
                std::os::unix::fs::symlink(
                    computer.at(".local/share/Steam"),
                    computer.at(&format!(".steam/{link}")),
                )
                .unwrap();
            }
            assert_eq!(computer.labels(&Hints::default()), ["Steam"]);
        }
        // A library on another drive, as libraryfolders.vdf lists it, with the game played there since. Steam writes
        // a backslash doubled (the tests' folders have them on Windows).
        let written = |path: &Path| path.display().to_string().replace('\\', "\\\\");
        let drive = computer.folder("mnt/games/SteamLibrary");
        let list = format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t\t\"label\"\t\t\"\"\n\t\t\"apps\"\n\t\t{{\n\t\t\t\"228980\"\t\t\"390123\"\n\t\t}}\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"2\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
            written(&computer.at(".local/share/Steam")),
            written(&drive),
            written(&computer.at("mnt/unplugged")),
        );
        computer.file(".local/share/Steam/steamapps/libraryfolders.vdf", &list);
        assert_eq!(computer.found(), is("Steam", own), "no prefix there yet");
        let far = computer.log(&format!("mnt/games/SteamLibrary/{pfx}"), 1);
        assert_eq!(computer.found(), is("Steam", far.clone()));
        // Steam from Flatpak has its own folder; another game's prefix is not Overwatch's.
        computer.log(&format!(".local/share/Steam/steamapps/compatdata/1234/pfx/drive_c/users/steamuser/{USER_LOG}"), 0);
        assert_eq!(computer.found(), is("Steam", far));
        let flatpak = computer.log(
            &format!(".var/app/com.valvesoftware.Steam/.local/share/Steam/{pfx}"),
            0,
        );
        assert_eq!(computer.found(), is("Steam", flatpak));
    }

    #[test]
    fn linux_other_launchers() {
        let mut computer = Computer::new(Os::Linux);
        let user = format!("drive_c/users/ana/{USER_LOG}");
        let lutris = computer.log(&format!("Games/battlenet/{user}"), 6);
        assert_eq!(computer.found(), is("Lutris (battlenet)", lutris));
        let bottles = computer.log(&format!(".local/share/bottles/bottles/Gaming/{user}"), 5);
        assert_eq!(computer.found(), is("Bottles (Gaming)", bottles));
        let flatpak = computer.log(
            &format!(".var/app/com.usebottles.bottles/data/bottles/bottles/Battle/{user}"),
            4,
        );
        assert_eq!(computer.found(), is("Bottles (Battle)", flatpak));
        let heroic = computer.log(
            &format!("Games/Heroic/Prefixes/default/Battle.net/{user}"),
            3,
        );
        assert_eq!(computer.found(), is("Heroic (Battle.net)", heroic));
        let plain = computer.log(&format!(".wine/{user}"), 2);
        assert_eq!(computer.found(), is("Wine (.wine)", plain));
        // The prefix this program's own environment names, and a data folder that isn't the default one.
        let own = computer.log(&format!("prefixes/ow/{user}"), 1);
        computer
            .env
            .insert("WINEPREFIX", computer.at("prefixes/ow").into());
        assert_eq!(computer.found(), is("Wine (ow)", own));
        let data = computer.log(&format!("data/bottles/bottles/Moved/{user}"), 0);
        computer
            .env
            .insert("XDG_DATA_HOME", computer.at("data").into());
        assert_eq!(computer.found(), is("Bottles (Moved)", data));
        assert_eq!(
            computer.labels(&Hints::default()),
            [
                "Lutris (battlenet)",
                "Bottles (Moved)",
                "Bottles (Gaming)",
                "Bottles (Battle)",
                "Heroic (Battle.net)",
                "Wine (ow)",
                "Wine (.wine)"
            ]
        );
    }

    /// Plain Wine makes the Windows user's Documents a link to the player's own.
    #[cfg(unix)]
    #[test]
    fn documents_that_is_a_link() {
        let computer = Computer::new(Os::Linux);
        let real = computer.folder("Documents");
        computer.folder(".wine/drive_c/users/ana");
        std::os::unix::fs::symlink(&real, computer.at(".wine/drive_c/users/ana/Documents"))
            .unwrap();
        let through = computer.at(&format!(".wine/drive_c/users/ana/{USER_LOG}"));
        assert_eq!(computer.found(), is("Wine (.wine)", through.clone()));
        // An older log in a prefix with a folder of its own.
        computer.log(&format!("Games/old/drive_c/users/ana/{USER_LOG}"), 3);
        assert_eq!(computer.found().unwrap().0, "Lutris (old)");
        // The game writes in the real Documents: found through the link, and newer.
        computer.log("Documents/Overwatch/Logs/Overwatch.log", 0);
        assert_eq!(computer.found(), is("Wine (.wine)", through.clone()));
        assert!(through.is_file());
        // A link that leads nowhere holds no log, and stops nothing.
        fs::remove_dir_all(&real).unwrap();
        assert_eq!(computer.found().unwrap().0, "Lutris (old)");
    }

    #[test]
    fn windows_documents() {
        let mut computer = Computer::new(Os::Windows);
        let home = computer.home();
        let log = |below: &str| down(&down(&home, below), IN_DOCUMENTS);
        // Nothing made yet: where the game will write, by the home folder alone.
        assert_eq!(computer.found(), is("Windows", log("Documents")));
        // Documents kept in OneDrive, known only by a guess.
        computer.folder("OneDrive/Documents/Overwatch/Logs");
        assert_eq!(computer.found(), is("Windows", log("OneDrive/Documents")));
        // Windows says where Documents really is (moved to another drive): that comes first.
        computer.documents = Some(computer.folder("D/Docs"));
        assert_eq!(
            computer.found(),
            is("Windows", log("OneDrive/Documents")),
            "its Logs folder is there"
        );
        fs::remove_dir_all(computer.at("OneDrive")).unwrap();
        assert_eq!(computer.found(), is("Windows", log("D/Docs")));
        // With logs in several, the newest.
        let old = computer.log("Documents/Overwatch/Logs/Overwatch.log", 4);
        assert_eq!(computer.found(), is("Windows", old));
        let new = computer.log("D/Docs/Overwatch/Logs/Overwatch.log", 0);
        assert_eq!(computer.found(), is("Windows", new));
        // OneDrive as the environment names it; the same folder named twice is one place.
        computer
            .env
            .insert("OneDrive", computer.at("OneDrive").into());
        computer
            .env
            .insert("OneDriveConsumer", computer.at("OneDrive").into());
        computer
            .env
            .insert("OneDriveCommercial", computer.at("Work Drive").into());
        assert_eq!(computer.search(&Hints::default(), candidates).len(), 4);
        // A Wine prefix means nothing here.
        computer.log(&format!(".wine/drive_c/users/ana/{USER_LOG}"), 0);
        assert_eq!(computer.search(&Hints::default(), candidates).len(), 4);
    }

    #[test]
    fn what_the_player_or_the_game_says_comes_first() {
        let computer = Computer::new(Os::Linux);
        let user = format!("drive_c/users/ana/{USER_LOG}");
        let known = computer.log(&format!(".wine/{user}"), 0);
        // A prefix of the game's own, somewhere no list has, with an older log or none yet: it is the game's.
        let prefix = computer.folder("somewhere/odd prefix");
        let game = Hints {
            game_prefix: Some(prefix.clone()),
            ..Hints::default()
        };
        assert_eq!(
            computer.find(&game).map(|found| found.log),
            Some(known.clone()),
            "no users in it yet"
        );
        computer.folder("somewhere/odd prefix/drive_c/users/steamuser");
        let own = prefix.join("drive_c/users/steamuser").join(USER_LOG);
        let found = computer.find(&game).unwrap();
        assert_eq!(
            (found.label().as_str(), &found.log),
            ("Wine (odd prefix)", &own)
        );
        computer.log(
            &format!("somewhere/odd prefix/drive_c/users/steamuser/{USER_LOG}"),
            7,
        );
        assert_eq!(computer.find(&game).map(|found| found.log), Some(own));
        assert_eq!(
            computer.labels(&game),
            ["Wine (odd prefix)", "Wine (.wine)"]
        );
        // The game in a place the list has too: told once.
        let same = Hints {
            game_prefix: Some(computer.at(".wine")),
            ..Hints::default()
        };
        assert_eq!(computer.labels(&same), ["Wine (.wine)"]);
        // The player's own path beats both, there or not.
        let chosen = Hints {
            log: Some(PathBuf::from("/nowhere/Overwatch.log")),
            recall_root: Some(computer.at("somewhere")),
            ..game
        };
        let found = computer.find(&chosen).unwrap();
        assert_eq!(
            (found.label().as_str(), found.log.to_str()),
            ("Chosen log", Some("/nowhere/Overwatch.log"))
        );
        assert_eq!(computer.labels(&chosen), ["Chosen log"]);
        assert_eq!(known, computer.found().unwrap().1);
    }

    #[test]
    fn a_prefix_is_named_by_its_path() {
        let computer = Computer::new(Os::Mac);
        let kind = |prefix: &Path| {
            let hints = Hints {
                game_prefix: Some(prefix.to_path_buf()),
                ..Hints::default()
            };
            fs::create_dir_all(prefix.join("drive_c/users/someone")).unwrap();
            computer.find(&hints).map(|found| found.label())
        };
        let named = |label: &str| Some(label.to_string());
        let home = computer.home();
        assert_eq!(
            kind(&home.join("Library/Application Support/Overwatch2Mac/environment")),
            named("Recall")
        );
        // A data folder Recall made under another name has Recall's marker.
        let renamed = computer.folder("Volumes/T7/Games");
        assert_eq!(
            kind(&renamed.join("environment")),
            named("Wine (environment)")
        );
        computer.file("Volumes/T7/Games/.overwatch-2-mac-owner", "");
        assert_eq!(kind(&renamed.join("environment")), named("Recall"));
        for (prefix, label) in [
            (
                "Library/Application Support/CrossOver/Bottles/Battle Net",
                "CrossOver (Battle Net)",
            ),
            (
                "Library/Containers/com.isaacmarovitz.Whisky/Bottles/5F2B",
                "Whisky",
            ),
            ("mnt/SteamLibrary/steamapps/compatdata/2357570/pfx", "Steam"),
            (
                "mnt/SteamLibrary/steamapps/compatdata/3999999999/pfx",
                "Steam",
            ),
            (
                ".var/app/com.usebottles.bottles/data/bottles/bottles/Gaming",
                "Bottles (Gaming)",
            ),
            (
                "Games/Heroic/Prefixes/default/Battle.net",
                "Heroic (Battle.net)",
            ),
            ("Games/battlenet", "Lutris (battlenet)"),
            ("Games/deeper/battlenet", "Wine (battlenet)"),
            (".wine", "Wine (.wine)"),
        ] {
            assert_eq!(kind(&home.join(prefix)), named(label), "{prefix}");
        }
    }

    #[test]
    fn steams_list_of_libraries() {
        let paths = |list: &str| -> Vec<String> {
            steam_libraries(list)
                .iter()
                .map(|path| path.to_str().unwrap().to_string())
                .collect()
        };
        let whole = |path: &str| {
            if cfg!(windows) {
                format!("C:{path}")
            } else {
                path.to_string()
            }
        };
        let (first, second) = (
            whole("/home/ana/.local/share/Steam"),
            whole("/mnt/My \"Games\"/Steam\\Library"),
        );
        let new = format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{first}\"\n\t\t\"label\"\t\t\"\"\n\t\t\"contentid\"\t\t\"1234\"\n\t\t\"apps\"\n\t\t{{\n\t\t\t\"228980\"\t\t\"390123\"\n\t\t}}\n\t}}\n\t\"1\"\n\t{{\n\t\t\"PATH\"\t\t\"{}\"\n\t}}\n}}\n",
            second.replace('\\', "\\\\").replace('"', "\\\"")
        );
        assert_eq!(paths(&new), [first.clone(), second]);
        // The older form: the folders by number, among other things.
        let old = format!("\"LibraryFolders\"\n{{\n\t\"TimeNextStatsReport\"\t\t\"1600000000\"\n\t\"ContentStatsID\"\t\t\"-1\"\n\t\"1\"\t\t\"{first}\"\n}}\n");
        assert_eq!(paths(&old), [first]);
        for nothing in [
            "",
            "\"path\"",
            "\"path\" \"relative/folder\"",
            "\"path\" \"/unfinished",
            "path /a/b",
            "\"path\" \"/a\" \"/b\"",
            "\"a\\",
        ] {
            assert!(paths(nothing).is_empty(), "{nothing:?}");
        }
    }

    /// As Python's plistlib writes a dictionary like Recall's preferences: eighteen entries of every kind, so the
    /// count is written the long way, with the moved folder's path and others that look like it.
    const MANY: &str = "\
        62706c6973743030df10120102030405060708090a0b0c0d0e0f101112131415161718191a1d1e20212223242526275f\
        10136c6173744c61756e6368656456657273696f6e5f100f646973636f726450726573656e63655867616d654d6f6465\
        5b6c61756e6368436f756e7456766f6c756d655b6c617374436865636b656454626c6f625f100f646973636f7264556e\
        6c6f636b65645f10134e5357696e646f77204672616d65206d61696e566e6573746564536269675f1014646973636f72\
        6450726573656e63654c6576656c59626174746c65546167536b3134536b3135536b31365f100f696e7374616c6c4c6f\
        636174696f6e5f10146f74686572496e7374616c6c4c6f636174696f6e55312e362e37090811019c233fe00000000000\
        003341c84d022000000043000102a21b1c516151625f101e313030203130302039303020363030203020302031373238\
        203130373920d1111f5d2f6e6f742f746869732f6f6e651300000100000000005466756c6c594e616d65233132333451\
        785179517a5f101f2f566f6c756d65732f54372f47616d65732f4f7665727761746368324d61635f101a2f566f6c756d\
        65732f4f6c642f4f7665727761746368324d61630008002f004500570060006c0073007f0084009600ac00b300b700ce\
        00d800dc00e000e400f6010d01130114011501180121012a012e01310133013501560159016701700175017f01810183\
        018501a700000000000002010000000000000028000000000000000000000000000001c4\
    ";
    /// A path that isn't ASCII, which the binary form keeps as UTF-16: "/Volumes/Été/Jeux 🎮/Overwatch2Mac".
    const ACCENT: &str = "\
        62706c6973743030d2010203045f100f696e7374616c6c4c6f636174696f6e51786f1022002f0056006f006c0075006d\
        00650073002f00c9007400e9002f004a0065007500780020d83cdfae002f004f00760065007200770061007400630068\
        0032004d006100631001080d1f2168000000000000010100000000000000050000000000000000000000000000006a\
    ";
    /// installLocation as a number.
    const NOT_TEXT: &str = "\
        62706c6973743030d101025f100f696e7374616c6c4c6f636174696f6e1007080b1d0000000000000101000000000000\
        00030000000000000000000000000000001f\
    ";

    fn unhex(text: &str) -> Vec<u8> {
        let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
        digits
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    /// A small binary property list of texts, written by hand for paths only known when the test runs.
    fn binary_plist(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut file = b"bplist00".to_vec();
        let mut offsets = vec![file.len()];
        let count = entries.len();
        file.push(0xD0 | count as u8);
        file.extend((1..=2 * count).map(|object| object as u8));
        let texts = entries
            .iter()
            .map(|entry| entry.0)
            .chain(entries.iter().map(|entry| entry.1));
        for text in texts {
            offsets.push(file.len());
            file.extend([0x5F, 0x11]);
            file.extend((text.len() as u16).to_be_bytes());
            file.extend(text.bytes());
        }
        let table = file.len();
        for offset in &offsets {
            file.extend((*offset as u16).to_be_bytes());
        }
        file.extend([0, 0, 0, 0, 0, 0, 2, 1]);
        for number in [offsets.len(), 0, table] {
            file.extend((number as u64).to_be_bytes());
        }
        file
    }

    #[test]
    fn reads_text_from_preferences() {
        let many = unhex(MANY);
        assert_eq!(
            plist::text(&many, "installLocation").as_deref(),
            Some("/Volumes/T7/Games/Overwatch2Mac")
        );
        assert_eq!(
            plist::text(&many, "otherInstallLocation").as_deref(),
            Some("/Volumes/Old/Overwatch2Mac")
        );
        assert_eq!(
            plist::text(&many, "battleTag").as_deref(),
            Some("Name#1234")
        );
        assert_eq!(
            plist::text(&many, "lastLaunchedVersion").as_deref(),
            Some("1.6.7")
        );
        // Not text, not at the top, or not there.
        for key in [
            "discordPresence",
            "launchCount",
            "volume",
            "lastChecked",
            "blob",
            "discordUnlocked",
            "nested",
            "big",
            "installLocatio",
            "installLocations",
            "",
        ] {
            assert_eq!(plist::text(&many, key), None, "{key}");
        }
        assert_eq!(
            plist::text(&unhex(ACCENT), "installLocation").as_deref(),
            Some("/Volumes/Été/Jeux 🎮/Overwatch2Mac")
        );
        assert_eq!(plist::text(&unhex(NOT_TEXT), "installLocation"), None);
        // The test's own writer makes what the reader reads.
        let own = binary_plist(&[
            ("a", "1"),
            ("BottleDir", "/Volumes/Games/Bottles"),
            ("z", ""),
        ]);
        assert_eq!(
            plist::text(&own, "BottleDir").as_deref(),
            Some("/Volumes/Games/Bottles")
        );
        assert_eq!(plist::text(&own, "z").as_deref(), Some(""));
        // The XML form.
        let xml = "<?xml version=\"1.0\"?>\n<plist version=\"1.0\"><dict>\n<key>a</key><integer>1</integer>\n<key>installLocation</key>\n\t<string>/Volumes/R&amp;D &lt;1&gt; &quot;x&quot; &apos;y&apos;/Overwatch2Mac</string>\n<key>b</key><true/></dict></plist>";
        assert_eq!(
            plist::text(xml.as_bytes(), "installLocation").as_deref(),
            Some("/Volumes/R&D <1> \"x\" 'y'/Overwatch2Mac")
        );
        assert_eq!(plist::text(xml.as_bytes(), "a"), None);
        assert_eq!(plist::text(xml.as_bytes(), "b"), None);
        assert_eq!(plist::text(xml.as_bytes(), "c"), None);
        assert_eq!(
            plist::text(b"<key>k</key><string>a &bogus; b</string>", "k"),
            None
        );
        assert_eq!(plist::text(b"<key>k</key><string>unfinished", "k"), None);
    }

    /// Another program's file can hold anything: cut short anywhere, or with any byte changed, it reads as text or
    /// as nothing, and never stops the program.
    #[test]
    fn broken_preferences_read_as_nothing() {
        for file in [unhex(MANY), unhex(ACCENT), unhex(NOT_TEXT)] {
            for length in 0..file.len() {
                let _ = plist::text(&file[..length], "installLocation");
                let mut ends_kept = file[..length / 2].to_vec();
                ends_kept.extend(&file[file.len() - 32..]);
                let _ = plist::text(&ends_kept, "installLocation");
            }
            for at in 0..file.len() {
                for value in [
                    0x00,
                    0x0F,
                    0x5F,
                    0x6F,
                    0xDF,
                    0xFF,
                    file[at] ^ 0x01,
                    file[at].wrapping_add(1),
                ] {
                    let mut changed = file.clone();
                    changed[at] = value;
                    let _ = plist::text(&changed, "installLocation");
                }
            }
        }
        // Counts and places far beyond the file.
        let mut huge = b"bplist00".to_vec();
        huge.extend([0xDF, 0x13]);
        huge.extend([0xFF; 8]);
        huge.extend([0, 0, 0, 0, 0, 0, 8, 8]);
        for number in [u64::MAX, 0, u64::MAX - 7] {
            huge.extend(number.to_be_bytes());
        }
        assert_eq!(plist::text(&huge, "installLocation"), None);
        assert_eq!(plist::text(b"bplist00", "installLocation"), None);
        assert_eq!(plist::text(b"", "installLocation"), None);
        assert_eq!(plist::text(&[0xFF; 100], "installLocation"), None);
    }

    #[test]
    fn a_file_far_too_large_is_not_read() {
        let folder = TempFolder::new("locate-large");
        let small = folder.path("small");
        fs::write(&small, b"abc").unwrap();
        assert_eq!(read_small(&small).as_deref(), Some(&b"abc"[..]));
        let large = folder.path("large");
        fs::File::create(&large)
            .unwrap()
            .set_len(SMALL_FILE + 1)
            .unwrap();
        assert_eq!(read_small(&large), None);
        assert_eq!(read_small(&folder.path("none")), None);
        assert_eq!(read_small(&folder.0), None);
    }

    #[test]
    fn labels() {
        let candidate = |kind, name: Option<&str>| Candidate {
            kind,
            name: name.map(str::to_string),
            log: PathBuf::new(),
        };
        assert_eq!(candidate(Kind::Recall, None).label(), "Recall");
        assert_eq!(candidate(Kind::Windows, None).label(), "Windows");
        assert_eq!(
            candidate(Kind::Lutris, Some("battlenet")).label(),
            "Lutris (battlenet)"
        );
        assert_eq!(candidate(Kind::Chosen, None).label(), "Chosen log");
    }
}
