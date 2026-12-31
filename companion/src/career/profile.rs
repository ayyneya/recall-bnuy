//! Looks the profile up, at its own pace, and keeps it (Swift: CareerProfile).
//!
//! Looks the profile up when it's time and keeps what it learned in a file of its own (profile/store.rs); changes
//! over time go to the history's file. Only the BattleTag's player id leaves the computer, and only to the OverFast
//! server.
//!
//! Swift: a serial queue with completion handlers. Here one thread of its own does what is asked, in order, and
//! sleeps until there is something to do; what it is told to call, it calls on that thread.

use self::store::{Record, Records};
use super::battletag;
use super::history::{CareerHistory, CareerHistoryStore, ProfileChange};
use super::model::{CareerCard, CareerRank, LastSession, Modes};
use super::overfast::{self, Summary};
use crate::design::template::JsonValue;
use crate::http::{Fetch, Response};
use crate::tracker::PlayedRun;
use crate::Millis;
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use unicode_normalization::UnicodeNormalization;

mod store;
#[cfg(test)]
mod tests;

const SECOND: Millis = 1_000;
const HOUR: Millis = 3_600 * SECOND;
const DAY: Millis = 24 * HOUR;

/// What a look, or what was kept of the last one, says of the profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    None,
    Looking,
    Found(Option<CareerRank>),
    /// Private: it is asked again only after this.
    NotPublic {
        until: Millis,
    },
    /// No player has this BattleTag (a typo, other capitals): OverFast checks again only after this.
    NotFound {
        until: Millis,
    },
    /// Not found by BattleTag, and other players have the name: which one is this computer's is told by a game
    /// played here (overfast::pick). Asked again at the next chance.
    SameName {
        until: Millis,
    },
    InvalidTag,
    /// OverFast didn't answer usefully; the next time the game opens it is asked again.
    Unavailable,
    /// No answer at all (offline, OverFast down): nothing counted as asked.
    Unreachable,
    /// Asked too often just now (every BattleTag together): the next look waits until then.
    Busy {
        until: Millis,
    },
}

/// The time, as the computer's clock tells it (the tests move their own).
pub type Clock = Arc<dyn Fn() -> Millis + Send + Sync>;

/// What an erase takes, kept in memory for its ten seconds to undo: the files are gone at once.
pub struct Erased {
    records: Vec<(&'static str, JsonValue)>,
    history: Arc<CareerHistory>,
}

type Looked = Box<dyn FnOnce(Status, Option<CareerCard>) + Send>;
type Kept = Box<dyn FnOnce(Status, Option<CareerCard>, Option<Millis>) + Send>;
type Done = Box<dyn FnOnce() + Send>;
type Took = Box<dyn FnOnce(Erased) + Send>;

/// What the thread is asked to do.
enum Command {
    LookUp(String, Millis, Looked),
    Kept(String, Kept),
    Ended(PlayedRun),
    Erase(Done),
    EraseKeeping(Took),
    Restore(Erased, Done),
}

pub struct CareerProfile {
    core: Arc<Core>,
    /// Closed when this goes: the thread ends once what was asked before is done.
    commands: Sender<Command>,
}

impl CareerProfile {
    /// The records' file's name in the program's data folder.
    pub const FILE: &'static str = "career-profile.json";
    /// One lookup in this long at most: OverFast's own cache time, so asking sooner learns nothing.
    pub const FRESH: Millis = 600 * SECOND;
    /// The longest a lookup waits, whatever OverFast asks (its not-found wait grows with each miss): ten minutes.
    /// One further off (a clock set back, or an earlier build's long wait) is let go.
    pub const LONGEST_WAIT: Millis = 600 * SECOND;
    /// The hero list is asked for again after this (new heroes come with seasons).
    pub const HEROES_KEPT: Millis = 7 * DAY;

