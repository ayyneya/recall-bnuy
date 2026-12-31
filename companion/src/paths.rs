//! Where this program keeps its own files, on each system. Nothing of the game's or Recall's is ever written: only
//! what is under these two folders.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The folder's name on every system. The app's name isn't decided: this is the one place it is written.
pub const APP_FOLDER: &str = "ow-presence";
/// Names one folder for everything, instead of the system's places: for the tests, and to carry the program around.
pub const HOME_VARIABLE: &str = "OW_PRESENCE_HOME";

/// The system's rules to go by. The tests pick one; the program asks `current`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Mac,
    Windows,
    /// Linux, and any other Unix: they keep to the same places.
    Linux,
}

impl Os {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Os::Mac
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

/// How an environment variable is read: the tests give their own.
pub type Env<'a> = &'a dyn Fn(&str) -> Option<OsString>;

/// The program's real environment.
pub fn system_env(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

/// A folder named by a variable. One that is empty or not a whole path (a relative XDG folder is to be ignored, the
/// specification says) counts as not set.
pub fn folder(env: Env, name: &str) -> Option<PathBuf> {
    env(name)
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
}

/// The player's home folder.
pub fn home(os: Os, env: Env) -> Option<PathBuf> {
    folder(
        env,
        match os {
            Os::Windows => "USERPROFILE",
            Os::Mac | Os::Linux => "HOME",
        },
    )
}

/// This program's own folders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    /// The player's choices (settings.json).
    pub config: PathBuf,
    /// What the program remembers (the history, what it learned of the profile).
    pub data: PathBuf,
}

impl AppPaths {
    /// From the real environment. None when the system names no home at all.
    pub fn system() -> Option<Self> {
        Self::resolve(Os::current(), &system_env)
    }

    /// macOS: ~/Library/Application Support/ow-presence for both. Windows: %APPDATA%\ow-presence for both. Linux:
    /// $XDG_CONFIG_HOME/ow-presence and $XDG_DATA_HOME/ow-presence, or ~/.config and ~/.local/share.
    /// OW_PRESENCE_HOME, when set, is both, as it is (from where the program was started, when it isn't a whole
    /// path: "." keeps everything beside a program carried around).
    pub fn resolve(os: Os, env: Env) -> Option<Self> {
        let own = env(HOME_VARIABLE).filter(|own| !own.is_empty());
        if let Some(own) = own.and_then(|own| std::path::absolute(own).ok()) {
            return Some(Self {
                config: own.clone(),
                data: own,
            });
        }
        let home = home(os, env);
        let under = |base: Option<PathBuf>| base.map(|base| base.join(APP_FOLDER));
        let (config, data) = match os {
            Os::Mac => {
                let support = under(home.map(|home| home.join("Library/Application Support")));
                (support.clone(), support)
            }
            Os::Windows => {
                let roaming = folder(env, "APPDATA")
                    .or(home.map(|home| home.join("AppData").join("Roaming")));
                (under(roaming.clone()), under(roaming))
            }
            Os::Linux => (
                under(folder(env, "XDG_CONFIG_HOME").or(home.clone().map(|h| h.join(".config")))),
                under(folder(env, "XDG_DATA_HOME").or(home.map(|h| h.join(".local/share")))),
            ),
        };
        Some(Self {
            config: config?,
            data: data?,
        })
    }

    pub fn settings_file(&self) -> PathBuf {
        self.config.join(crate::settings::FILE)
    }

    /// What is remembered of the game's runs and the profile's changes.
    pub fn history_file(&self) -> PathBuf {
        self.data
            .join(crate::career::history::CareerHistoryStore::FILE)
    }

