use ow_presence::app::{App, Command, Output, Problem, Setup, State};
use ow_presence::cli::{self, Action, RunOptions};
use ow_presence::paths::AppPaths;
use ow_presence::APP_NAME;
use serde_json::Value;
use std::fmt::Display;
use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;

fn main() -> ExitCode {
    let invocation = match cli::parse(std::env::args_os().skip(1)) {
        Ok(invocation) => invocation,
        Err(problem) => {
            note(format_args!("{problem}\n\nSee `{APP_NAME} --help`."));
            return ExitCode::from(2);
        }
    };
    // Help and the version need no folders.
    if matches!(invocation.action, Action::Help | Action::Version) {
        let said = match invocation.action {
            Action::Help => cli::USAGE.to_string(),
            _ => format!("{APP_NAME} {}\n", env!("CARGO_PKG_VERSION")),
        };
        // Whoever was reading is gone: nothing left to say.
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(said.as_bytes()).and_then(|()| out.flush());
        return ExitCode::SUCCESS;
    }
    let Some(paths) = cli::app_paths(invocation.home.as_deref()) else {
        note(
            "no home folder to keep the settings in; name one with --home <dir> or OW_PRESENCE_HOME",
        );
        return ExitCode::FAILURE;
    };
    let done = match invocation.action {
        Action::Run(options) => run(options, paths),
        action => cli::execute(&action, &paths, &mut std::io::stdout().lock()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            note(problem);
            ExitCode::FAILURE
        }
    }
}

/// A line on stderr. Whoever read it may be gone (the terminal closed, the other end of a pipe ended): the line is
/// then lost and the program goes on, where `eprintln!` would stop it, on the main thread before the run is saved,
/// or on Discord's thread, which would leave the program running without a card.
fn note(line: impl Display) {
    let _ = writeln!(std::io::stderr(), "{line}");
}

/// The program itself: runs until Ctrl-C, which takes the card down.
fn run(options: RunOptions, paths: AppPaths) -> Result<(), String> {
    // Before anything is started: the long run keeps out of the game's way (Swift: qos .utility).
    ow_presence::quiet::program();
    let output = if options.dry_run {
        Output::Cards(Box::new(print))
    } else {
        Output::Discord
    };
    let verbose = options.verbose;
    let app = App::new(Setup {
        paths,
        output,
        level: options.level,
        log: options.log,
        assume_running: options.assume_running,
        verbose,
        notes: Arc::new(|line| note(line)),
    });
    let app = match app {
        Ok(app) => app,
        Err(Problem::AlreadyRunning) => {
            return Err(format!(
                "{APP_NAME} is already running. Its settings change with `{APP_NAME} level`, `on`, `off` and the other commands."
            ))
        }
        Err(Problem::Other(problem)) => return Err(problem),
    };
    let remote = app.remote();
    ctrlc::set_handler(move || {
        remote.send(Command::Quit);
    })
    .map_err(|error| format!("can't listen for Ctrl-C: {error}"))?;
    // After ctrlc's: Windows asks the handler set last first.
    #[cfg(windows)]
    if !console::listen(app.remote()) {
        note("can't listen for the console closing: a run it ends then isn't kept");
    }
    let state = app.state();
    let level = cli::level_name(state.level);
    let power = if state.power {
        ""
    } else {
        ", the card off (`on` turns it on)"
    };
    if options.assume_running {
        note(format_args!(
            "{APP_NAME} ({level}{power}): taking the game as running"
        ));
    } else {
        note(format_args!(
            "{APP_NAME} ({level}{power}): waiting for Overwatch; Ctrl-C quits"
        ));
    }
    app.run(|state| {
        if verbose {
            note(told(state));
        }
    });
    #[cfg(windows)]
    console::FINISHED.tell();
    Ok(())
}

/// One card as a line of JSON; null when it came down.
fn print(card: Option<&Value>) {
    let mut out = std::io::stdout().lock();
    let written = match card {
        Some(card) => writeln!(out, "{card}"),
        None => writeln!(out, "null"),
    };
    // Whoever was reading is gone: nothing left to print for.
    if written.and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
}

/// The state in a line, for --verbose: what is on, never what a card says.
fn told(state: &State) -> String {
    let yes = |yes: bool, a: &'static str, b: &'static str| if yes { a } else { b };
    let log = state.log.as_ref().map_or("none".into(), |log| log.label());
    format!(
        "[app] level {}, card {}, game {}, log {log}, card {}, Discord {}{}",
        cli::level_name(state.level),
        yes(state.power, "on", "off"),
        yes(state.game, "running", "not running"),
        yes(state.card.is_some(), "up", "down"),
        yes(state.connected, "connected", "not connected"),
        yes(state.accepted, ", card taken", ""),
    )
}

/// What a console's event is answered with, apart from the system's own calls so that it runs in the tests on any
/// system.
// Swift: none of this. Recall is told by macOS before it quits (willTerminate) and records the run then.
#[cfg(any(windows, test))]
mod closing {
    use std::sync::{Condvar, Mutex, PoisonError};
    use std::time::Duration;

    /// The console's events that end the program whatever is answered (wincon.h): its window closed, the user logs
    /// off, the computer shuts down. Ctrl-C (0) and Ctrl-Break (1) are ctrlc's, and end nothing by themselves.
    pub const ENDING: [u32; 3] = [2, 5, 6];

    /// How long the loop gets to take the card down and keep the run. Windows ends the program five seconds after
    /// asking at the latest, and at once when the handler returns.
    pub const WAIT: Duration = Duration::from_secs(4);

