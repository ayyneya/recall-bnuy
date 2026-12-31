use ow_presence::card::Level;
use ow_presence::cli::{self, Options, Parsed};
use ow_presence::ipc::{Config, DiscordIpc};
use ow_presence::process::{Game, Scanner};
use ow_presence::runner::{Runner, Sink};
use ow_presence::{locate, now_millis, transport};
use serde_json::Value;
use std::io::Write;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How often the game is looked for (or, found, whether it's still there), and its log read.
const SCAN: Duration = Duration::from_secs(3);
const LOG: Duration = Duration::from_secs(1);

enum Output {
    Discord(DiscordIpc),
    Print,
}

impl Sink for Output {
    fn show(&mut self, activity: &Value) {
        match self {
            Output::Discord(ipc) => ipc.set(Some(activity.clone()), false),
            Output::Print => print(activity),
        }
    }
    fn clear(&mut self) {
        match self {
            Output::Discord(ipc) => ipc.stop(),
            Output::Print => print(&Value::Null),
        }
    }
}

fn print(activity: &Value) {
    let mut out = std::io::stdout().lock();
    // Whoever was reading is gone: nothing left to print for.
    if writeln!(out, "{activity}")
        .and_then(|()| out.flush())
        .is_err()
    {
        std::process::exit(0);
    }
}

fn main() -> ExitCode {
    let options = match cli::parse(std::env::args_os().skip(1)) {
        Ok(Parsed::Run(options)) => options,
        Ok(Parsed::Help) => {
            print!("{}", cli::USAGE);
            return ExitCode::SUCCESS;
        }
        Ok(Parsed::Version) => {
            println!("ow-presence {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Err(problem) => {
            eprintln!("{problem}\n\n{}", cli::USAGE);
            return ExitCode::from(2);
        }
    };
    match run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: Options) -> Result<(), String> {
    let (stop, stopped) = mpsc::channel();
    ctrlc::set_handler(move || {
        let _ = stop.send(());
    })
    .map_err(|e| format!("can't listen for Ctrl-C: {e}"))?;

    let sink = if options.dry_run {
        Output::Print
    } else {
        let config = Config::new(options.app_id, transport::default_paths());
        let ipc = DiscordIpc::new(config, |note| eprintln!("{note}"))
            .map_err(|e| format!("can't start talking to Discord: {e}"))?;
        Output::Discord(ipc)
    };
    let (log, root) = (options.log, options.recall_root);
    let mut runner = Runner::new(
        sink,
        options.level,
        options.images,
        options.verbose,
        Box::new(move || log.clone().or_else(|| locate::find_log(root.as_deref()))),
    );
    let level = match options.level {
        Level::Basic => "basic",
        Level::Live => "live",
    };
    if options.assume_running {
        eprintln!("ow-presence ({level}): taking the game as running");
        runner.begin(None, now_millis());
        follow(&mut runner, None, &stopped);
    } else {
        eprintln!("ow-presence ({level}): waiting for Overwatch; Ctrl-C quits");
        let scanner = Scanner::new().map_err(|e| format!("can't read the process list: {e}"))?;
        follow(&mut runner, Some(scanner), &stopped);
    }
    // Ctrl-C: the card comes down.
    runner.end(now_millis());
    Ok(())
}

/// Until told to stop: looks for the game every three seconds, and while it runs reads its log every second.
fn follow(runner: &mut Runner<Output>, mut scanner: Option<Scanner>, stopped: &Receiver<()>) {
    let mut shown: Option<Game> = None;
    let mut scan_at = Instant::now();
    loop {
        if Instant::now() >= scan_at {
            scan_at = Instant::now() + SCAN;
            if let Some(scanner) = scanner.as_mut() {
                let game = scanner.look();
                if game != shown {
                    if shown.is_some() {
                        eprintln!("Overwatch closed");
                        runner.end(now_millis());
                    }
                    if let Some(game) = game {
                        eprintln!("Overwatch is running (process {})", game.pid);
                        runner.begin(Some(game.started), now_millis());
                    }
                    shown = game;
                }
            }
            runner.find_log();
        }
        let now = now_millis();
        runner.tick(now);
        let mut wait = scan_at.saturating_duration_since(Instant::now());
        if runner.running() {
            wait = wait.min(LOG);
            if let Some(change) = runner.next_change(now) {
                wait = wait.min(Duration::from_millis(change as u64 + 50));
            }
        }
        match stopped.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) => {}
            _ => return,
        }
    }
}