    /// What the last looks learned of the profile.
    pub fn profile_file(&self) -> PathBuf {
        self.data.join(crate::career::profile::CareerProfile::FILE)
    }
}

/// The player's Downloads folder, where an export goes: ~/Downloads on a Mac; on Linux the folder the desktop
/// names (XDG_DOWNLOAD_DIR, in the environment or in user-dirs.dirs), or ~/Downloads; on Windows Downloads in the
/// player's folder.
// Swift: asks macOS (FileManager's downloadsDirectory). Windows is not asked here: a Downloads folder the player
// moved elsewhere isn't followed.
pub fn downloads(os: Os, env: Env) -> Option<PathBuf> {
    let home = home(os, env)?;
    if os == Os::Linux {
        let named = folder(env, "XDG_DOWNLOAD_DIR").or_else(|| {
            let config = folder(env, "XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
            let dirs = fs::read_to_string(config.join("user-dirs.dirs")).ok()?;
            user_dir(&dirs, "XDG_DOWNLOAD_DIR", &home)
        });
        if let Some(named) = named {
            return Some(named);
        }
    }
    Some(home.join("Downloads"))
}

/// A folder from the desktop's user-dirs.dirs: `XDG_DOWNLOAD_DIR="$HOME/Downloads"`, or a whole path.
fn user_dir(dirs: &str, name: &str, home: &Path) -> Option<PathBuf> {
    let value = dirs.lines().find_map(|line| {
        let (key, value) = line.trim().split_once('=')?;
        (key.trim() == name).then(|| value.trim().trim_matches('"'))
    })?;
    let folder = match value.strip_prefix("$HOME") {
        Some(below) => home.join(below.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    folder.is_absolute().then_some(folder)
}

/// Writes a file whole or not at all: a copy beside it, then put in its place, so a crash or a full drive never
/// leaves half a file (Swift: Data.write(options:.atomic)). The folder is made if it isn't there.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty());
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file's path"))?;
    if let Some(folder) = folder {
        fs::create_dir_all(folder)?;
    }
    let mut beside = OsString::from(".");
    beside.push(name);
    beside.push(format!(".{}.tmp", crate::random_id()));
    let beside = path.with_file_name(beside);
    let written = write_new(&beside, bytes).and_then(|()| fs::rename(&beside, path));
    if written.is_err() {
        let _ = fs::remove_file(&beside);
    }
    written
}

fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    // The player's own: a BattleTag is in there. (macOS keeps an app's settings to its user the same way.)
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// A folder of the test's own in the system's temporary place, gone when the test ends.
#[cfg(test)]
pub(crate) struct TempFolder(pub PathBuf);

#[cfg(test)]
impl TempFolder {
    pub fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("owp-{name}-{}", crate::random_id()));
        fs::create_dir_all(&folder).unwrap();
        // The real path: macOS's temporary folder is reached through a link.
        Self(fs::canonicalize(&folder).unwrap())
    }

    pub fn path(&self, below: &str) -> PathBuf {
        below
            .split('/')
            .fold(self.0.clone(), |path, part| path.join(part))
    }
}

#[cfg(test)]
impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn resolve(os: Os, set: &[(&str, &str)]) -> Option<AppPaths> {
        let set: HashMap<&str, &str> = set.iter().copied().collect();
        AppPaths::resolve(os, &|name| set.get(name).map(OsString::from))
    }

    /// A whole path on the system the tests run on (Windows wants a drive).
    fn whole(path: &str) -> String {
        if cfg!(windows) {
            format!("C:{path}")
        } else {
            path.to_string()
        }
    }

    #[test]
    fn downloads_are_where_the_system_keeps_them() {
        let home = whole("/home/ana");
        let at = |below: &str| PathBuf::from(&home).join(below);
        let find = |os: Os, set: &[(&str, &str)]| {
            let set: HashMap<&str, &str> = set.iter().copied().collect();
            downloads(os, &|name| set.get(name).map(OsString::from))
        };
        assert_eq!(find(Os::Mac, &[("HOME", &home)]), Some(at("Downloads")));
        assert_eq!(
            find(Os::Windows, &[("USERPROFILE", &home)]),
            Some(at("Downloads"))
        );
        assert_eq!(find(Os::Mac, &[]), None);
        // Linux: the desktop's own name for it, in the environment or its file; else the usual one.
        let named = whole("/data/Incoming");
        assert_eq!(
            find(Os::Linux, &[("HOME", &home), ("XDG_DOWNLOAD_DIR", &named)]),
            Some(PathBuf::from(&named))
        );
        let config = TempFolder::new("dirs");
        let config_home = config.0.to_str().unwrap();
        let set = [("HOME", home.as_str()), ("XDG_CONFIG_HOME", config_home)];
        assert_eq!(find(Os::Linux, &set), Some(at("Downloads")));
        let dirs = "# made by the desktop\nXDG_DESKTOP_DIR=\"$HOME/Bureau\"\nXDG_DOWNLOAD_DIR=\"$HOME/Téléchargements\"\n";
        fs::write(config.path("user-dirs.dirs"), dirs).unwrap();
        assert_eq!(find(Os::Linux, &set), Some(at("Téléchargements")));
        assert_eq!(
            user_dir("XDG_DOWNLOAD_DIR=\"relative\"", "XDG_DOWNLOAD_DIR", &at("")),
            None
        );
        let whole_path = format!("XDG_DOWNLOAD_DIR=\"{named}\"");
        assert_eq!(
            user_dir(&whole_path, "XDG_DOWNLOAD_DIR", &at("")),
            Some(PathBuf::from(&named))
        );
    }

