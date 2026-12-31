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
