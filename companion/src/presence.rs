//! The card for the running game, at every level (Swift: DiscordPresence): follows the log (every level but Basic)
//! and keeps the card current.
//!
//! Swift: a queue of its own, with timers on it, and safe from any thread. Here there is no thread: whoever drives
//! it passes the clock in, calls `tick` to have the log read, and asks `next_change` when to call again with no new
//! line. Only the account signed in to Discord is shared with another thread (`Accounts`), which Discord's
//! connection asks at each READY.

use crate::card::{self, Images, PlayedWith, PresenceFacts, PresenceTexts};
use crate::career::history::{CareerHistory, CareerHistoryStore};
use crate::career::model::CareerCard;
use crate::design::catalog::{CardInputs, Known};
use crate::design::template::DiscordCardDesign;
use crate::event::stamp;
use crate::rules;
use crate::settings::PresenceLevel;
use crate::tail::LogTail;
use crate::time::Calendar;
use crate::tracker::{GroupVoice, PlayedRun, PresenceState, PresenceTracker};
use crate::Millis;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// A game closed this soon without reaching the menus crashed at launch: not a session.
const CRASHED_WITHIN: Millis = 120_000;
/// Asleep longer than this ends the match (Swift: DiscordPresence.slept).
const MATCH_ENDS_ASLEEP: Millis = crate::sleep::MATCH_ENDS_AFTER;

/// Where the card goes: Discord, or the terminal.
pub trait Sink {
    /// Shows the card. `profile`: it shows the profile, so it never goes to another Discord account.
    fn show(&mut self, activity: &Value, profile: bool);
    /// The card comes down while the game goes on (turned off); another may follow.
    fn hide(&mut self);
    /// The game closed, or the program is closing: the card comes down and nothing more is sent.
    fn clear(&mut self);
}

/// Discord itself: a card taken down while the game goes on leaves the connection open; the game closing closes
/// it.
impl Sink for crate::ipc::DiscordIpc {
    fn show(&mut self, activity: &Value, profile: bool) {
        self.set(Some(activity.clone()), profile);
    }
    fn hide(&mut self) {
        self.set(None, false);
    }
    fn clear(&mut self) {
        self.stop();
    }
}

/// The account the profile belongs to and the one signed in to Discord, both scrambled. Shared with the
/// connection's thread, which asks at each READY before it sends anything (Swift: DiscordPresence.owner and
/// holdsBack).
#[derive(Clone, Default)]
pub struct Accounts(Arc<Mutex<Held>>);

#[derive(Default)]
struct Held {
    owner: Option<String>,
    signed_in: Option<String>,
}

impl Accounts {
    /// The account the profile belongs to; none until the first one signs in with a BattleTag set.
    pub fn owner(&self) -> Option<String> {
        self.held().owner.clone()
    }

    pub fn set_owner(&self, owner: Option<&str>) {
        self.held().owner = owner.map(str::to_string);
    }

    /// READY named this account (none when it named nobody): true when it isn't the profile's, and no card with
    /// the profile may go on that connection.
    pub fn holds_back(&self, account: Option<&str>) -> bool {
        let mut held = self.held();
        held.signed_in = account.map(str::to_string);
        held.other()
    }

    /// Another account than the profile's is signed in.
    pub fn other(&self) -> bool {
        self.held().other()
    }

    /// A thread that stopped while holding this leaves it as it was: still good to use.
    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Held {
    fn other(&self) -> bool {
        self.signed_in.is_some() && self.owner.is_some() && self.signed_in != self.owner
    }
}

/// Told what the log and the tracker say, in words.
type Notes = Box<dyn Fn(&str)>;

/// What the game is doing, for whoever shows it (Swift: gameChanged's `live`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Live {
    pub place: PresenceState,
    pub voice: Option<GroupVoice>,
    /// Tonight's matches in this run, the one going on included.
    pub matches: usize,
    pub launched: Millis,
}

