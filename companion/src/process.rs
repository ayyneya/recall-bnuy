//! Finds the running game by its processes (Recall knows its own game's; here nothing is known but the name).

use crate::Millis;
use sysinfo::{
    Error, Pid, Process, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Game {
    pub pid: u32,
    /// When it started, to the second.
    pub started: Millis,
}

pub struct Scanner {
    system: System,
    game: Option<Game>,
}

impl Scanner {
    pub fn new() -> Result<Self, Error> {
        Ok(Self {
            system: System::new()?,
            game: None,
        })
    }

    /// The game running now. One already found is looked at alone until it ends; only then is every process read
    /// again.
    pub fn look(&mut self) -> Option<Game> {
        if let Some(game) = self.game {
            let pid = Pid::from_u32(game.pid);
            self.refresh(ProcessesToUpdate::Some(&[pid]));
            let still = self.system.process(pid).and_then(running_game);
            // Another process can get the same number later: its start tells (Linux works it out anew each time, so a
            // second or so either way is the same one).
            if still.is_some_and(|now| (now.started - game.started).abs() <= 2_000) {
                return self.game;
            }
        }
        self.refresh(ProcessesToUpdate::All);
        // The newest, should a run that is closing still be there.
        self.game = self
            .system
            .processes()
            .values()
            .filter_map(running_game)
            .max_by_key(|game| (game.started, game.pid));
        self.game
    }

    fn refresh(&mut self, which: ProcessesToUpdate) {
        // The command line is read every time: Wine writes the Windows program's name over it after the start.
        self.system.refresh_processes_specifics(
            which,
            true,
            ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
        );
    }
}

fn running_game(process: &Process) -> Option<Game> {
    if matches!(
        process.status(),
        ProcessStatus::Zombie | ProcessStatus::Dead
    ) {
        return None;
    }
    let command: Vec<_> = process.cmd().iter().map(|a| a.to_string_lossy()).collect();
    is_overwatch(&process.name().to_string_lossy(), &command).then(|| Game {
        pid: process.pid().as_u32(),
        started: process.start_time() as Millis * 1000,
    })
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
}
