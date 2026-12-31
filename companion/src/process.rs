//! Finds the running game by its processes (Recall knows its own game's; here nothing is known but the name), and,
//! under Wine, the prefix it runs in, which is where its log is.

use crate::Millis;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Game {
    pub pid: u32,
    /// When it started, to the second. When the system won't say, when it was first seen.
    pub started: Millis,
}

/// The process list couldn't be opened at all.
#[derive(Debug)]
pub struct Unreadable(String);

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A game process as the system tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    pid: u32,
    /// None when the system won't say when it started.
    started: Option<Millis>,
}

pub struct Scanner {
    processes: os::Processes,
    game: Option<Game>,
    /// The found game's start as the system told it (not the stand-in `Game.started` takes when it didn't).
    started: Option<Millis>,
    prefix: Option<PathBuf>,
}

impl Scanner {
    pub fn new() -> Result<Self, Unreadable> {
        Ok(Self {
            processes: os::Processes::new().map_err(Unreadable)?,
            game: None,
            started: None,
            prefix: None,
        })
    }

    /// The game running now. One already found is looked at alone until it ends; only then is every process read
    /// again.
    pub fn look(&mut self) -> Option<Game> {
        if let (Some(game), Some(was)) = (self.game, self.started) {
            // Another process can get the same number later: its start tells (Linux works it out anew each time, so a
            // second or so either way is the same one).
            let now = self.processes.one(game.pid).and_then(|seen| seen.started);
            if now.is_some_and(|now| (now - was).abs() <= 2_000) {
                return self.game;
            }
        }
        let seen = self.processes.all();
        // A game whose start the system won't tell is known by its number alone.
        let same = |game: &Game| {
            seen.is_some_and(|seen| seen.pid == game.pid && seen.started.is_none())
                && self.started.is_none()
        };
        if self.game.as_ref().is_some_and(same) {
            return self.game;
        }
        self.game = seen.map(|seen| Game {
            pid: seen.pid,
            started: seen.started.unwrap_or_else(crate::now_millis),
        });
        self.started = seen.and_then(|seen| seen.started);
        // Read once for each game found, not at every look.
        self.prefix = seen.and_then(|seen| self.processes.prefix(seen.pid));
        self.game
    }

    /// Whether the system said when the found game started. When it didn't, `Game.started` is only when it was
    /// first seen: good for telling one run from the next, not for telling which of the log's lines are this run's.
    pub fn start_known(&self) -> bool {
        self.started.is_some()
    }

    /// A scanner that has found this game without being told when it started (Windows, for a game it may not ask).
    #[cfg(test)]
    pub(crate) fn found_without_start(game: Game) -> Self {
        Self {
            processes: os::Processes::new().expect("the process list"),
            game: Some(game),
            started: None,
            prefix: None,
        }
    }

    /// The Wine prefix the found game runs in, from its own environment: where its log is, whatever started it.
    /// None on Windows, when the game isn't running under Wine, and when the system keeps the environment to itself:
    /// the log is then looked for in the known places (locate.rs).
    pub fn prefix(&self) -> Option<&Path> {
        self.prefix.as_deref()
    }
}

/// The newest, should a run that is closing still be there.
fn newest(games: impl Iterator<Item = Seen>) -> Option<Seen> {
    games.max_by_key(|seen| (seen.started, seen.pid))
}

/// Through sysinfo, on a Mac and on Linux.
#[cfg(unix)]
mod os {
    use super::{is_overwatch, newest, wine_prefix, Seen};
    use crate::Millis;
    use std::path::PathBuf;
    use sysinfo::{
        Pid, Process, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind,
    };

    pub struct Processes(System);

    impl Processes {
        pub fn new() -> Result<Self, String> {
            System::new().map(Self).map_err(|error| error.to_string())
        }

        pub fn one(&mut self, pid: u32) -> Option<Seen> {
            let pid = Pid::from_u32(pid);
            self.refresh(ProcessesToUpdate::Some(&[pid]), UpdateKind::Never);
            self.0.process(pid).and_then(running_game)
        }