/// The log, for the support report (Swift: logReport).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogState {
    NotRunning,
    /// No log where it was looked for (a patch moved it).
    Missing,
    /// There, with how many of this run's lines said something.
    Found {
        events: usize,
    },
}

pub struct Presence<S: Sink> {
    pub sink: S,
    level: PresenceLevel,
    texts: PresenceTexts,
    images: Images,
    /// This computer is a Mac: only there does the Mac badge show.
    mac: bool,
    played_with: Option<PlayedWith<'static>>,
    calendar: Calendar,
    history: Arc<CareerHistoryStore>,
    accounts: Accounts,
    /// Full: the profile, and the BattleTag's name, which stands in on Line 1 while the profile has none.
    career: Option<CareerCard>,
    tag_name: Option<String>,
    /// The player's own card, for Custom (Full's is Default).
    design: DiscordCardDesign,
    /// Told what the log and the tracker say (--verbose): events and states, never names.
    notes: Option<Notes>,
    run: Option<Run>,
    changes: u64,
}

/// One run of the game.
struct Run {
    /// Where the log is, as far as anyone knows; kept at Basic too, for a level chosen later.
    log: Option<PathBuf>,
    /// In whole seconds, as the history file keeps it: a run the program quit during is known again by its start.
    launched: Millis,
    tracker: PresenceTracker,
    tail: Option<LogTail>,
    /// The card as last sent; none while nothing is up.
    shown: Option<Value>,
    told: Option<Live>,
    /// How long this run spent with the computer asleep.
    asleep: Millis,
    /// Turned off while the game runs: no card, but the run is still followed.
    quiet: bool,
    /// What is remembered was erased while the game ran: the run counts from then, with the matches after.
    record_from: Option<(Millis, usize)>,
    /// The next refresh with no new line: a team channel becoming a match, or the card's next turn.
    wake: Option<Millis>,
}

impl<S: Sink> Presence<S> {
    /// Nothing is shown until `begin`. The card's words start with no launcher named (`update_played_with`), the
    /// card as Default, and the player's own days in the computer's zone (`update_calendar`).
    pub fn new(sink: S, level: PresenceLevel, mac: bool, history: Arc<CareerHistoryStore>) -> Self {
        Self {
            sink,
            level,
            texts: PresenceTexts::app(None, mac),
            images: Images::badge(mac),
            mac,
            played_with: None,
            calendar: Calendar::system(),
            history,
            accounts: Accounts::default(),
            career: None,
            tag_name: None,
            design: DiscordCardDesign::standard().clone(),
            notes: None,
            run: None,
            changes: 0,
        }
    }

    /// Has the log's events and the game's states told (--verbose). Never a name: an event is told without its
    /// ids.
    pub fn tell(&mut self, notes: impl Fn(&str) + 'static) {
        self.notes = Some(Box::new(notes));
    }

    /// The profile's account and the one signed in, to share with Discord's connection.
    pub fn accounts(&self) -> &Accounts {
        &self.accounts
    }

    pub fn level(&self) -> PresenceLevel {
        self.level
    }

    pub fn running(&self) -> bool {
        self.run.is_some()
    }

