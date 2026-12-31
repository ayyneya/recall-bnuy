//! One card for the running game (Swift: DiscordPresence): follows the log at Live and keeps the card current.

use crate::card::{activity, Images, Level, PresenceFacts, PresenceTexts};
use crate::event::stamp;
use crate::rules;
use crate::tail::LogTail;
use crate::tracker::PresenceTracker;
use crate::Millis;
use serde_json::Value;
use std::path::PathBuf;

/// Where the card goes: Discord, or the terminal.
pub trait Sink {
    fn show(&mut self, activity: &Value);
    fn clear(&mut self);
}

pub struct Runner<S: Sink> {
    pub sink: S,
    level: Level,
    texts: PresenceTexts,
    images: Images,
    verbose: bool,
    /// Finds the log; asked again until a line of this run has been read.
    locate: Box<dyn Fn() -> Option<PathBuf>>,
    run: Option<Run>,
}

struct Run {
    launched: Millis,
    tracker: PresenceTracker,
    tail: Option<LogTail>,
    shown: Option<Value>,
    told: String,
}

impl<S: Sink> Runner<S> {
    pub fn new(
        sink: S,
        level: Level,
        images: Images,
        verbose: bool,
        locate: Box<dyn Fn() -> Option<PathBuf>>,
    ) -> Self {
        Self {
            sink,
            level,
            // The command line gives the small picture its words (--small-text); without them it has none.
            texts: PresenceTexts {
                badge: String::new(),
                ..PresenceTexts::app(env!("CARGO_PKG_NAME"))
            },
            images,
            verbose,
            locate,
            run: None,
        }
    }

    /// The game is running. `launched` is when it opened; none when that isn't known, which counts from now and takes
    /// every line of the log as this run's.
    pub fn begin(&mut self, launched: Option<Millis>, now: Millis) {
        self.run = Some(Run {
            launched: launched.unwrap_or(now),
            tracker: PresenceTracker::new(launched.map_or(Millis::MIN, |at| at - 5_000)),
            tail: None,
            shown: None,
            told: String::new(),
        });
        // The log is read before the first card, so the right one shows at once.
        self.find_log();
        if self.level == Level::Live && self.run.as_ref().is_some_and(|run| run.tail.is_none()) {
            eprintln!("no Overwatch.log found yet; still looking (or give its path with --log)");
        }
        self.tick(now);
    }

    /// Looks for the log, until one has said something of this run: the folders may be made later, and with several
    /// users or prefixes the game's own is the newest only once it writes. (Recall looks once, as the game opens.)
    pub fn find_log(&mut self) {
        let Some(run) = self.run.as_mut() else { return };
        if self.level == Level::Basic || run.tracker.heard() {
            return;
        }
        let Some(path) = (self.locate)() else { return };
        if run.tail.as_ref().is_some_and(|tail| tail.path() == path) {
            return;
        }
        eprintln!("following {}", path.display());
        run.tail = Some(LogTail::new(path));
        run.tracker = PresenceTracker::new(run.tracker.not_before());
    }

    /// Reads what the log added and shows the card if it changed.
    pub fn tick(&mut self, now: Millis) {
        let Some(run) = self.run.as_mut() else { return };
        for event in run.tail.iter_mut().flat_map(LogTail::poll) {
            if self.verbose {
                let old = event.time().is_some_and(|t| t < run.tracker.not_before());
                eprintln!(
                    "[log] {} {}{}",
                    event.time().map_or_else(|| "-".into(), stamp),
                    event.summary(),
                    if old { " (an earlier run's)" } else { "" }
                );
            }
            run.tracker.apply(&event);
        }
        let facts = PresenceFacts {
            place: run.tracker.state(now),
            voice: run.tracker.group_voice(),
            competitive: None,
        };
        let told = format!(
            "{:?}, group voice {}",
            facts.place,
            facts.voice.as_ref().map_or(0, |v| v.count)
        );
        if self.verbose && self.level == Level::Live && told != run.told {
            eprintln!("[state] {} {told}", stamp(now));
        }
        run.told = told;
        let card = rules::clean(activity(
            &facts,
            self.level,
            run.launched,
            &self.texts,
            &self.images,
        ));
        if run.shown.as_ref() != Some(&card) {
            self.sink.show(&card);
            run.shown = Some(card);
        }
    }