        pub fn all(&mut self) -> Option<Seen> {
            self.refresh(ProcessesToUpdate::All, UpdateKind::Never);
            newest(self.0.processes().values().filter_map(running_game))
        }

        /// The environment is the process's own, as it was started with: the same user's can be read, another's
        /// can't, and then there is none.
        pub fn prefix(&mut self, pid: u32) -> Option<PathBuf> {
            let pid = Pid::from_u32(pid);
            self.refresh(ProcessesToUpdate::Some(&[pid]), UpdateKind::Always);
            wine_prefix(self.0.process(pid)?.environ())
        }

        fn refresh(&mut self, which: ProcessesToUpdate, environment: UpdateKind) {
            // The command line is read every time: Wine writes the Windows program's name over it after the start.
            // Not each process's threads: on Linux that is a folder read for every process, and a thread is no game.
            self.0.refresh_processes_specifics(
                which,
                true,
                ProcessRefreshKind::nothing()
                    .without_tasks()
                    .with_cmd(UpdateKind::Always)
                    .with_environ(environment),
            );
        }
    }

    fn running_game(process: &Process) -> Option<Seen> {
        if matches!(
            process.status(),
            ProcessStatus::Zombie | ProcessStatus::Dead
        ) {
            return None;
        }
        let command: Vec<_> = process.cmd().iter().map(|a| a.to_string_lossy()).collect();
        is_overwatch(&process.name().to_string_lossy(), &command).then(|| Seen {
            pid: process.pid().as_u32(),
            started: Some(process.start_time() as Millis * 1000).filter(|started| *started > 0),
        })
    }
}

/// On Windows the game is a process under its own name, so the list of names is all that is read: no other process
/// is opened, and the game's only to ask when it started, with the least right there is. (sysinfo opens every
/// process, the game too, with the right to read its memory, and keeps it open: not something to do to a game that
/// looks out for cheats.) Untested: written against Windows' documentation and compiled, never run.
#[cfg(windows)]
mod os {
    use super::{is_overwatch, newest, Seen};
    use crate::Millis;
    use std::path::PathBuf;
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    /// What GetExitCodeProcess says of a process that hasn't ended (STILL_ACTIVE).
    const STILL_ACTIVE: u32 = 259;
    /// From 1601, in tenths of a microsecond, to 1970 in milliseconds.
    const TICKS_PER_MILLI: i64 = 10_000;
    const TO_1970: Millis = 11_644_473_600_000;
    const GAME: &str = "Overwatch.exe";

    pub struct Processes;

    enum State {
        Running(Millis),
        Ended,
        /// It can't be asked (another user's, or guarded).
        Unknown,
    }

    impl Processes {
        pub fn new() -> Result<Self, String> {
            Ok(Self)
        }

        pub fn one(&mut self, pid: u32) -> Option<Seen> {
            match state(pid) {
                State::Running(started) => Some(Seen {
                    pid,
                    started: Some(started),
                }),
                State::Ended | State::Unknown => None,
            }
        }

        pub fn all(&mut self) -> Option<Seen> {
            newest(games().into_iter().filter_map(|pid| match state(pid) {
                State::Running(started) => Some(Seen {
                    pid,
                    started: Some(started),
                }),
                State::Unknown => Some(Seen { pid, started: None }),
                State::Ended => None,
            }))
        }

        /// No Wine on Windows: the log is in the player's own Documents.
        pub fn prefix(&mut self, _pid: u32) -> Option<PathBuf> {
            None
        }
    }

