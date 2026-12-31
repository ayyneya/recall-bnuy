//! Where Overwatch.log is (Swift: OverwatchLogTail.logURL and InstallLocation), outside Recall too.
//! Only the macOS rule comes from Recall; Windows and Linux are untested guesses at the usual places.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

const LOG: &str = "Documents/Overwatch/Logs/Overwatch.log";
/// Recall's data folder, in ~/Library/Application Support unless the player chose another place.
const RECALL_FOLDER: &str = "Overwatch2Mac";

/// The log to follow: its own path, or where it will be when only its folders are there yet. None when no place it
/// could be in exists.
pub fn find_log(recall_root: Option<&Path>) -> Option<PathBuf> {
    match recall_root {
        Some(root) => newest(&in_users(&recall_users(root))),
        None => newest(&standard_places()),
    }
}

/// `--recall-root` may name the data folder itself or the folder it was put in.
fn recall_users(root: &Path) -> PathBuf {
    let inside = root.join(RECALL_FOLDER);
    let root = if !root.join("environment").is_dir() && inside.is_dir() {
        inside
    } else {
        root.to_path_buf()
    };
    root.join("environment/drive_c/users")
}

#[cfg(target_os = "macos")]
fn standard_places() -> Vec<PathBuf> {
    home().map_or_else(Vec::new, |home| {
        in_users(&recall_users(
            &home.join("Library/Application Support").join(RECALL_FOLDER),
        ))
    })
}

/// Untested. A Documents folder moved elsewhere (other than to OneDrive) isn't found: that takes --log.
#[cfg(windows)]
fn standard_places() -> Vec<PathBuf> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let mut homes = Vec::new();
    if let Some(profile) = var("USERPROFILE") {
        homes.push(profile.join("OneDrive"));
        homes.insert(0, profile);
    }
    homes.extend(var("OneDrive"));
    homes.iter().map(|home| home.join(LOG)).collect()
}

/// Untested, best effort: Steam's Proton prefix for Overwatch (app 2357570) in Steam's own library, Lutris's default
/// ~/Games/<game>, and the default Wine prefix. Steam libraries on other drives and other prefixes take --log.
#[cfg(not(any(target_os = "macos", windows)))]
fn standard_places() -> Vec<PathBuf> {
    let Some(home) = home() else {
        return Vec::new();
    };
    let mut prefixes: Vec<PathBuf> = [
        ".local/share/Steam",
        ".steam/steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    ]
    .iter()
    .map(|steam| home.join(steam).join("steamapps/compatdata/2357570/pfx"))
    .collect();
    prefixes.extend(names(&home.join("Games")).map(|game| home.join("Games").join(game)));
    prefixes.push(home.join(".wine"));
    prefixes
        .iter()
        .flat_map(|prefix| in_users(&prefix.join("drive_c/users")))
        .collect()
}

#[cfg(unix)]
fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Each Windows user's log in a Wine prefix, by name; Public and dot-names are no one's.
fn in_users(users: &Path) -> Vec<PathBuf> {
    names(users)
        .filter(|name| name != "Public")
        .map(|name| users.join(name).join(LOG))
        .collect()
}

/// What a folder holds, sorted, without dot-names; nothing when it can't be read.
fn names(folder: &Path) -> impl Iterator<Item = String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.starts_with('.'))
        .collect();
    names.sort();
    names.into_iter()
}

/// Several users with a log (an old prefix's left behind): the one written last. With none, the first whose Logs
/// folder is there, or the first of all.
fn newest(logs: &[PathBuf]) -> Option<PathBuf> {
    let mut best: Option<(SystemTime, &PathBuf)> = None;
    for log in logs {
        if let Ok(written) = std::fs::metadata(log).and_then(|meta| meta.modified()) {
            if best.is_none_or(|(time, _)| written > time) {
                best = Some((written, log));
            }
        }
    }
    best.map(|(_, log)| log)
        .or_else(|| {
            logs.iter()
                .find(|log| log.parent().is_some_and(Path::is_dir))
        })
        .or_else(|| logs.first())
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Duration;

    #[test]
    fn the_newest_users_log_wins() {
        let parent = std::env::temp_dir().join(format!("owp-root-{}", crate::random_id()));
        let root = parent.join(RECALL_FOLDER);
        let users = root.join("environment/drive_c/users");
        let found = || find_log(Some(&root));
        let is = |name: &str| found() == Some(users.join(name).join(LOG));
        assert_eq!(found(), None);
        for nobody in ["Public", ".hidden"] {
            fs::create_dir_all(users.join(nobody)).unwrap();
        }
        assert_eq!(found(), None);
        fs::create_dir_all(users.join("crossover")).unwrap();
        assert!(is("crossover"));
        fs::create_dir_all(users.join("zed/Documents/Overwatch/Logs")).unwrap();
        assert!(is("zed"));
        fs::create_dir_all(users.join("anna/Documents/Overwatch/Logs")).unwrap();
        let written = |name: &str, days: u64| {
            let file = fs::File::create(users.join(name).join(LOG)).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(days * 86_400))
                .unwrap();
        };
        written("zed", 0);
        written("anna", 1);
        assert!(is("zed"));
        written("zed", 2);
        assert!(is("anna"));
        // The folder the data folder was put in does too.
        assert_eq!(find_log(Some(&parent)), found());
        fs::remove_dir_all(&parent).unwrap();
    }
}