    /// `base` is the OverFast to ask (`overfast::STANDARD`, or the server support set); with none, or one that
    /// isn't a server, nothing is looked up. `path` is the records' file; none keeps them in memory only.
    // Swift: the records are in the app's settings, under a key that is given; here in a file whose path is.
    // Swift: nothing to fail there; here the thread may not be had.
    pub fn new(
        base: Option<&str>,
        path: Option<PathBuf>,
        history: Arc<CareerHistoryStore>,
        fetch: Arc<dyn Fetch>,
    ) -> io::Result<Self> {
        Self::with_clock(base, path, history, fetch, Arc::new(crate::now_millis))
    }

    /// The same by another clock.
    pub fn with_clock(
        base: Option<&str>,
        path: Option<PathBuf>,
        history: Arc<CareerHistoryStore>,
        fetch: Arc<dyn Fetch>,
        clock: Clock,
    ) -> io::Result<Self> {
        let core = Arc::new(Core {
            // Swift: a URL, checked where it was made. Here it is text, so it is checked again: the BattleTag
            // never goes to a server it wouldn't travel safely to.
            base: base.and_then(overfast::server),
            records: Records::new(path),
            history,
            fetch,
            clock,
            catch_up: Mutex::new(None),
            closed: AtomicBool::new(false),
            dropped: AtomicBool::new(false),
        });
        let (commands, inbox) = mpsc::channel();
        let worker = core.clone();
        std::thread::Builder::new()
            .name("career-profile".into())
            .spawn(move || {
                crate::quiet::thread();
                worker.run(inbox)
            })?;
        Ok(Self { core, commands })
    }

    /// What the looks found over time, and the game's runs (history.rs).
    pub fn history(&self) -> &Arc<CareerHistoryStore> {
        &self.core.history
    }

    /// The program's own files are being taken away: nothing more is asked or kept (a look on its way is let go).
    pub fn close(&self) {
        self.core.closed.store(true, Ordering::Relaxed);
        self.core.history.close();
    }

    /// The last answer's HTTP code for the support report, read from what is kept (a lookup can hold the thread).
    pub fn last_code(&self) -> Option<i64> {
        self.core.records.last_code()
    }

    /// What the last look found, and when it asked, without asking again. `done` runs on the profile's thread.
    pub fn kept(
        &self,
        tag: &str,
        done: impl FnOnce(Status, Option<CareerCard>, Option<Millis>) + Send + 'static,
    ) {
        self.tell(Command::Kept(tag.to_string(), Box::new(done)));
    }

    /// Looks the player up if it's time, and tells what the card can show. `done` runs on the profile's thread.
    // Swift: the time is given with each look (now, unless a test says); here it is read from the clock, as the
    // look is asked for.
    pub fn look_up(
        &self,
        tag: &str,
        done: impl FnOnce(Status, Option<CareerCard>) + Send + 'static,
    ) {
        let now = (self.core.clock)();
        self.tell(Command::LookUp(tag.to_string(), now, Box::new(done)));
    }

    /// The last look found the profile behind the last run: when to ask again. Set by the time `done` runs, and
    /// none again as the next look begins.
    pub fn catch_up(&self) -> Option<Millis> {
        *lock(&self.core.catch_up)
    }

    /// A run ended: it goes into the history, and its matches count toward the next session the profile tells.
    pub fn session_ended(&self, run: PlayedRun) {
        // The thread is gone only when something it called stopped it: the run is kept here, rather than lost.
        if let Err(mpsc::SendError(Command::Ended(run))) = self.commands.send(Command::Ended(run)) {
            self.core.add(run);
        }
    }

    /// The same at once (the program quitting while the game runs): both stores are safe to change from any
    /// thread.
    pub fn session_ended_now(&self, run: PlayedRun) {
        self.core.add(run);
    }

    /// Erase. Ranks and all-time records come back with the next look; sessions don't.
    pub fn erase(&self, done: impl FnOnce() + Send + 'static) {
        self.tell(Command::Erase(Box::new(done)));
    }

    /// Erases now and hands back what it took (`done` on the profile's thread).
    pub fn erase_keeping(&self, done: impl FnOnce(Erased) + Send + 'static) {
        self.tell(Command::EraseKeeping(Box::new(done)));
    }