    /// Every process named as the game.
    fn games() -> Vec<u32> {
        let mut found = Vec::new();
        // SAFETY: the entry is this function's own, zeroed and told its size as the calls ask; the snapshot is used
        // only while open and closed before returning.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
                return found;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot, &mut entry);
            while more != 0 {
                let name = &entry.szExeFile;
                let length = name.iter().position(|c| *c == 0).unwrap_or(name.len());
                // Only a name as long as the game's is worth turning into text.
                if length == GAME.len()
                    && is_overwatch::<&str>(&String::from_utf16_lossy(&name[..length]), &[])
                {
                    found.push(entry.th32ProcessID);
                }
                more = Process32NextW(snapshot, &mut entry);
            }
            CloseHandle(snapshot);
        }
        found
    }

    fn state(pid: u32) -> State {
        // SAFETY: the handle is checked before use and closed before returning; every pointer is to a local that
        // outlives the call.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return State::Unknown;
            }
            let mut code = 0u32;
            let zero = FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            };
            let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
            let state = if GetExitCodeProcess(process, &mut code) != 0 && code != STILL_ACTIVE {
                State::Ended
            } else if GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user)
                != 0
            {
                let ticks = ((created.dwHighDateTime as i64) << 32) | created.dwLowDateTime as i64;
                State::Running(ticks / TICKS_PER_MILLI - TO_1970)
            } else {
                State::Unknown
            };
            CloseHandle(process);
            state
        }
    }
}

/// The process is Overwatch.exe by name (Windows), by the Windows path Wine puts in argv[0] (what Recall's own
/// scan of `ps` looks for on a Mac), or a Wine loader started with it. Other programs that only mention the file, such
/// as an editor or grep, are not.
fn is_overwatch<S: AsRef<str>>(name: &str, command: &[S]) -> bool {
    let is_game = |path: &str| file_name(path).eq_ignore_ascii_case("Overwatch.exe");
    let first = command.first().map_or("", |a| a.as_ref());
    let loader = [name, first]
        .iter()
        .any(|p| file_name(p).to_ascii_lowercase().starts_with("wine"));
    is_game(name)
        || is_game(first)
        || (loader && command.iter().skip(1).any(|a| is_game(a.as_ref())))
}

/// The last part of a Windows or a Unix path.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path).trim_end()
}