    /// Whether a log is being read: only then is there anything for `tick` to find between changes.
    pub fn reads_log(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.tail.is_some())
    }

    /// What the game is doing; none once closed.
    pub fn live(&self) -> Option<&Live> {
        self.run.as_ref()?.told.as_ref()
    }

    /// The card as last sent; none when none is up (no game, or turned off).
    pub fn shown(&self) -> Option<&Value> {
        self.run.as_ref()?.shown.as_ref()
    }

    /// Goes up each time `live` or `shown` changed: whoever shows them looks again only then.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// The log for the support report: not running, missing, or found with how many lines said something.
    pub fn log_report(&self) -> LogState {
        let Some(run) = &self.run else {
            return LogState::NotRunning;
        };
        match &run.log {
            Some(log) if log.exists() => LogState::Found {
                events: run.tracker.events(),
            },
            _ => LogState::Missing,
        }
    }

    /// Whether the log is still to be found: a level that reads it, and no line of this run read yet. (The folders
    /// may be made after the game opens, and with several users or prefixes the game's own log is the newest only
    /// once it writes.)
    pub fn wants_log(&self) -> bool {
        let unheard = |run: &Run| !run.tracker.heard();
        self.level != PresenceLevel::Normal && self.run.as_ref().is_some_and(unheard)
    }

    /// The game is running. `launched` is when it opened; none when that isn't known, which counts from now and
    /// takes every line of the log as this run's. `log` is where its log is, when it was found.
    pub fn begin(&mut self, log: Option<PathBuf>, launched: Option<Millis>, now: Millis) {
        if self.run.is_some() {
            return;
        }
        self.run = Some(Run {
            log,
            launched: launched.unwrap_or(now).div_euclid(1_000) * 1_000,
            tracker: PresenceTracker::new(launched.map_or(Millis::MIN, |at| at - 5_000)),
            tail: None,
            shown: None,
            told: None,
            asleep: 0,
            quiet: false,
            record_from: None,
            wake: None,
        });
        // The log is read before the first card, so the right one shows at once.
        self.follow_log();
        self.read_log();
        self.refresh(now);
    }

    /// The log is here now (found later than the game, or named anew by the player): another one than before is
    /// followed from its start.
    // Swift: Recall looks once, as the game opens, and knows its own folder. Here the log may turn up later.
    pub fn follow(&mut self, log: Option<&Path>, now: Millis) {
        let Some(run) = self.run.as_mut() else { return };
        if run.log.as_deref() == log {
            return;
        }
        run.log = log.map(Path::to_path_buf);
        if self.level == PresenceLevel::Normal {
            return;
        }
        self.follow_log();
        self.read_log();
        self.refresh(now);
    }

    /// Reads what the log added, and shows the card if that (or the time) changed it.
    pub fn tick(&mut self, now: Millis) {
        let heard = self.read_log();
        let due = |run: &Run| run.wake.is_some_and(|at| now >= at);
        if heard || self.run.as_ref().is_some_and(due) {
            self.refresh(now);
        }
    }

    /// How long until the card changes with no new line (a team channel held long enough becomes a match, the
    /// card's lists take their next turn): `tick` is to be called then. None when only a new line changes it.
    pub fn next_change(&self, now: Millis) -> Option<Millis> {
        let wake = self.run.as_ref()?.wake?;
        Some(wake.saturating_sub(now).max(0))
    }

    /// The game closed, or the program is closing: the card comes down. The run, with the log's matches (none when
    /// not read), for the history; none when there is nothing to keep of it.
    // Swift: hands the run to `sessionEnded`; here it is what `end` gives back. (Swift's `ran: false` is never
    // passed any more: turned off, the run goes on quietly, `update_quiet`.)
    pub fn end(&mut self, now: Millis) -> Option<PlayedRun> {
        let run = self.run.take()?;
        self.changes += 1;
        self.sink.clear();
        let read = run.tail.is_some();
        // A game closed within two minutes without reaching the menus (a crash at launch) isn't a session.
        let crashed = now - run.launched < CRASHED_WITHIN && !(read && run.tracker.reached_menus());
        if crashed {
            return None;
        }
        // Matches are unknown when the log said nothing or was in the group's voice.
        let known = read && run.tracker.heard() && !run.tracker.grouped();
        let before = run.record_from.map_or(0, |(_, matches)| matches);
        let matches = known.then(|| run.tracker.matches(now).saturating_sub(before));
        let start = run
            .record_from
            .map_or(run.launched, |(at, _)| at.max(run.launched));
        Some(PlayedRun {
            start,
            end: now,
            matches: matches.map(|count| i64::try_from(count).unwrap_or(i64::MAX)),
            slept: (run.asleep > 0).then_some(run.asleep),
        })
    }

    /// The computer slept with the game open: not play. Over a minute and a half ends the match; past 4 am,
    /// tonight's count starts over.
    pub fn slept(&mut self, from: Millis, to: Millis, now: Millis) {
        let Some(run) = self.run.as_mut().filter(|_| to > from) else {
            return;
        };
        run.asleep = run.asleep.saturating_add(to - from);
        if to - from > MATCH_ENDS_ASLEEP {
            let night = |time| CareerHistory::night(time, &self.calendar);
            run.tracker.slept(from, night(from) != night(to));
        }
        self.refresh(now);
    }

    /// What is remembered was erased while the game ran: the run counts from then, with the matches after. None
    /// (the erase undone): from its start again.
    pub fn erased(&mut self, at: Option<Millis>) {
        if let Some(run) = self.run.as_mut() {
            run.record_from = at.map(|at| (at, run.tracker.matches(at)));
        }
    }

    /// Discord said who is signed in (`Accounts` has it already): when that isn't the profile's account, every
    /// card from here on is built without the profile, and the one up goes again without it.
    pub fn account_changed(&mut self, now: Millis) {
        if !self.accounts.other() {
            return;
        }
        if let Some(run) = self.run.as_mut() {
            run.shown = None;
        }
        self.refresh(now);
    }

    /// The career profile (Full and Custom); none when there's none to show. The BattleTag's name stands in on
    /// Line 1.
    pub fn update_career(
        &mut self,
        career: Option<CareerCard>,
        tag_name: Option<&str>,
        now: Millis,
    ) {
        self.career = career;
        self.tag_name = tag_name.map(str::to_string);
        self.refresh(now);
    }

    /// The player's own card, for Custom.
    pub fn update_design(&mut self, design: DiscordCardDesign, now: Millis) {
        self.design = design;
        self.refresh(now);
    }

    /// Turned off while the game runs: the card comes down, but the run is still followed, so its hours and
    /// matches go into the history.
    pub fn update_quiet(&mut self, quiet: bool, now: Millis) {
        let Some(run) = self.run.as_mut().filter(|run| run.quiet != quiet) else {
            return;
        };
        run.quiet = quiet;
        run.shown = None;
        self.changes += 1;
        if quiet {
            self.sink.hide();
        } else {
            self.refresh(now);
        }
    }

    pub fn update_level(&mut self, level: PresenceLevel, now: Millis) {
        // Every level but Basic reads the log.
        let changed = (level == PresenceLevel::Normal) != (self.level == PresenceLevel::Normal);
        self.level = level;
        if changed && self.run.is_some() {
            self.follow_log();
            // Read again before anything is shown: the first card is the right one, with no empty one before it.
            self.read_log();
        }
        self.refresh(now);
    }

    /// What the game is played with, as the place its log is in tells: the card's first button and the badge's
    /// words name it.
    // Swift: the words come with the level (update(level:texts:)), and always name Recall.
    pub fn update_played_with(&mut self, played_with: Option<PlayedWith<'static>>, now: Millis) {
        if self.played_with == played_with {
            return;
        }
        self.played_with = played_with;
        self.texts = PresenceTexts::app(played_with.as_ref(), self.mac);
        self.refresh(now);
    }

    /// The player's own days: the zone, and the day a week starts on.
    // Swift: asks the system's calendar for each card. Here the app gives it, and gives it again when the
    // system's zone or the week's first day changed (App::follow_days).
    pub fn update_calendar(&mut self, calendar: Calendar, now: Millis) {
        self.calendar = calendar;
        self.refresh(now);
    }

    /// Only Live and up read the log; Basic shows nothing the game says. The log is followed from its start, with
    /// a tracker that has heard nothing.
    fn follow_log(&mut self) {
        let Some(run) = self.run.as_mut() else { return };
        run.tracker = PresenceTracker::new(run.tracker.not_before());
        run.tail = match &run.log {
            Some(log) if self.level != PresenceLevel::Normal => Some(LogTail::new(log.clone())),
            _ => None,
        };
    }

    /// What the log added goes to the tracker: true when it added something.
    fn read_log(&mut self) -> bool {
        let Some(run) = self.run.as_mut() else {
            return false;
        };
        let Some(tail) = run.tail.as_mut() else {
            return false;
        };
        let events = tail.poll();
        for event in &events {
            if let Some(notes) = &self.notes {
                let old = event.time().is_some_and(|t| t < run.tracker.not_before());
                notes(&format!(
                    "[log] {} {}{}",
                    event.time().map_or_else(|| "-".into(), stamp),
                    event.summary(),
                    if old { " (an earlier run's)" } else { "" }
                ));
            }
            run.tracker.apply(event);
        }
        !events.is_empty()
    }

    /// The card from what is known now, sent if it changed, and when to look again.
    fn refresh(&mut self, now: Millis) {
        let Some(run) = self.run.as_mut() else { return };
        // Read once: the card and what it's tagged with agree, whatever READY says meanwhile.
        let mine = !self.accounts.other();
        let facts = PresenceFacts {
            place: run.tracker.state(now),
            voice: run.tracker.group_voice(),
            competitive: None,
        };
        let matches = run.tracker.tonight(now);
        let same = |told: &Live| {
            told.place == facts.place && told.voice == facts.voice && told.matches == matches
        };
        if !run.told.as_ref().is_some_and(same) {
            if let Some(notes) = self
                .notes
                .as_ref()
                .filter(|_| self.level != PresenceLevel::Normal)
            {
                let voices = facts.voice.as_ref().map_or(0, |voice| voice.count);
                notes(&format!(
                    "[state] {} {:?}, group voice {voices}, matches tonight {matches}",
                    stamp(now),
                    facts.place
                ));
            }
            run.told = Some(Live {
                place: facts.place,
                voice: facts.voice.clone(),
                matches,
                launched: run.launched,
            });
            self.changes += 1;
        }
        let mut wait = run.tracker.next_change(now);
        let designed = matches!(self.level, PresenceLevel::Full | PresenceLevel::Custom);
        let card = if designed {
            let design = match self.level {
                PresenceLevel::Full => DiscordCardDesign::standard(),
                _ => &self.design,
            };
            let history = self.history.current();
            let known = Known::new(CardInputs {
                place: facts.place,
                voice: facts.voice.as_ref(),
                competitive: facts.competitive,
                profile: self.career.as_ref().filter(|_| mine),
                history: &history,
                tag_name: self.tag_name.as_deref().filter(|_| mine),
                launched: run.launched,
                matches: i64::try_from(matches).unwrap_or(i64::MAX),
                slept: run.asleep,
                now,
                texts: &self.texts,
                calendar: &self.calendar,
                mac: self.mac,
                played_with: self.played_with,
            });
            // The card's lists take their next turn: one update then (Discord takes one every few seconds at
            // most).
            if let Some(turn) = design.next_turn(&known) {
                let turn = turn.saturating_sub(now).max(0);
                wait = Some(wait.map_or(turn, |wait| wait.min(turn)));
            }
            design.activity(&known, None)
        } else {
            card::activity(&facts, self.level, run.launched, &self.texts, &self.images)
        };
        let sent = rules::clean(card);
        if !run.quiet && run.shown.as_ref() != Some(&sent) {
            self.sink.show(&sent, designed && mine);
            run.shown = Some(sent);
            self.changes += 1;
        }
        // Swift: the timer is set a twentieth of a second late; here whoever waits adds it.
        run.wake = wait.map(|wait| now.saturating_add(wait));
    }
}

#[cfg(test)]
mod tests;