    /// Undo: what the erase took comes back, the history's file too.
    pub fn restore(&self, erased: Erased, done: impl FnOnce() + Send + 'static) {
        self.tell(Command::Restore(erased, Box::new(done)));
    }

    /// The same at once (the program quitting): both stores are safe from any thread.
    pub fn erase_now(&self) {
        self.core.erase_now();
    }

    fn tell(&self, command: Command) {
        let _ = self.commands.send(command);
    }
}

// Swift: the queue lives as long as anything is on it. Here the thread ends with the profile: what was asked
// before is still done, but a look not begun asks nothing.
impl Drop for CareerProfile {
    fn drop(&mut self) {
        self.core.dropped.store(true, Ordering::Relaxed);
    }
}

/// A thread that stopped in the middle of a change leaves what it held as it was: still good to use.
fn lock<T>(held: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the profile and its thread share.
struct Core {
    /// None when support set a server that isn't one: nothing is looked up then.
    base: Option<String>,
    records: Records,
    history: Arc<CareerHistoryStore>,
    fetch: Arc<dyn Fetch>,
    clock: Clock,
    catch_up: Mutex<Option<Millis>>,
    closed: AtomicBool,
    dropped: AtomicBool,
}

impl Core {
    /// The thread: asleep until something is asked, gone when nothing more can be.
    fn run(&self, inbox: Receiver<Command>) {
        let mut pace = Pace::default();
        for command in inbox {
            match command {
                Command::LookUp(tag, now, done) => {
                    let (status, card) = self.look_up(&tag, now, &mut pace);
                    done(status, card);
                    // Told first, then tidied: the next look is ten minutes away at least, so the connection this
                    // one asked over is let go, and the memory its answers took goes back to the system.
                    self.fetch.rest();
                    crate::give_back();
                }
                Command::Kept(tag, done) => {
                    let (status, card, asked) = self.kept(&tag);
                    done(status, card, asked);
                }
                Command::Ended(run) => {
                    self.add(run);
                    // The history was written whole: what that took goes back to the system.
                    crate::give_back();
                }
                Command::Erase(done) => {
                    self.erase_now();
                    done();
                }
                Command::EraseKeeping(done) => done(self.erase_keeping()),
                Command::Restore(erased, done) => {
                    self.restore(erased);
                    done();
                }
            }
        }
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    /// One request; none when there was no answer at all.
    // Why there was none is let go here: the fetcher's words can hold the address, and so the BattleTag.
    fn ask(&self, url: &str) -> Option<Response> {
        self.fetch.get(url, overfast::patience(url)).ok()
    }

    fn kept(&self, tag: &str) -> (Status, Option<CareerCard>, Option<Millis>) {
        let Some(player) = battletag::player_id(tag) else {
            return (Status::InvalidTag, None, None);
        };
        let mine = self
            .records
            .mine()
            .filter(|kept| same(&kept.player, &player));
        let Some(record) = mine.or_else(|| self.records.waiting(&player)) else {
            return (Status::None, None, None);
        };
        let asked = record.asked;
        let hidden = record.not_public || record.not_found;
        if let Some(wait) = record.wait_until.filter(|_| hidden) {
            return (record.waiting(wait), None, asked);
        }
        match record.into_card() {
            Some(card) => (Status::Found(card.rank().cloned()), Some(card), asked),
            None => (Status::None, None, asked),
        }
    }

    fn look_up(&self, tag: &str, now: Millis, pace: &mut Pace) -> (Status, Option<CareerCard>) {
        if self.is_closed() || self.dropped.load(Ordering::Relaxed) {
            return (Status::None, None);
        }
        let Some(player) = battletag::player_id(tag) else {
            return (Status::InvalidTag, None);
        };
        // A server set by support that isn't one (overfast::server): nothing is asked, rather than the public one.
        let Some(base) = self.base.as_deref() else {
            return (Status::Unavailable, None);
        };
        *lock(&self.catch_up) = None;
        let mut look = Look::open(self, base, player, now);
        let end = look.run(pace);
        look.end(end)
    }

    /// A run ended.
    fn add(&self, run: PlayedRun) {
        let now = (self.clock)();
        // A run the program quit during, taken up again from the game's start, counts its matches once.
        let earlier = {
            // Held only for this: a history nobody holds is changed below where it is, without a copy.
            let history = self.history.current();
            let again = history.runs.iter().rev().find(|kept| kept.same_start(&run));
            again.and_then(|kept| kept.matches).unwrap_or(0)
        };
        let matches = run.matches;
        self.history.update(|history| history.ran(run, now));
        let Some(mut record) = self.records.mine() else {
            return;
        };
        let seen = |count: i64| {
            let all = record.matches?.saturating_add(count);
            Some(all.saturating_sub(earlier).max(0))
        };
        record.matches = matches.and_then(seen);
        self.save(&record, true);
    }

    /// Keeps a record: the history's player's in its place, another's among those set aside.
    fn save(&self, record: &Record, mine: bool) {
        if self.is_closed() {
            return;
        }
        if mine {
            self.records.save_mine(record);
        } else {
            self.records.set_aside(|aside| {
                aside.insert(record.player.clone(), record.clone());
            });
        }
    }

    /// `player` takes the kept record's place: that one is set aside.
    fn park(&self, kept: Option<Record>, player: &str) {
        if !self.is_closed() {
            self.records.set_aside(|aside| {
                aside.remove(player);
                if let Some(kept) = kept.filter(|kept| kept.player != player) {
                    aside.insert(kept.player.clone(), kept);
                }
            });
        }
        self.records.forget_other(player);
    }

    fn erase_now(&self) {
        self.records.erase();
        self.history.erase();
    }

    fn erase_keeping(&self) -> Erased {
        let erased = Erased {
            records: self.records.all(),
            history: self.history.current(),
        };
        self.erase_now();
        erased
    }

    fn restore(&self, erased: Erased) {
        if self.is_closed() {
            return;
        }
        self.records.put_back(erased.records);
        let kept = Arc::unwrap_or_clone(erased.history);
        self.history.update(|history| *history = kept);
    }
}

/// OverFast and Blizzard tell BattleTags apart by their capitals too.
fn same(one: &str, other: &str) -> bool {
    one == other
}

/// How often OverFast is asked, whatever the BattleTag: two seconds apart, and six times in ten minutes at most.
#[derive(Default)]
struct Pace {
    asks: Vec<Millis>,
}

impl Pace {
    const APART: Millis = 2 * SECOND;
    const WINDOW: Millis = 600 * SECOND;
    const MOST: usize = 6;

    /// An ask in the last ten minutes (one ahead of now, the clock set back, doesn't count).
    fn recent(asked: Millis, now: Millis) -> bool {
        (0..Self::WINDOW).contains(&now.saturating_sub(asked))
    }

    /// When the next ask may go, when it may not go now.
    fn wait(&self, now: Millis) -> Option<Millis> {
        let mut recent = self.asks.iter().filter(|asked| Self::recent(**asked, now));
        let first = *recent.next()?;
        let (last, count) = recent.fold((first, 1), |(_, count), asked| (*asked, count + 1));
        if now.saturating_sub(last) < Self::APART {
            return Some(last.saturating_add(Self::APART));
        }
        (count >= Self::MOST).then(|| first.saturating_add(Self::WINDOW))
    }

    fn asked(&mut self, now: Millis) {
        self.asks.retain(|asked| Self::recent(*asked, now));
        self.asks.push(now);
    }
}

/// One look, from what was kept to what is told.
struct Look<'a> {
    core: &'a Core,
    base: &'a str,
    player: String,
    now: Millis,
    record: Record,
    /// The record is the one of the player whose profile the history holds. Another one waits apart until found,
    /// and only then takes its place: a typo, or an alt and back, loses nothing.
    mine: bool,
    /// That player's record, while this look is another's.
    kept: Option<Record>,
}

/// How a look ends.
enum End {
    /// The profile, as the card can show it.
    Found,
    /// Anything else, with what the card had (true) or nothing of it.
    Told(Status, bool),
    /// Not asked at all, to keep the pace: nothing was learned to keep.
    Busy(Millis),
}

/// What a summary said of a profile that shows, next to what was kept of it.
struct Seen {
    updated: i64,
    /// The season told, or else the one known: a missing season (or 0) keeps it.
    season: Option<i64>,
    /// Another season: the ranks start over.
    turned: bool,
    ranks: Vec<CareerRank>,
    ranks_before: Vec<CareerRank>,
}

/// What reading the whole profile gave.
#[derive(Default)]
struct Whole {
    /// The last session, for the history.
    change: Option<ProfileChange>,
    /// The totals were taken (and so the ranks that go with them).
    took: bool,
    /// Taken as the new starting point, telling nothing: they looked wrong twice.
    baseline: bool,
}

impl<'a> Look<'a> {
    fn open(core: &'a Core, base: &'a str, player: String, now: Millis) -> Self {
        let (record, kept) = match core.records.mine() {
            Some(kept) if !same(&kept.player, &player) => {
                let waiting = core.records.waiting(&player);
                (waiting.unwrap_or_else(|| Record::new(&player)), Some(kept))
            }
            kept => (kept.unwrap_or_else(|| Record::new(&player)), None),
        };
        Self {
            core,
            base,
            player,
            now,
            mine: kept.is_none(),
            record,
            kept,
        }
    }

    fn run(&mut self, pace: &mut Pace) -> End {
        if let Some(end) = self.rest() {
            return end;
        }
        // One pace for every BattleTag: typing one after another doesn't ask OverFast more often.
        if let Some(until) = pace.wait(self.now) {
            return End::Busy(until);
        }
        pace.asked(self.now);
        let (answer, ambiguous) = self.ask();
        // No answer at all isn't a look: Settings says so, and the next chance asks again.
        let Some(answer) = answer else {
            return End::Told(Status::Unreachable, true);
        };
        let record = &mut self.record;
        record.code = Some(i64::from(answer.status));
        record.asked = Some(self.now);
        record.wait_until = None;
        record.not_public = false;
        record.not_found = false;
        record.same_name = false;
        match answer.status {
            200 => self.read(&answer),
            404 => self.missing(&answer, ambiguous),
            429 | 503 => self.held_off(&answer),
            _ => End::Told(Status::Unavailable, true),
        }
    }

    /// Nothing is asked: a wait is still on, or the last answer still fresh.
    fn rest(&mut self) -> Option<End> {
        let (now, record) = (self.now, &self.record);
        let hidden = record.not_public || record.not_found;
        let near =
            |wait: &Millis| now < *wait && wait.saturating_sub(now) <= CareerProfile::LONGEST_WAIT;
        if let Some(wait) = record.wait_until.filter(near) {
            return Some(End::Told(record.waiting(wait), !hidden));
        }
        let lately =
            |asked: Millis| now >= asked && now.saturating_sub(asked) < CareerProfile::FRESH;
        if hidden || !record.asked.is_some_and(lately) {
            return None;
        }
        if !record.seen {
            return Some(End::Told(Status::Unavailable, true));
        }
        self.take_over();
        Some(End::Found)
    }

    /// The player's summary, and whether others have the name with none to pick.
    fn ask(&mut self) -> (Option<Response>, bool) {
        let mut answer = self.summary_of(self.record.address());
        // The id kept no longer finds anyone: the BattleTag is asked, and the name searched again below.
        if self.record.blizzard_id.is_some() && self.is_missing(&answer) {
            self.record.blizzard_id = None;
            answer = self.summary_of(&self.player);
        }
        if self.record.blizzard_id.is_some() || !self.is_missing(&answer) {
            return (answer, false);
        }
        // Not found by BattleTag: usually another player has the same name, and OverFast can't tell them apart
        // (Blizzard's search gives no numbers). Everyone with the name is listed, and the one whose profile changed
        // when the game ran on this computer is asked by Blizzard's id; that id is kept, so it happens once.
        let name = self.player.split('-').next().unwrap_or_default();
        let listed = self.core.ask(&overfast::search_url(self.base, name));
        let Some(listed) = listed.filter(|listed| listed.status == 200) else {
            return (answer, false);
        };
        let found = overfast::players(&listed.body);
        let history = self.core.history.current();
        let runs = history.runs.iter().map(|run| (run.start, run.end));
        let Some(id) = overfast::pick(&found, name, runs, self.now) else {
            let named = found.iter().any(|player| same_name(&player.name, name));
            return (answer, named);
        };
        if let Some(by_id) = self.summary_of(id).filter(|by_id| by_id.status == 200) {
            self.record.blizzard_id = Some(id.to_string());
            answer = Some(by_id);
        }
        (answer, false)
    }

    fn summary_of(&self, address: &str) -> Option<Response> {
        self.core.ask(&overfast::summary_url(self.base, address))
    }

    /// OverFast's own "not found" (not a proxy's 404).
    fn is_missing(&self, answer: &Option<Response>) -> bool {
        let missing = |answer: &Response| {
            answer.status == 404 && overfast::not_found(&answer.body, self.now).is_some()
        };
        answer.as_ref().is_some_and(missing)
    }

    /// The summary came.
    fn read(&mut self, answer: &Response) -> End {
        let Some(summary) = overfast::summary(&answer.body) else {
            return End::Told(Status::Unavailable, true);
        };
        let now = self.now;
        // No update time: the profile is private. Nothing of it shows; asked again after OverFast's cache time.
        let Some(updated) = summary.updated else {
            let until = now.saturating_add(CareerProfile::FRESH);
            self.record.not_public = true;
            self.record.wait_until = Some(until);
            return End::Told(Status::NotPublic { until }, false);
        };
        // A profile changed after tomorrow can't be (milliseconds, or a clock far off): not taken.
        if updated.saturating_mul(SECOND) >= now.saturating_add(DAY) {
            return End::Told(Status::Unavailable, true);
        }
        self.take_over();
        let mut seen = self.seen(updated, summary);
        // The hero list (names, portraits, roles), from the first look on: every hero picture needs it.
        if self.record.heroes.is_empty() || self.heroes_older_than(CareerProfile::HEROES_KEPT) {
            self.list_heroes();
        }
        // The ranks are taken with the totals they go with, so a session's moves aren't lost when the whole
        // profile can't be read this time.
        let unchanged = Some(updated) == self.record.updated || self.record.modes.is_empty();
        let whole = self.whole(&seen);
        let fresh = unchanged || whole.took;
        if fresh {
            self.record.ranks = std::mem::take(&mut seen.ranks);
            self.record.season = seen.season;
        }
        if let Some(due) = self.behind(updated, answer) {
            *lock(&self.core.catch_up) = Some(due);
        }
        self.count(&seen, whole, fresh);
        End::Found
    }

    /// Who the summary says the player is, and its ranks and season next to the ones kept.
    fn seen(&mut self, updated: i64, summary: Summary) -> Seen {
        let record = &mut self.record;
        record.seen = true;
        if summary.identity.is_some() {
            record.identity = summary.identity;
        }
        let (told, known) = (summary.season, record.season);
        Seen {
            updated,
            season: told.or(known),
            turned: told.is_some() && known.is_some() && told != known,
            ranks: summary.ranks,
            ranks_before: record.ranks.clone(),
        }
    }

    fn heroes_older_than(&self, age: Millis) -> bool {
        let listed = self.record.heroes_at;
        listed.is_none_or(|listed| self.now.saturating_sub(listed) > age)
    }

    /// OverFast's hero list, when it comes.
    fn list_heroes(&mut self) {
        let answer = self.core.ask(&overfast::heroes_url(self.base));
        let answer = answer.filter(|answer| answer.status == 200);
        if let Some(heroes) = answer.and_then(|answer| overfast::heroes(&answer.body)) {
            self.record.heroes = heroes;
            self.record.heroes_at = Some(self.now);
        }
    }

    /// The profile changed: the whole of it is read, and the change is the last session. One that looks wrong is
    /// held back once; the same again becomes the new baseline, telling nothing.
    fn whole(&mut self, seen: &Seen) -> Whole {
        if Some(seen.updated) == self.record.updated {
            return Whole::default();
        }
        let url = overfast::profile_url(self.base, self.record.address());
        let answer = self.core.ask(&url).filter(|answer| answer.status == 200);
        let Some(modes) = answer.and_then(|answer| overfast::profile(&answer.body)) else {
            return Whole::default();
        };
        let known = !self.record.modes.is_empty();
        let doubtful = known && overfast::doubtful(&self.record.modes, &modes, seen.turned);
        if doubtful && !self.record.doubted {
            self.record.doubted = true;
            return Whole::default();
        }
        let told = known && !doubtful;
        let change = told.then(|| self.change(seen, &modes)).flatten();
        let record = &mut self.record;
        for (key, value) in modes.values().flat_map(|mode| &mode.bests) {
            let bests = record.bests.get_or_insert_with(BTreeMap::new);
            let ever = bests.entry(key.clone()).or_insert(0);
            *ever = (*ever).max(*value);
        }
        // A hero OverFast's list doesn't have yet (new, or moved role): the list is asked again, once a day at
        // most.
        let listed = |hero: &String| record.heroes.contains_key(hero);
        let unknown = modes.values().any(|mode| !mode.heroes.keys().all(listed));
        record.modes = modes;
        record.updated = Some(seen.updated);
        record.matches = Some(0);
        record.doubted = false;
        if (unknown || seen.turned) && self.heroes_older_than(DAY) {
            self.list_heroes();
        }
        Whole {
            change,
            took: true,
            baseline: doubtful,
        }
    }

    /// The last session, between the totals kept and these, and the change the history keeps of it.
    fn change(&mut self, seen: &Seen, modes: &Modes) -> Option<ProfileChange> {
        let record = &mut self.record;
        let (before, after) = (&seen.ranks_before, &seen.ranks);
        let mut last = LastSession::between(
            &record.modes,
            modes,
            &record.heroes,
            record.matches,
            seen.turned,
            record.bests.as_ref(),
        )?;
        if !seen.turned {
            last.ranks(before, after);
        }
        record.last = Some(last.clone());
        // Kept with the profile's own time (when the game closed), not the look's.
        let at = seen.updated.saturating_mul(SECOND).min(self.now);
        let mut change = ProfileChange::new(at, seen.season, last, &record.modes, modes);
        change.since = self.core.history.current().looked;
        if !seen.turned {
            let moves = CareerRank::moves(before, after);
            let ranked = after.iter().filter_map(|new| {
                let old = before.iter().find(|old| old.role == new.role)?;
                Some((new.role.raw().to_string(), vec![old.kept(), new.kept()]))
            });
            change.ranked = Some(ranked.collect());
            let moved = change.session.rank.as_ref().map(|rank| rank.role.raw());
            change.rank_steps = moved.and_then(|role| moves.get(role).copied());
            change.rank_moves = Some(moves);
        }
        Some(change)
    }

    /// The game closed after the profile's last change: OverFast hasn't caught up (it keeps its copy for half an
    /// hour). When its copy is due.
    fn behind(&self, updated: i64, answer: &Response) -> Option<Millis> {
        let ended = self.core.history.current().runs.last()?.end;
        let before = updated.saturating_mul(SECOND) < ended.saturating_sub(60 * SECOND);
        if !before || self.now.saturating_sub(ended) >= 3 * HOUR {
            return None;
        }
        let age = answer.header("age").and_then(|age| age.parse::<f64>().ok());
        let age = age.unwrap_or(0.0);
        let wait = if age < 1800.0 {
            1800.0 - age + 30.0
        } else {
            120.0
        };
        Some(self.now.saturating_add((wait * 1000.0).round() as Millis))
    }

    /// Hours are counted at every look, each gain in the role its hero has now; milestones come from that count,
    /// which a season never takes back. The look goes into the history with its change.
    fn count(&self, seen: &Seen, whole: Whole, fresh: bool) {
        let (record, now) = (&self.record, self.now);
        let mut change = whole.change;
        self.core.history.update(|history| {
            let hours = history.hours.as_ref().filter(|_| change.is_some());
            let before = hours.map(|hours| hours.heroes.clone());
            let role = |hero: &str| record.heroes.get(hero)?.role;
            let turned = seen.turned && whole.took;
            history.count(&record.modes, now, turned, whole.baseline, role);
            let hours = history.hours.as_ref();
            if let (Some(change), Some(before), Some(hours)) = (change.as_mut(), before, hours) {
                change.milestone = ProfileChange::milestone(&before, &hours.heroes);
            }
            history.player = Some(self.player.clone());
            history.looked(now, seen.season, &record.ranks, change, fresh, now);
        });
    }

    /// OverFast doesn't know the player.
    fn missing(&mut self, answer: &Response, ambiguous: bool) -> End {
        let now = self.now;
        // Only OverFast's own "not found" says anything about the player.
        let Some(wait) = overfast::not_found(&answer.body, now) else {
            return End::Told(Status::Unavailable, true);
        };
        // Players with the name but none to pick yet: asked again at the next chance (after the next session the
        // right one's profile has changed), not after OverFast's hours.
        let until = if ambiguous {
            now.saturating_add(CareerProfile::FRESH)
        } else {
            wait.min(now.saturating_add(CareerProfile::LONGEST_WAIT))
        };
        self.record.wait_until = Some(until);
        // A player found before (Blizzard's page failing for a while): the card keeps what it had.
        if self.record.seen {
            return End::Told(Status::Unavailable, true);
        }
        self.record.not_found = true;
        self.record.same_name = ambiguous;
        // The game closed here just now and OverFast's copy may be behind: one more look once it has caught up.
        let history = self.core.history.current();
        let lately = |run: &PlayedRun| now.saturating_sub(run.end) < 3 * HOUR;
        if ambiguous && history.runs.last().is_some_and(lately) {
            *lock(&self.core.catch_up) = Some(now.saturating_add(1830 * SECOND));
        }
        End::Told(self.record.waiting(until), false)
    }

    /// Too many asks (OverFast's or Blizzard's): its Retry-After (a minute to ten), and nothing before.
    fn held_off(&mut self, answer: &Response) -> End {
        let after = answer.header("retry-after");
        let after = after.and_then(|after| after.parse::<f64>().ok());
        let wait = after
            .filter(|after| after.is_finite())
            .map_or(CareerProfile::FRESH, |after| {
                ((after * 1000.0).round() as Millis).clamp(60 * SECOND, CareerProfile::LONGEST_WAIT)
            });
        self.record.wait_until = Some(self.now.saturating_add(wait));
        End::Told(Status::Unavailable, true)
    }

    /// Found: this player's record and history part take the place of the one kept.
    fn take_over(&mut self) {
        let (history, player) = (&self.core.history, self.player.as_str());
        if self.mine {
            // The records were cleared but the history kept: its player's part is set aside.
            if history.current().player.as_deref() != Some(player) {
                history.update(|history| history.switch_player(None, player));
            }
            return;
        }
        let kept = self.kept.take();
        let old = kept.as_ref().map(|kept| kept.player.as_str());
        history.update(|history| history.switch_player(old, player));
        self.core.park(kept, player);
        self.mine = true;
    }

    /// What was learned is kept before it is told.
    fn end(self, end: End) -> (Status, Option<CareerCard>) {
        if !matches!(end, End::Busy(_)) {
            self.core.save(&self.record, self.mine);
        }
        match end {
            End::Found => {
                let card = self.record.into_card();
                let rank = card.as_ref().and_then(|card| card.rank().cloned());
                (Status::Found(rank), card)
            }
            End::Told(status, true) => (status, self.record.into_card()),
            End::Told(status, false) => (status, None),
            End::Busy(until) => (Status::Busy { until }, self.record.into_card()),
        }
    }
}

/// Swift: caseInsensitiveCompare. Here: the same letters whatever their case, composed or not, as `overfast::pick`
/// tells names apart.
fn same_name(one: &str, other: &str) -> bool {
    fn folded(name: &str) -> impl Iterator<Item = char> + '_ {
        name.nfd().flat_map(char::to_lowercase)
    }
    folded(one).eq(folded(other))
}