    /// Whether the program's loop has ended, told by the main thread to whoever waits for it.
    pub struct Finished {
        done: Mutex<bool>,
        told: Condvar,
    }

    impl Finished {
        pub const fn new() -> Self {
            Self {
                done: Mutex::new(false),
                told: Condvar::new(),
            }
        }

        pub fn tell(&self) {
            *self.done.lock().unwrap_or_else(PoisonError::into_inner) = true;
            self.told.notify_all();
        }

        /// Waits until told, for so long at most; whether it was told.
        pub fn wait(&self, at_most: Duration) -> bool {
            let done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
            let waited = self.told.wait_timeout_while(done, at_most, |done| !*done);
            *waited.unwrap_or_else(PoisonError::into_inner).0
        }
    }

    /// Answers one of the console's events. False for one that isn't this handler's: the next one is asked, which
    /// is ctrlc's. One that ends the program: the loop is asked to quit and waited for, since the program is gone
    /// as soon as this returns; then true.
    pub fn answer(event: u32, quit: impl FnOnce(), finished: &Finished, at_most: Duration) -> bool {
        if !ENDING.contains(&event) {
            return false;
        }
        quit();
        finished.wait(at_most);
        true
    }
}

/// Windows: closing the console window, logging off and shutting down. ctrlc's handler answers these at once, and
/// Windows then ends the program before its loop has seen the quit, so the run so far never reached the history.
/// This handler is asked before ctrlc's and answers only when the loop has ended (or took too long).
/// Untested on a real Windows.
#[cfg(windows)]
mod console {
    use super::closing::{self, Finished};
    use ow_presence::app::{Command, Remote};
    use std::sync::OnceLock;
    use windows_sys::core::BOOL;
    use windows_sys::Win32::System::Console::{
        SetConsoleCtrlHandler, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
    };

    const _: () = {
        assert!(closing::ENDING[0] == CTRL_CLOSE_EVENT);
        assert!(closing::ENDING[1] == CTRL_LOGOFF_EVENT);
        assert!(closing::ENDING[2] == CTRL_SHUTDOWN_EVENT);
    };

    static REMOTE: OnceLock<Remote> = OnceLock::new();
    /// Told once `App::run` has returned: the card is down and the run kept.
    pub static FINISHED: Finished = Finished::new();

    /// Called by Windows on a thread of its own.
    unsafe extern "system" fn handler(event: u32) -> BOOL {
        let quit = || {
            ow_presence::quiet::hurry();
            if let Some(remote) = REMOTE.get() {
                remote.send(Command::Quit);
            }
        };
        BOOL::from(closing::answer(event, quit, &FINISHED, closing::WAIT))
    }

    /// False when Windows wouldn't have it.
    pub fn listen(remote: Remote) -> bool {
        let _ = REMOTE.set(remote);
        unsafe { SetConsoleCtrlHandler(Some(handler), 1) != 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::closing::{answer, Finished, ENDING, WAIT};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    /// Ctrl-C and Ctrl-Break are left to ctrlc: not answered, nothing asked, nothing waited for.
    #[test]
    fn ctrl_c_is_not_this_handlers() {
        let finished = Finished::new();
        let asked = AtomicUsize::new(0);
        let start = Instant::now();
        for event in [0, 1, 3, 4, 7] {
            let quit = || {
                asked.fetch_add(1, Ordering::SeqCst);
            };
            assert!(!answer(event, quit, &finished, WAIT), "{event}");
        }
        assert_eq!(asked.load(Ordering::SeqCst), 0);
        assert!(start.elapsed() < WAIT);
    }

    /// The window closed, a logoff, a shutdown: the loop is asked to quit, and the answer waits until it has.
    #[test]
    fn a_closing_console_waits_for_the_loop_to_end() {
        assert_eq!(ENDING, [2, 5, 6]);
        assert!(WAIT < Duration::from_secs(5), "Windows waits five seconds");
        for event in ENDING {
            let finished = Finished::new();
            let asked = AtomicUsize::new(0);
            let start = Instant::now();
            let ended = std::thread::scope(|scope| {
                // The loop: quits when asked, which takes it a while (the card comes down, the run is kept).
                scope.spawn(|| {
                    while asked.load(Ordering::SeqCst) == 0 {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    std::thread::sleep(Duration::from_millis(150));
                    finished.tell();
                    Instant::now()
                });
                let quit = || {
                    asked.fetch_add(1, Ordering::SeqCst);
                };
                assert!(answer(event, quit, &finished, Duration::from_secs(30)));
                Instant::now()
            });
            assert_eq!(asked.load(Ordering::SeqCst), 1);
            let waited = ended - start;
            assert!(waited >= Duration::from_millis(150), "{waited:?}");
            assert!(waited < Duration::from_secs(20), "{waited:?}");
            // Told already: no wait at all.
            assert!(finished.wait(Duration::from_secs(30)));
        }
    }

    /// A loop that doesn't end in time: answered all the same, before Windows stops waiting.
    #[test]
    fn a_loop_that_hangs_is_not_waited_for_longer() {
        let finished = Finished::new();
        let start = Instant::now();
        assert!(answer(2, || {}, &finished, Duration::from_millis(100)));
        let waited = start.elapsed();
        assert!(waited >= Duration::from_millis(100), "{waited:?}");
        assert!(waited < Duration::from_secs(20), "{waited:?}");
        assert!(!finished.wait(Duration::ZERO));
    }
}