    #[test]
    fn each_systems_own_places() {
        let home = whole("/home/ana");
        let at = |below: &str| PathBuf::from(&home).join(below);
        let mac = resolve(Os::Mac, &[("HOME", &home)]).unwrap();
        assert_eq!(mac.config, at("Library/Application Support/ow-presence"));
        assert_eq!(mac.data, mac.config);
        assert_eq!(mac.settings_file(), mac.config.join("settings.json"));

        let linux = resolve(Os::Linux, &[("HOME", &home)]).unwrap();
        assert_eq!(linux.config, at(".config/ow-presence"));
        assert_eq!(linux.data, at(".local/share/ow-presence"));
        let (config, data) = (whole("/x/config"), whole("/x/data"));
        let moved = resolve(
            Os::Linux,
            &[
                ("HOME", &home),
                ("XDG_CONFIG_HOME", &config),
                ("XDG_DATA_HOME", &data),
            ],
        )
        .unwrap();
        assert_eq!(moved.config, PathBuf::from(&config).join("ow-presence"));
        assert_eq!(moved.data, PathBuf::from(&data).join("ow-presence"));
        // Empty or not a whole path: as if not set.
        let ignored = resolve(
            Os::Linux,
            &[
                ("HOME", &home),
                ("XDG_CONFIG_HOME", ""),
                ("XDG_DATA_HOME", "data"),
            ],
        );
        assert_eq!(ignored, Some(linux));

        let roaming = whole("/Users/ana/AppData/Roaming");
        let windows = resolve(Os::Windows, &[("APPDATA", &roaming), ("HOME", &home)]).unwrap();
        assert_eq!(windows.config, PathBuf::from(&roaming).join("ow-presence"));
        assert_eq!(windows.data, windows.config);
        let without = resolve(Os::Windows, &[("USERPROFILE", &home)]).unwrap();
        assert_eq!(without.config, at("AppData").join("Roaming/ow-presence"));
    }

    #[test]
    fn one_folder_of_its_own_and_no_home_at_all() {
        let (own, home) = (whole("/stick/owp"), whole("/home/ana"));
        for os in [Os::Mac, Os::Windows, Os::Linux] {
            let paths = resolve(
                os,
                &[
                    (HOME_VARIABLE, &own),
                    ("HOME", &home),
                    ("USERPROFILE", &home),
                    ("APPDATA", &home),
                    ("XDG_CONFIG_HOME", &home),
                ],
            )
            .unwrap();
            assert_eq!(paths.config, PathBuf::from(&own));
            assert_eq!(paths.data, PathBuf::from(&own));
            assert_eq!(resolve(os, &[]), None);
            assert_eq!(resolve(os, &[(HOME_VARIABLE, "")]), None);
            // Not a whole path: from where the program was started.
            let beside = resolve(os, &[(HOME_VARIABLE, "kept/here")]).unwrap();
            assert!(beside.config.is_absolute() && beside.config.ends_with("kept/here"));
            assert_eq!(beside.data, beside.config);
        }
        // Linux with only one of its folders named and no home: the other is missing, so nothing is.
        assert_eq!(resolve(Os::Linux, &[("XDG_CONFIG_HOME", &own)]), None);
    }

    #[test]
    fn writes_whole_files() {
        let folder = TempFolder::new("atomic");
        let file = folder.path("a/b/kept.json");
        write_atomic(&file, b"one").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"one");
        write_atomic(&file, b"two, longer").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"two, longer");
        // Nothing is left beside it.
        let beside: Vec<_> = fs::read_dir(file.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(beside, ["kept.json"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // A folder in the file's place: an error, and still nothing left beside it.
        let taken = folder.path("a/taken");
        fs::create_dir_all(taken.join("inside")).unwrap();
        assert!(write_atomic(&taken, b"x").is_err());
        assert_eq!(fs::read_dir(folder.path("a")).unwrap().count(), 2);
        assert!(write_atomic(Path::new("/"), b"x").is_err());
    }
}