/// The Wine prefix a process was started in, from its environment ("NAME=value" entries): WINEPREFIX, which Wine's
/// launchers set (Recall, CrossOver, Lutris, Bottles, Heroic, Proton itself), or the folder Steam gives Proton, whose
/// prefix is the "pfx" inside. None for plain Wine in its default ~/.wine, which sets neither.
#[cfg(unix)]
pub fn wine_prefix<S: AsRef<std::ffi::OsStr>>(environment: &[S]) -> Option<PathBuf> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let folder = |name: &str| {
        environment.iter().find_map(|entry| {
            let value = entry.as_ref().as_bytes().strip_prefix(name.as_bytes())?;
            let folder = Path::new(OsStr::from_bytes(value.strip_prefix(b"=")?));
            folder.is_absolute().then_some(folder)
        })
    };
    folder("WINEPREFIX")
        .map(Path::to_path_buf)
        .or_else(|| folder("STEAM_COMPAT_DATA_PATH").map(|steam| steam.join("pfx")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_game_and_nothing_else() {
        let windows = r"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe";
        for (name, command) in [
            ("Overwatch.exe", vec![]),
            ("wine", vec![windows]),
            ("wine64-preloader", vec![windows, "-uid", "prometheus"]),
            ("wine", vec!["/x/bin/wine", windows]),
            ("Main", vec!["Z:/Games/Overwatch/_retail_/overwatch.exe"]),
        ] {
            assert!(is_overwatch(name, &command), "{name} {command:?}");
        }
        for (name, command) in [
            ("grep", vec!["grep", "Overwatch.exe"]),
            ("vim", vec!["vim", "/tmp/Overwatch.exe"]),
            ("wine", vec!["/x/bin/wine", r"C:\Overwatch Launcher.exe"]),
            ("Overwatch Launcher.exe", vec![]),
            ("ow-presence", vec!["ow-presence", "--log", "Overwatch.log"]),
            ("", vec![]),
        ] {
            assert!(!is_overwatch(name, &command), "{name} {command:?}");
        }
    }

    #[test]
    fn a_start_the_system_didnt_tell_is_not_known() {
        assert!(!Scanner::new().unwrap().start_known(), "nothing found yet");
        let game = Game {
            pid: 7,
            started: 1_792_000_000_000,
        };
        assert!(!Scanner::found_without_start(game).start_known());
    }

    #[test]
    fn the_newest_of_several() {
        let seen = |pid, started| Seen { pid, started };
        let games = [
            seen(40, Some(2_000)),
            seen(90, Some(1_000)),
            seen(41, Some(2_000)),
            seen(99, None),
        ];
        assert_eq!(newest(games.into_iter()), Some(seen(41, Some(2_000))));
        assert_eq!(newest([seen(7, None)].into_iter()), Some(seen(7, None)));
        assert_eq!(newest(std::iter::empty()), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_prefix_from_the_environment() {
        let prefix = |environment: &[&str]| wine_prefix(environment);
        let path = |text: &str| Some(PathBuf::from(text));
        assert_eq!(prefix(&[]), None);
        assert_eq!(prefix(&["HOME=/home/ana", "PATH=/usr/bin"]), None);
        assert_eq!(
            prefix(&["HOME=/home/ana", "WINEPREFIX=/home/ana/Games/battlenet"]),
            path("/home/ana/Games/battlenet")
        );
        // Recall's, with a space in it.
        let recall = "/Users/ana/Library/Application Support/Overwatch2Mac/environment";
        assert_eq!(
            prefix(&[&format!("WINEPREFIX={recall}"), "WINEARCH=win64"]),
            path(recall)
        );
        // Steam names the folder around the prefix; Proton's own WINEPREFIX, when there, is the prefix itself.
        let steam = "STEAM_COMPAT_DATA_PATH=/mnt/games/steamapps/compatdata/2357570";
        assert_eq!(
            prefix(&[steam]),
            path("/mnt/games/steamapps/compatdata/2357570/pfx")
        );
        assert_eq!(
            prefix(&[steam, "WINEPREFIX=/elsewhere/pfx"]),
            path("/elsewhere/pfx")
        );
        // Not a whole path, empty, or only a name that starts the same: none.
        assert_eq!(prefix(&["WINEPREFIX=", "WINEPREFIX=relative/prefix"]), None);
        assert_eq!(
            prefix(&["WINEPREFIXES=/a", "XWINEPREFIX=/b", "WINEPREFIX"]),
            None
        );
        // A value with = in it is whole.
        assert_eq!(prefix(&["WINEPREFIX=/a=b/c"]), path("/a=b/c"));
        // A broken one doesn't hide a good one after it.
        assert_eq!(prefix(&["WINEPREFIX=", "WINEPREFIX=/good"]), path("/good"));
    }

    /// The real scan, with a process made to look like the game under Wine: found by its number, read alone after,
    /// and gone when it ends.
    #[cfg(unix)]
    #[test]
    fn finds_a_running_game_and_sees_it_end() {
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};
        let prefix = "/tmp/owp-test-prefix/not there";
        let spawned = Command::new("sleep")
            .arg("30")
            .arg0(r"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe")
            .env("WINEPREFIX", prefix)
            .stdin(Stdio::null())
            .spawn();
        // No `sleep` to run here: nothing to test with.
        let Ok(mut child) = spawned else { return };
        let mut scanner = Scanner::new().unwrap();
        let game = scanner.look();
        let again = scanner.look();
        let start_known = scanner.start_known();
        let found_prefix = scanner.prefix().map(Path::to_path_buf);
        child.kill().unwrap();
        child.wait().unwrap();
        let after = scanner.look();

        let game = game.expect("the process list shows the test's own child");
        assert_eq!(game.pid, child.id());
        assert!(start_known, "the system says when it started");
        let age = crate::now_millis() - game.started;
        assert!((-2_000..120_000).contains(&age), "started {age} ms ago");
        assert_eq!(again, Some(game));
        // Linux lets a user read their own processes' environment. macOS does too, except for some of Apple's own
        // programs, and `sleep` is one of those: there, none is as good.
        if cfg!(target_os = "linux") {
            assert_eq!(found_prefix, Some(PathBuf::from(prefix)));
        } else {
            assert!(found_prefix.is_none() || found_prefix == Some(PathBuf::from(prefix)));
        }
        // Gone (unless the real game happens to be running beside the tests).
        assert_ne!(after.map(|game| game.pid), Some(child.id()));
        assert!(after.is_some() || scanner.prefix().is_none());
    }
}