    /// When the card changes with no new line: a team channel held long enough becomes a match.
    pub fn next_change(&self, now: Millis) -> Option<Millis> {
        self.run.as_ref()?.tracker.next_change(now)
    }

    pub fn running(&self) -> bool {
        self.run.is_some()
    }

    /// The game closed, or this program is closing: the card comes down.
    pub fn end(&mut self, now: Millis) {
        let Some(run) = self.run.take() else { return };
        self.sink.clear();
        if let (true, Some(matches)) = (self.verbose, run.tracker.known_matches(now)) {
            eprintln!("[state] matches this run: {matches}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use std::io::Write;

    #[derive(Default)]
    struct Cards(Vec<Option<Value>>);
    impl Sink for Cards {
        fn show(&mut self, activity: &Value) {
            self.0.push(Some(activity.clone()));
        }
        fn clear(&mut self) {
            self.0.push(None);
        }
    }

    /// The whole path but Discord, on a clock of its own: a log not made yet, an earlier run's lines, the ten-second
    /// hold, results, the game closing.
    #[test]
    fn log_to_cards() {
        const OPENED: Millis = 1_792_000_000_000;
        let at = |s: i64| OPENED + s * 1000;
        let dir = std::env::temp_dir().join(format!("owp-run-{}", crate::random_id()));
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("Overwatch.log");
        let add = |lines: &[(i64, &str)]| {
            let mut file = fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(&log)
                .unwrap();
            for (s, message) in lines {
                write!(
                    file,
                    "[1752] [ALW] [VoiceChat] [External(0)] [External()] [{}]: {message}\r\n",
                    stamp(at(*s))
                )
                .unwrap();
            }
        };
        let ready = "#=[VC] Auto-Join Enabled Flags 0000 -> 0005";
        let join = "==[VC] Notified Lobby of Active channel NONE -> TEAM";
        let mate = "#=[VC] MemberAdded 603564719 23f9aaaf 0d4cbeb2@4a95b6d2 22f891df false";
        let over = "#=[VC] Channel Enabled Flags 0005 -> 0007";

        let place = log.clone();
        let mut runner = Runner::new(
            Cards::default(),
            Level::Live,
            Images::default(),
            false,
            Box::new(move || place.exists().then(|| place.clone())),
        );
        let card = |details: &str, start: i64| {
            Some(json!({"type": 0, "details": details, "timestamps": {"start": at(start) / 1000}}))
        };
        runner.begin(Some(at(0)), at(3));
        // An earlier run's log is still there: it says nothing.
        add(&[(-600, ready), (-500, mate), (-500, join)]);
        runner.find_log();
        runner.tick(at(4));
        assert_eq!(runner.sink.0, [card("In a Match", 0)]);
        // The game starts the log over.
        fs::remove_file(&log).unwrap();
        add(&[(26, ready)]);
        runner.find_log();
        runner.tick(at(27));
        assert_eq!(runner.sink.0.last(), Some(&card("In Menus", 0)));
        add(&[(60, mate), (60, join)]);
        runner.tick(at(61));
        assert_eq!(runner.sink.0.len(), 2, "still loading");
        assert_eq!(runner.next_change(at(61)), Some(9_000));
        runner.tick(at(70));
        assert_eq!(runner.sink.0.last(), Some(&card("In a Match", 60)));
        add(&[(500, over)]);
        runner.tick(at(501));
        runner.tick(at(502));
        assert_eq!(runner.sink.0.last(), Some(&card("In Menus", 0)));
        assert_eq!(runner.sink.0.len(), 4, "a card goes only when it changes");
        runner.end(at(600));
        runner.end(at(601));
        assert_eq!(runner.sink.0[4..], [None]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
