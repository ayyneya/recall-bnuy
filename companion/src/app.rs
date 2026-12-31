//! Keeps the card, the profile and its history, and the settings in step (Swift: DiscordFeature, without its
//! window): the one place that knows them all.
//!
//! Swift: Recall's main thread, told by macOS when the game opens and closes, with queues and timers around it.
//! Here one loop on one thread (`App::run`). While no game runs it wakes every three seconds to look for one, and
//! for a change of the settings file, and does nothing else. While the game runs it reads the log once a second,
//! looks whether the game is still there, and wakes for the card's next change. What the profile's thread and
//! Discord's connection have to say comes in over one channel, which wakes the loop; so do the commands of whatever
//! drives the app (`Remote`).
//!
//! Not ported: everything about the window (the studio, the Escape key, previews), the mainland-China block (Recall
//! knows its region; this doesn't), Recall's own look at its game's processes, and Uninstall to the Trash
//! (`forget_everything` removes this program's own files instead).

pub mod cards;
pub mod lock;

use self::cards::{Added, Removed};
use self::lock::Instance;
use crate::card::PlayedWith;
use crate::career::battletag;
use crate::career::history::{CareerHistory, CareerHistoryStore};
use crate::career::model::{CareerCard, Heroes};
use crate::career::overfast;
use crate::career::profile::{CareerProfile, Erased, Status};
use crate::design::template::{DiscordCardShelf, LineOne};
use crate::http::Fetch;
use crate::ipc::{Config, DiscordIpc};
use crate::locate::{self, Candidate, Hints, Roots};
use crate::paths::{self, AppPaths, Os};
use crate::presence::{Live, LogState, Presence, Sink};
use crate::process::{Game, Scanner};
use crate::settings::{self, PresenceLevel, Settings, Trouble, STANDARD_APPLICATION_ID};
use crate::sleep::SleepWatch;
use crate::time::Calendar;
use crate::words::text;
use crate::{now_millis, transport, Millis};
use jiff::civil::Weekday;
use jiff::tz::TimeZone;
use serde_json::{json, Value};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often the game is looked for, and the settings file and the system's days for a change.
pub const SCAN: Duration = Duration::from_secs(3);
/// How often the running game's log is read, and the game itself looked at: is it still there.
pub const LOG: Duration = Duration::from_secs(1);
/// The card's timers are set a twentieth of a second late (Swift: DiscordPresence.refresh).
const LATE: Duration = Duration::from_millis(50);
/// By then Blizzard has usually updated the profile. OverFast serves its copy up to half an hour, so a look that
/// finds it behind asks again when it's due (CareerProfile::catch_up).
pub const AFTER_QUIT_DELAY: Millis = 12 * 60 * 1_000;
/// A look that finds the profile behind the game that closed asks again this often at most.
const MOST_CATCH_UPS: u8 = 2;
/// What an erase took can be put back for this long.
pub const UNDO: Millis = 10_000;
/// The settings' key a command line sets to have a running instance erase what is remembered (the time it asked).
/// The instance takes the key out again once it has seen it, and erases only for a request made since it started
/// and later than the last one it saw: a settings file put back as it once was asks nothing.
// Swift: the window's Erase button is in the app itself. Here the command line is another process, and the
// settings file is the one thing both read.
pub const ERASE_ASKED: &str = "eraseAsked";
/// While the log isn't found, it is looked for at every look for the game this many times, then at every tenth.
const EAGER_LOOKS: u32 = 40;

/// Told what happens, in words for whoever runs the program. Never a name, the BattleTag, or what a card shows.
pub type Notes = Arc<dyn Fn(&str) + Send + Sync>;

/// Given each card as it would be sent; none when the card came down.
pub type Print = Box<dyn FnMut(Option<&Value>)>;

/// Where the card goes.
pub enum Output {
    /// The Discord app on this computer.
    Discord,
    /// A function of the caller's instead (--dry-run), given each card as it would be sent; none when the card
    /// came down.
    Cards(Print),
}

/// What the app is started with. `level` and `log` are for this run only, and are not saved.
pub struct Setup {
    pub paths: AppPaths,
    pub output: Output,
    pub level: Option<PresenceLevel>,
    pub log: Option<PathBuf>,
    /// For the tests: the game counts as running, opened at an unknown time.
    pub assume_running: bool,
    /// Also tell the log's events, the game's states and the profile's looks.
    pub verbose: bool,
    pub notes: Notes,
}

/// What whoever drives the app can ask of it (the command line now, a window later).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    SetLevel(PresenceLevel),
    /// The power button: off, nothing runs.
    SetPower(bool),
    /// "Name#1234", kept and looked up; empty takes the profile off the card.
    SetBattleTag(String),
    /// By id or name.
    ChooseCard(String),
    /// From a share code.
    AddCard(String),
    RemoveCard(String),
    LookUpAgain,
    /// Sessions and history go; the profile comes back with the next look.
    Erase,
    /// What the last erase took comes back, within its ten seconds.
    Undo,
    /// The sessions as a spreadsheet: there, or in Downloads.
    Export(Option<PathBuf>),
    /// The support report.
    Report,
    Quit,
}

/// How a command ended, for those that have something to say.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    CardInUse(String),
    CardAdded(String),
    /// A newer version made the code.
    NewerCode,
    NoSuchCode,
    CardRemoved {
        now_using: Option<String>,
    },
    OnlyCard,
    NoSuchCard,
    Exported(PathBuf),
    NotExported,
    NothingToUndo,
    Report(Value),
}

/// The last command's outcome; `number` goes up with each, so the same outcome twice is still news.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub number: u64,
    pub outcome: Outcome,
}

/// What of the profile shows (Swift: DiscordStudio.ProfileState).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProfileShown {
    #[default]
    None,
    /// Private.
    Hidden,
    /// No player has the BattleTag.
    Missing,
    /// Others have the name, and none is known to be this player yet.
    SameName,
    Shown,
}

/// The profile, as far as a window has to tell it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileState {
    pub battle_tag_set: bool,
    pub shown: ProfileShown,
    pub looking_up: bool,
    /// When OverFast was last asked.
    pub looked_up: Option<Millis>,
    /// A look before this learns nothing (private, not found, asked too often).
    pub look_again_at: Option<Millis>,
    /// The look made a while after the game closes, while that's to come.
    pub next_look: Option<Millis>,
    /// The last look got no answer, and nothing was kept to show.
    pub offline: bool,
    /// Held back for asking too often.
    pub busy: bool,
    /// Discord is signed in as another account than the one the BattleTag was entered with: no profile on its
    /// card.
    pub other_account: bool,
}

/// Everything a window shows, at one moment. Given to `run`'s callback each time it changed.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub level: PresenceLevel,
    pub power: bool,
    /// The game is running.
    pub game: bool,
    /// Where its log was found (or will be), with what the place says of how the game is played.
    pub log: Option<Candidate>,
    /// The place, the group's voice and tonight's matches; none while no game is followed.
    pub live: Option<Live>,
    /// The card as last sent; none while none is up.
    pub card: Option<Value>,
    pub profile: ProfileState,
    /// Discord has answered, and took the last card.
    pub connected: bool,
    pub accepted: bool,
    pub answer: Option<Answer>,
}

/// Why the app couldn't start.
#[derive(Debug)]
pub enum Problem {
    /// Another instance is running with the same folders.
    AlreadyRunning,
    Other(String),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::AlreadyRunning => write!(f, "{} is already running", crate::APP_NAME),
            Problem::Other(why) => f.write_str(why),
        }
    }
}

/// Sends the app its commands, from any thread; each one wakes the loop.
#[derive(Clone)]
pub struct Remote(Sender<Event>);

impl Remote {
    /// False when the app is gone.
    pub fn send(&self, command: Command) -> bool {
        self.0.send(Event::Command(command)).is_ok()
    }
}

/// What wakes the loop.
enum Event {
    Command(Command),
    /// A look's answer, from the profile's thread: for this BattleTag, asked after this many erases.
    Looked {
        tag: String,
        erases: u64,
        status: Status,
        card: Option<CareerCard>,
        catch_up: Option<Millis>,
    },
    /// What the profile's records hold now, without asking.
    Kept {
        tag: String,
        status: Status,
        card: Option<CareerCard>,
        asked: Option<Millis>,
    },
    /// An erase is done: what it took.
    Erased(Erased),
    Restored,
    /// Discord named the account signed in (scrambled), at READY.
    SignedIn(Option<String>),
    /// Discord's connection said something: whether it is there, or took the card, may have changed.
    Discord,
}

/// Discord, or the caller's function.
enum Out {
    Discord(DiscordIpc),
    Cards(Print),
}

impl Sink for Out {
    fn show(&mut self, activity: &Value, profile: bool) {
        match self {
            Out::Discord(ipc) => ipc.show(activity, profile),
            Out::Cards(print) => print(Some(activity)),
        }
    }
    fn hide(&mut self) {
        match self {
            Out::Discord(ipc) => ipc.hide(),
            Out::Cards(print) => print(None),
        }
    }
    fn clear(&mut self) {
        match self {
            Out::Discord(ipc) => ipc.clear(),
            Out::Cards(print) => print(None),
        }
    }
}

impl Out {
    /// Whether Discord has answered, and whether it took the last card.
    fn connection(&self) -> (bool, bool) {
        match self {
            Out::Discord(ipc) => (ipc.connected(), ipc.accepted()),
            Out::Cards(_) => (false, false),
        }
    }
    fn last_answer(&self) -> Option<String> {
        match self {
            Out::Discord(ipc) => ipc.last_answer(),
            Out::Cards(_) => None,
        }
    }
}

/// How the game is looked for.
pub enum Watch {
    /// The system's processes.
    Scanner(Box<Scanner>),
    /// Taken as running (the tests).
    Assumed(Game),
    /// Not looked for: whoever drives the app tells it (the tests).
    Told,
    /// Whatever this says is running, asked at each look (the tests).
    Asked(Box<dyn FnMut() -> Option<Game>>),
}

/// Asked for the system's own days: its time zone, and the day its weeks start on.
pub type Days = Box<dyn Fn() -> (TimeZone, Weekday)>;

/// The parts the tests give their own of.
pub struct Parts {
    pub roots: Roots<'static>,
    pub fetch: Arc<dyn Fetch>,
    pub watch: Watch,
    pub days: Days,
}

impl Parts {
    /// The computer's own: its folders, its processes, and the network (when built with it).
    pub fn system(assume_running: bool) -> Result<Self, Problem> {
        let watch = if assume_running {
            Watch::Assumed(Game {
                pid: 0,
                started: now_millis(),
            })
        } else {
            let unreadable =
                |error| Problem::Other(format!("can't read the process list: {error}"));
            Watch::Scanner(Box::new(Scanner::new().map_err(unreadable)?))
        };
        Ok(Self {
            roots: Roots::system(),
            fetch: network(),
            watch,
            days: Box::new(|| (TimeZone::system(), crate::time::system_first_weekday())),
        })
    }
}

/// The one outside call's way out: https, made the first time something is asked.
#[cfg(feature = "net")]
fn network() -> Arc<dyn Fetch> {
    use crate::http::{FetchError, Https, Response};
    use std::sync::OnceLock;
    struct Lazy(OnceLock<Https>);
    impl Fetch for Lazy {
        fn get(&self, url: &str, timeout: Duration) -> Result<Response, FetchError> {
            self.0.get_or_init(Https::new).get(url, timeout)
        }
    }
    Arc::new(Lazy(OnceLock::new()))
}

/// Built without the network: nothing is ever asked, and the profile is what was kept, if anything was.
#[cfg(not(feature = "net"))]
fn network() -> Arc<dyn Fetch> {
    use crate::http::{FetchError, Response};
    Arc::new(|_: &str, _: Duration| -> Result<Response, FetchError> {
        Err(FetchError::NoAnswer("built without the network".into()))
    })
}

pub struct App {
    settings: Settings,
    /// For this run only (the command line's --level and --log).
    level_now: Option<PresenceLevel>,
    log_now: Option<PathBuf>,
    history: Arc<CareerHistoryStore>,
    career: Arc<CareerProfile>,
    presence: Presence<Out>,
    watch: Watch,
    roots: Roots<'static>,
    days: Days,
    sleep: SleepWatch,
    events: Sender<Event>,
    inbox: Receiver<Event>,
    notes: Notes,
    verbose: bool,
    _instance: Instance,

    // What the settings said when last read: a change is told from these.
    level: PresenceLevel,
    /// The level in the file itself, which `level` isn't while this run was started with another.
    level_kept: PresenceLevel,
    power: bool,
    tag: String,
    shelf: DiscordCardShelf,
    log_path: Option<PathBuf>,
    /// The days the card was last given: the system's zone, and the week's first day (the settings' own, or the
    /// system's).
    zone: TimeZone,
    first_weekday: Weekday,
    /// When this instance started, and the latest request to erase it has seen (ERASE_ASKED).
    started: Millis,
    erase_seen: Option<Millis>,
    /// What the connection to Discord scrambles the account's id with: the settings' own, as read at the start.
    salt: Option<String>,
    /// The settings file's trouble that was last said, so that it is said once.
    trouble_told: Option<Trouble>,

    /// The game the card was started for.
    game: Option<Game>,
    /// Where its log was looked for last, and how many times.
    found: Option<Candidate>,
    looks: u32,

    // The profile, as Settings would show it (Swift: DiscordStudio's own).
    profile: Option<CareerCard>,
    profile_state: ProfileState,
    /// The look a while after the game closed, when it is due.
    after_quit: Option<Millis>,
    catch_ups: u8,
    /// Erases so far: a look that started before one is let go when it comes back.
    erases: u64,
    /// Erases handed to the profile's thread and not done yet: a look can hold it for seconds.
    erases_waiting: u32,
    /// What the last erase took, and when: kept in memory for its ten seconds to undo.
    erased_copy: Option<(Erased, Millis)>,

    // What was last told.
    dirty: bool,
    seen_changes: u64,
    seen_connection: (bool, bool),
    told: Option<State>,
    answer: Option<Answer>,
    quit: bool,
}

impl App {
    /// The app on this computer: its files in `setup.paths`, the system's processes, Discord's own socket.
    pub fn new(setup: Setup) -> Result<Self, Problem> {
        let parts = Parts::system(setup.assume_running)?;
        Self::with(setup, parts)
    }

    pub fn with(setup: Setup, parts: Parts) -> Result<Self, Problem> {
        let other = |what: &str, error: io::Error| Problem::Other(format!("{what}: {error}"));
        // Before the lock is taken: whoever finds this instance running asks it later than this.
        let started = now_millis();
        let instance = Instance::take(&setup.paths.data)
            .map_err(|error| other("can't use the data folder", error))?
            .ok_or(Problem::AlreadyRunning)?;
        let mut settings = Settings::load(setup.paths.settings_file());
        if let Some(trouble) = settings.trouble() {
            (setup.notes)(trouble.said());
        }
        let level = setup.level.unwrap_or(settings.level());
        let (events, inbox) = mpsc::channel();
        let os = parts.roots.os;
        let history = Arc::new(CareerHistoryStore::new(Some(setup.paths.history_file())));
        let career = CareerProfile::new(
            server(&settings),
            Some(setup.paths.profile_file()),
            history.clone(),
            parts.fetch,
        )
        .map_err(|error| other("can't start the profile's thread", error))?;
        let mut salt = None;
        let out = match setup.output {
            Output::Cards(print) => Out::Cards(print),
            Output::Discord => {
                let mut config = Config::new(
                    settings.application_id().into_owned(),
                    transport::default_paths(),
                );
                config.salt = settings.account_salt();
                salt = Some(config.salt.clone());
                let (notes, woken) = (setup.notes.clone(), events.clone());
                let ipc = DiscordIpc::new(config, move |note| {
                    notes(note);
                    let _ = woken.send(Event::Discord);
                })
                .map_err(|error| other("can't start talking to Discord", error))?;
                Out::Discord(ipc)
            }
        };
        let mut presence = Presence::new(out, level, os == Os::Mac, history.clone());
        // The profile belongs to the Discord account signed in when the BattleTag was entered; another account
        // gets no profile.
        presence.accounts().set_owner(settings.discord_account());
        if let Out::Discord(ipc) = &presence.sink {
            let (accounts, told) = (presence.accounts().clone(), events.clone());
            // Swift: `signedIn` and `holdsBack` are two calls at READY. Here the one that answers also tells, once
            // the account is known to the presence: the loop never hears of an account before the card can.
            ipc.hold_back(move |account| {
                let other = accounts.holds_back(account);
                let _ = told.send(Event::SignedIn(account.map(str::to_string)));
                other
            });
        }
        if setup.verbose {
            let notes = setup.notes.clone();
            presence.tell(move |note| notes(note));
        }
        let shelf = cards::read(&settings);
        let now = now_millis();
        presence.update_design(shelf.in_use().clone(), now);
        let (zone, system_day) = (parts.days)();
        let first_weekday = settings.named_first_weekday().unwrap_or(system_day);
        presence.update_calendar(Calendar::new(zone.clone(), first_weekday), now);
        // The salt, made the first time Discord is talked to, is kept at once.
        let _ = settings.save();
        let profile_state = ProfileState {
            battle_tag_set: !settings.battle_tag().is_empty(),
            ..ProfileState::default()
        };
        let mut app = Self {
            level_now: setup.level,
            log_now: setup.log,
            history,
            career: Arc::new(career),
            presence,
            watch: parts.watch,
            roots: parts.roots,
            days: parts.days,
            sleep: SleepWatch::new(),
            events,
            inbox,
            notes: setup.notes,
            verbose: setup.verbose,
            _instance: instance,
            level,
            level_kept: settings.level(),
            power: settings.power(),
            tag: settings.battle_tag().to_string(),
            shelf,
            log_path: settings.log_path(),
            zone,
            first_weekday,
            started,
            erase_seen: None,
            salt,
            trouble_told: settings.trouble(),
            game: None,
            found: None,
            looks: 0,
            profile: None,
            profile_state,
            after_quit: None,
            catch_ups: 0,
            erases: 0,
            erases_waiting: 0,
            erased_copy: None,
            dirty: true,
            seen_changes: 0,
            seen_connection: (false, false),
            told: None,
            answer: None,
            quit: false,
            settings,
        };
        app.start();
        Ok(app)
    }

    /// The program opens: what the profile holds is read for whoever shows it, and sessions still waiting for
    /// their records get a look.
    fn start(&mut self) {
        // A request to erase left in the file from before this start is none any more.
        self.erase_if_asked(now_millis());
        self.refresh_profile();
        if self.uses_profile() && self.power {
            let waiting = self.history.current();
            if waiting.waiting().any(|run| run.matches != Some(0)) {
                self.look_up_career(false);
            }
        }
    }

    /// Sends commands to the loop, from any thread.
    pub fn remote(&self) -> Remote {
        Remote(self.events.clone())
    }

    /// Runs until told to quit. `on_state` is given what a window would show, each time it changed.
    pub fn run(mut self, mut on_state: impl FnMut(&State)) {
        // A monotonic clock for the waits, so a wall clock set back can't hold the loop up.
        let mut scan_at = Instant::now();
        while !self.quit {
            let now = now_millis();
            let began = Instant::now();
            self.woke(now);
            if Instant::now() >= scan_at {
                scan_at = Instant::now() + SCAN;
                self.look_around(now);
            } else if self.game.is_some() {
                // Swift: macOS tells Recall the moment the game's process ends. Here a game that is followed is
                // looked at on every pass, so its card comes down within about a second at every level. Before
                // the log is read: the lines the game wrote as it closed make no card after it is gone.
                self.look_for_game(now);
            }
            self.presence.tick(now);
            self.publish(&mut on_state);
            let mut wait = scan_at.saturating_duration_since(Instant::now());
            // Once a second while a game is followed: its log is read (Basic reads none), and the game looked at.
            if self.presence.reads_log() || self.game.is_some() {
                wait = wait.min(LOG);
            }
            if let Some(change) = self.presence.next_change(now) {
                let change = Duration::from_millis(u64::try_from(change).unwrap_or(0));
                wait = wait.min(change + LATE);
            }
            // What the loop's own work took isn't sleep; what the wait takes beyond its time is. The work is
            // timed by the steady clock, so a sleep that began during it is still told.
            let worked = Millis::try_from(began.elapsed().as_millis()).unwrap_or(Millis::MAX);
            self.sleep.held(now_millis(), worked);
            match self.inbox.recv_timeout(wait) {
                Ok(event) => {
                    let now = now_millis();
                    self.woke(now);
                    self.handle(event, now);
                    while let Ok(event) = self.inbox.try_recv() {
                        self.handle(event, now);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                // Never: the app holds a sender of its own.
                Err(RecvTimeoutError::Disconnected) => self.quit = true,
            }
        }
        self.quitting(now_millis());
        self.publish(&mut on_state);
    }

    /// A pass of the loop: one that comes much later than the loop ever waits means the computer slept, and asleep
    /// with the game open isn't play.
    fn woke(&mut self, now: Millis) {
        if let Some(gap) = self.sleep.pass(now) {
            self.presence.slept(gap.from, gap.to, now);
        }
    }

    /// The three-second look: the settings file, the system's days, what is due, the game, and its log while that
    /// isn't found.
    fn look_around(&mut self, now: Millis) {
        self.reload_settings(now);
        self.follow_days(now);
        self.due(now);
        self.look_for_game(now);
        if self.presence.wants_log() {
            self.looks += 1;
            if self.looks <= EAGER_LOOKS || self.looks.is_multiple_of(10) {
                self.locate(now);
            }
        }
    }

    /// Reads the settings file again if it changed (another instance's command, or the player's own hand), and
    /// takes up what differs. A file that can't be read then changes nothing: the settings from before stay, and
    /// that is said once.
    fn reload_settings(&mut self, now: Millis) {
        if !self.settings.reload_if_changed() {
            return;
        }
        let trouble = self.settings.trouble();
        if let Some(trouble) = trouble {
            // Each file set aside is said; one that stays unreadable only the first time.
            if trouble == Trouble::SetAside || self.trouble_told != Some(trouble) {
                (self.notes)(&format!(
                    "{}; the settings from before stay",
                    trouble.said()
                ));
            }
        }
        self.trouble_told = trouble;
        // With its file set aside, the settings from before are held here alone: written again at once, so the
        // next command (which reads the file, not this instance) doesn't start from nothing.
        if trouble == Some(Trouble::SetAside) {
            self.keep();
        }
        self.settings_changed(now);
    }

    /// The system's days and the settings' as they are now: the zone, and the day the week starts on.
    fn days_now(&self) -> (TimeZone, Weekday) {
        let (zone, system_day) = (self.days)();
        let named = self.settings.named_first_weekday();
        (zone, named.unwrap_or(system_day))
    }

    /// The card is built with the player's own days: when the system's zone or the week's first day changed while
    /// this runs, and only then, it is built again.
    // Swift: Calendar.current for each card, which Foundation keeps in step with the system. Here the system is
    // asked at the three-second look (and jiff reads its zone again every five minutes).
    fn follow_days(&mut self, now: Millis) {
        let (zone, first_weekday) = self.days_now();
        if zone == self.zone && first_weekday == self.first_weekday {
            return;
        }
        self.zone = zone.clone();
        self.first_weekday = first_weekday;
        self.presence
            .update_calendar(Calendar::new(zone, first_weekday), now);
    }

    /// Looks whether the game runs. Off means off: it is looked for only while the card is on, or to see the end
    /// of a run already followed.
    fn look_for_game(&mut self, now: Millis) {
        if self.power || self.game.is_some() {
            let found = match &mut self.watch {
                Watch::Scanner(scanner) => scanner.look(),
                Watch::Assumed(game) => Some(*game),
                Watch::Asked(look) => look(),
                Watch::Told => self.game,
            };
            self.game_seen(found, now);
        }
    }

    /// What was waiting for its time.
    fn due(&mut self, now: Millis) {
        if self.after_quit.is_some_and(|at| now >= at) {
            self.after_quit = None;
            self.profile_state.next_look = None;
            self.dirty = true;
            self.look_up_career(false);
        }
        // The ten seconds are over: what was kept to undo goes.
        if self
            .erased_copy
            .as_ref()
            .is_some_and(|(_, at)| now - at >= UNDO)
        {
            self.erased_copy = None;
        }
    }

    fn handle(&mut self, event: Event, now: Millis) {
        self.dirty = true;
        match event {
            Event::Command(command) => self.obey(command, now),
            Event::Looked {
                tag,
                erases,
                status,
                card,
                catch_up,
            } => self.looked(&tag, erases, status, card, catch_up, now),
            Event::Kept {
                tag,
                status,
                card,
                asked,
            } => self.kept(&tag, status, card, asked),
            Event::Erased(kept) => {
                self.erases_waiting = self.erases_waiting.saturating_sub(1);
                self.erased_copy = Some((kept, now));
                // A look that was on its way meanwhile told the card what's now erased.
                self.presence
                    .update_career(None, self.tag_name().as_deref(), now);
            }
            Event::Restored => {
                self.refresh_profile();
                self.look_up_career(false);
            }
            Event::SignedIn(account) => {
                self.account_signed_in(account.as_deref(), now);
                self.presence.account_changed(now);
            }
            Event::Discord => {}
        }
    }

    /// A command of whoever drives the app.
    pub fn obey(&mut self, command: Command, now: Millis) {
        self.dirty = true;
        match command {
            Command::SetLevel(level) => {
                // Chosen here, it is the level from now on: what this run was started with is let go.
                self.level_now = None;
                self.settings.set_level(level);
                self.keep();
                self.settings_changed(now);
            }
            Command::SetPower(on) => {
                self.settings.set_power(on);
                self.keep();
                self.settings_changed(now);
            }
            Command::SetBattleTag(typed) => self.commit_battle_tag(&typed, now),
            Command::ChooseCard(named) => {
                let mut shelf = self.shelf.clone();
                let outcome = match cards::choose(&mut shelf, &named) {
                    Some(name) => Outcome::CardInUse(name),
                    None => Outcome::NoSuchCard,
                };
                self.keep_shelf(shelf, now);
                self.answer(outcome);
            }
            Command::AddCard(code) => {
                let mut shelf = self.shelf.clone();
                let outcome = match cards::add(&mut shelf, &code) {
                    Added::Card(name) => Outcome::CardAdded(name),
                    Added::Newer => Outcome::NewerCode,
                    Added::Invalid => Outcome::NoSuchCode,
                };
                self.keep_shelf(shelf, now);
                self.answer(outcome);
            }
            Command::RemoveCard(named) => {
                let mut shelf = self.shelf.clone();
                let outcome = match cards::remove(&mut shelf, &named) {
                    Removed::Gone { now_using } => Outcome::CardRemoved { now_using },
                    Removed::Only => Outcome::OnlyCard,
                    Removed::Unknown => Outcome::NoSuchCard,
                };
                self.keep_shelf(shelf, now);
                self.answer(outcome);
            }
            Command::LookUpAgain => self.look_up_career(true),
            Command::Erase => self.erase_career_history(now),
            Command::Undo => self.restore_erased(),
            Command::Export(to) => {
                let outcome = match self.export_sessions(to.as_deref()) {
                    Some(file) => Outcome::Exported(file),
                    None => Outcome::NotExported,
                };
                self.answer(outcome);
            }
            Command::Report => {
                let report = self.report();
                self.answer(Outcome::Report(report));
            }
            Command::Quit => self.quit = true,
        }
    }

    fn answer(&mut self, outcome: Outcome) {
        let number = self.answer.as_ref().map_or(1, |last| last.number + 1);
        self.answer = Some(Answer { number, outcome });
    }

    /// Writes the settings file, when something in it changed. One that can't be written is said, and what was
    /// chosen holds for this run.
    fn keep(&mut self) {
        if let Err(error) = self.settings.save() {
            (self.notes)(&format!("can't save the settings: {error}"));
        }
    }

    /// The cards changed: kept, and the one in use goes to the card.
    fn keep_shelf(&mut self, shelf: DiscordCardShelf, now: Millis) {
        if shelf == self.shelf {
            return;
        }
        cards::save(&mut self.settings, &shelf);
        self.keep();
        self.settings_changed(now);
    }

    // What Discord shows while Overwatch runs: Basic, Live, Full or Custom; the power button turns it off.

    fn uses_profile(&self) -> bool {
        matches!(self.level, PresenceLevel::Full | PresenceLevel::Custom)
    }

    /// Whether the card may show.
    // Swift: also not where Discord is blocked, in a preview, or once uninstalled; none of those is here.
    fn allowed(&self) -> bool {
        self.power
    }

    /// The BattleTag's name (before the #), for line 1 at Full while the profile has none.
    fn tag_name(&self) -> Option<String> {
        let id = battletag::player_id(&self.tag)?;
        id.split('-').next().map(str::to_string)
    }

    /// The settings changed, here or on disk (another instance's command, or the player's own hand): what differs
    /// from what was last read takes effect now.
    fn settings_changed(&mut self, now: Millis) {
        self.dirty = true;
        // The card before the level: Custom chosen along with a card shows that card at once, never the one before.
        let shelf = cards::read(&self.settings);
        if shelf != self.shelf {
            self.shelf = shelf;
            self.presence
                .update_design(self.shelf.in_use().clone(), now);
        }
        // A level chosen since (the command line's `level`) is the level from now on: what this run was started
        // with is let go.
        if self.settings.level() != self.level_kept {
            self.level_kept = self.settings.level();
            self.level_now = None;
        }
        let level = self.level_now.unwrap_or(self.level_kept);
        let level_changed = level != self.level;
        if level_changed {
            self.level = level;
            self.presence.update_level(level, now);
            (self.notes)("the level changed");
        }
        let power = self.settings.power();
        let power_changed = power != self.power;
        if power_changed {
            self.power = power;
            (self.notes)(if power {
                "the card is on"
            } else {
                "the card is off"
            });
        }
        if self.settings.battle_tag() != self.tag {
            self.battle_tag_changed(now);
        }
        // A BattleTag entered elsewhere cleared the account it belongs to.
        self.presence
            .accounts()
            .set_owner(self.settings.discord_account());
        self.follow_days(now);
        let log_path = self.settings.log_path();
        if log_path != self.log_path {
            self.log_path = log_path;
            // Chosen since: this run's own log is let go, as its level is.
            self.log_now = None;
            if self.presence.running() {
                self.locate(now);
            }
        }
        self.erase_if_asked(now);
        if level_changed || power_changed {
            self.check_presence(now);
        }
        // Full or Custom chosen, or the card turned on, while the game runs: the profile, if it's time to look
        // (CareerProfile keeps the pace).
        let wants = (level_changed && self.uses_profile()) || (power_changed && power);
        if wants && self.game.is_some() {
            self.look_up_career(false);
        }
    }

    /// A command line asked for an erase (ERASE_ASKED holds the time it asked). The key is taken out of the file
    /// once seen, whatever it held. Only a request made since this instance started, and later than the last one
    /// it saw, erases: one left over from an earlier run, or come back with a settings file put back as it was,
    /// is nobody asking.
    fn erase_if_asked(&mut self, now: Millis) {
        let Some(asked) = self.settings.value(ERASE_ASKED).cloned() else {
            return;
        };
        self.settings.set_value(ERASE_ASKED, None);
        self.keep();
        let newer = |asked: &Millis| {
            *asked >= self.started && self.erase_seen.is_none_or(|seen| *asked > seen)
        };
        if let Some(asked) = asked.as_i64().filter(newer) {
            self.erase_seen = Some(asked);
            (self.notes)("erasing what is remembered");
            self.erase_career_history(now);
        }
    }

    // The profile.

    /// Your profile › Look up: kept and looked up once; empty (Remove) takes the profile off the card. The old
    /// profile's history goes only once another player is found.
    fn commit_battle_tag(&mut self, typed: &str, now: Millis) {
        let tag = battletag::clean(typed);
        if tag == self.tag {
            self.look_up_career(true);
            return;
        }
        self.settings.set_battle_tag(&tag);
        // The new BattleTag belongs to whichever Discord account is signed in next.
        self.settings.set_discord_account(None);
        self.keep();
        self.settings_changed(now);
    }

    /// Another BattleTag than before is in the settings (the account it belonged to is cleared with it).
    fn battle_tag_changed(&mut self, now: Millis) {
        self.tag = self.settings.battle_tag().to_string();
        self.presence
            .accounts()
            .set_owner(self.settings.discord_account());
        self.presence
            .update_career(None, self.tag_name().as_deref(), now);
        // The old tag's look, if one is on its way, is not waited for (`looked` drops its answer).
        self.profile = None;
        self.profile_state = ProfileState {
            battle_tag_set: !self.tag.is_empty(),
            ..ProfileState::default()
        };
        self.look_up_career(true);
        self.refresh_profile();
    }

    /// The first account signed in with a BattleTag set takes the profile; another gets none, and Settings says
    /// so.
    fn account_signed_in(&mut self, account: Option<&str>, now: Millis) {
        // A command given since the last look is in the file and not here yet: read first, or saving the account
        // would write the settings from before over it.
        self.reload_settings(now);
        let Some(account) = account.filter(|_| !self.tag.is_empty()) else {
            return;
        };
        if self.settings.discord_account().is_none() {
            // The account is scrambled with the salt the connection was given at the start. Kept with it: a
            // settings file replaced since would otherwise make its own salt at the next start, and the same
            // account would count as another.
            if let Some(salt) = &self.salt {
                let salt = Some(json!(salt));
                self.settings.set_value(settings::key::ACCOUNT_SALT, salt);
            }
            self.settings.set_discord_account(Some(account));
            self.keep();
            self.presence.accounts().set_owner(Some(account));
        }
        self.profile_state.other_account = self.settings.discord_account() != Some(account);
    }

    /// Looks up as the game opens, after it closes, as the program opens with sessions waiting, and when the
    /// player asks. CareerProfile keeps its own pace.
    fn look_up_career(&mut self, asked: bool) {
        if !(self.uses_profile() || asked) || self.tag.is_empty() || !self.allowed() {
            return;
        }
        self.profile_state.looking_up = true;
        self.dirty = true;
        let (tag, erases) = (self.tag.clone(), self.erases);
        let (career, told) = (self.career.clone(), self.events.clone());
        self.career.look_up(&self.tag, move |status, card| {
            let catch_up = career.catch_up();
            let _ = told.send(Event::Looked {
                tag,
                erases,
                status,
                card,
                catch_up,
            });
        });
    }

    /// A look came back.
    fn looked(
        &mut self,
        tag: &str,
        erases: u64,
        status: Status,
        card: Option<CareerCard>,
        catch_up: Option<Millis>,
        now: Millis,
    ) {
        // A BattleTag entered meanwhile has its own look coming; one erased meanwhile is let go.
        if tag != self.tag {
            return;
        }
        if erases != self.erases {
            self.profile_state.looking_up = false;
            return;
        }
        if self.verbose {
            (self.notes)(&format!("[profile] {}", told(&status)));
        }
        let state = &mut self.profile_state;
        state.looking_up = false;
        state.look_again_at = match status {
            Status::NotPublic { until }
            | Status::NotFound { until }
            | Status::SameName { until }
            | Status::Busy { until } => Some(until),
            _ => None,
        };
        let no_answer = matches!(status, Status::Unreachable | Status::Unavailable);
        state.offline = no_answer && card.is_none();
        state.busy = matches!(status, Status::Busy { .. });
        self.presence
            .update_career(card, self.tag_name().as_deref(), now);
        // The profile hasn't caught up with the game that closed: one more look then (twice at most).
        if let Some(due) = catch_up.filter(|_| self.game.is_none()) {
            if self.catch_ups < MOST_CATCH_UPS {
                self.catch_ups += 1;
                self.look_after_quit(due);
            }
        }
        self.refresh_profile();
    }

    /// What the profile and history hold now, read on the profile's thread, for whoever shows it.
    fn refresh_profile(&mut self) {
        let (tag, told) = (self.tag.clone(), self.events.clone());
        self.career.kept(&self.tag, move |status, card, asked| {
            let _ = told.send(Event::Kept {
                tag,
                status,
                card,
                asked,
            });
        });
    }

    fn kept(&mut self, tag: &str, status: Status, card: Option<CareerCard>, asked: Option<Millis>) {
        if tag != self.tag {
            return;
        }
        let state = &mut self.profile_state;
        state.looked_up = asked;
        let hidden = match status {
            Status::NotPublic { .. } => Some(ProfileShown::Hidden),
            Status::NotFound { .. } => Some(ProfileShown::Missing),
            Status::SameName { .. } => Some(ProfileShown::SameName),
            _ => None,
        };
        match hidden {
            Some(hidden) => {
                state.shown = hidden;
                self.profile = None;
            }
            None => {
                let shows = !self.tag.is_empty() && card.is_some();
                state.shown = if shows {
                    ProfileShown::Shown
                } else {
                    ProfileShown::None
                };
                self.profile = card;
            }
        }
    }

    /// The look a while after the game closed.
    fn look_after_quit(&mut self, at: Millis) {
        self.after_quit = Some(at);
        if self.uses_profile() && !self.tag.is_empty() {
            self.profile_state.next_look = Some(at);
        }
    }

    // What is remembered.

    /// What is remembered › Erase: sessions and history go; the profile comes back with the next look.
    fn erase_career_history(&mut self, now: Millis) {
        self.erases_waiting += 1;
        self.erases += 1;
        // The game going on is recorded only from now.
        self.presence.erased(Some(now));
        let told = self.events.clone();
        self.career.erase_keeping(move |kept| {
            let _ = told.send(Event::Erased(kept));
        });
        self.presence
            .update_career(None, self.tag_name().as_deref(), now);
        self.refresh_profile();
    }

    /// Undo: what the erase took, kept in memory for its ten seconds, goes back on disk.
    fn restore_erased(&mut self) {
        let Some((kept, _)) = self.erased_copy.take() else {
            self.answer(Outcome::NothingToUndo);
            return;
        };
        self.presence.erased(None);
        let told = self.events.clone();
        self.career.restore(kept, move || {
            let _ = told.send(Event::Restored);
        });
    }

    /// The program is quitting: the game's run so far goes into the history now (the program reopening takes it up
    /// again), and an erase still queued behind a look happens before it goes.
    fn quitting(&mut self, now: Millis) {
        if self.game.take().is_some() {
            if let Some(run) = self.presence.end(now) {
                self.career.session_ended_now(run);
            }
        }
        if self.erases_waiting > 0 {
            self.career.erase_now();
        }
    }

    /// What is remembered › Export: the sessions as a spreadsheet, in Downloads unless a file is named; none when
    /// it couldn't be written.
    fn export_sessions(&self, to: Option<&Path>) -> Option<PathBuf> {
        let none = Heroes::new();
        let heroes = self
            .profile
            .as_ref()
            .map_or(&none, |profile| &profile.heroes);
        let history = self.history.current();
        let (zone, first_weekday) = self.days_now();
        let calendar = Calendar::new(zone, first_weekday);
        export(&history, heroes, &calendar, to, &self.roots).ok()
    }

    // The game.

    /// What the look at the processes found: the card follows the game.
    pub fn game_seen(&mut self, found: Option<Game>, now: Millis) {
        // The game the card was for has ended (another run may be up already).
        if self.game.is_some() && found != self.game {
            self.game_ended(now);
        }
        self.sync_presence(found, now);
    }

    fn game_ended(&mut self, now: Millis) {
        (self.notes)("Overwatch closed");
        self.stop_presence(now);
        self.tonight_ended(now);
        // The run is in the history now (on the profile's thread, which the read waits for).
        self.refresh_profile();
        // Blizzard updates the profile after the game closes: one more look later finds the session that just
        // ended.
        self.catch_ups = 0;
        self.look_after_quit(now + AFTER_QUIT_DELAY);
    }

    /// The game closed: a phrase about tonight comes off the chosen card of the player's own ("Last game" isn't
    /// true tomorrow), at any level; a Line 1 left empty shows the name. Kept, and given to the card.
    // Swift: DiscordStudio.tonightEnded.
    fn tonight_ended(&mut self, now: Millis) {
        let tonight = |shelf: &DiscordCardShelf| {
            let chosen = shelf.mine.iter().find(|card| card.id == shelf.chosen);
            chosen.is_some_and(|card| card.phrase.as_ref().is_some_and(|p| p.words.tonight()))
        };
        if !tonight(&self.shelf) {
            return;
        }
        // The file first: a command given since the last look isn't written over with the settings from before.
        self.reload_settings(now);
        let mut shelf = self.shelf.clone();
        let chosen = shelf.chosen.clone();
        let Some(card) = shelf.mine.iter_mut().find(|card| card.id == chosen) else {
            return;
        };
        if !card.phrase.as_ref().is_some_and(|p| p.words.tonight()) {
            return;
        }
        card.phrase = None;
        card.line_one.retain(|part| *part != LineOne::Phrase);
        if card.line_one.is_empty() {
            card.line_one = vec![LineOne::Name];
        }
        self.keep_shelf(shelf, now);
    }

    /// Whether the card may show changed: the card or the game is looked at again.
    fn check_presence(&mut self, now: Millis) {
        let found = match &self.watch {
            Watch::Assumed(game) => Some(*game),
            _ => self.game,
        };
        self.sync_presence(found, now);
    }

    /// The card follows the game; none when it isn't running.
    fn sync_presence(&mut self, game: Option<Game>, now: Millis) {
        let Some(game) = game else {
            self.stop_presence(now);
            return;
        };
        // Off while the game runs: the card comes down, but the run is still followed into the history. No run
        // starts while off.
        if !self.allowed() {
            if self.game == Some(game) {
                self.presence.update_quiet(true, now);
            }
            return;
        }
        // This game's card is up already.
        if self.game == Some(game) {
            self.presence.update_quiet(false, now);
            return;
        }
        // Another run of the game: its own timer and log, from the start.
        self.stop_presence(now);
        self.game = Some(game);
        self.dirty = true;
        (self.notes)("Overwatch is running");
        // A look still waiting for the last run (a crash and quick relaunch) happens at the latest ten minutes
        // after this run's look.
        if self.after_quit.is_some() {
            self.look_after_quit(now + CareerProfile::FRESH);
        }
        self.looks = 0;
        self.found = None;
        let found = self.find_log();
        self.tell_log(found.as_ref());
        let played_with = found.as_ref().and_then(|found| self.played_with(found));
        self.presence.update_played_with(played_with, now);
        // When it opened: the system's word. A game only taken as running, or one the system won't tell the
        // start of, opened at no known time (Swift passes none then too): every line of the log is its own.
        let launched = match &self.watch {
            Watch::Assumed(_) => None,
            Watch::Scanner(scanner) if !scanner.start_known() => None,
            _ => Some(game.started),
        };
        self.presence
            .begin(found.as_ref().map(|found| found.log.clone()), launched, now);
        self.found = found;
        // The game opening is when the profile tells the session before this one.
        self.look_up_career(false);
    }

    fn stop_presence(&mut self, now: Millis) {
        if self.game.take().is_some() {
            self.dirty = true;
        }
        if let Some(run) = self.presence.end(now) {
            self.career.session_ended(run);
        }
    }

    /// Where the log is, as far as it can be told now: the player's own word first, then the prefix the running
    /// game is in, then the usual places.
    fn find_log(&self) -> Option<Candidate> {
        let game_prefix = match &self.watch {
            Watch::Scanner(scanner) => scanner.prefix().map(Path::to_path_buf),
            _ => None,
        };
        let hints = Hints {
            log: self.log_now.clone().or_else(|| self.log_path.clone()),
            recall_root: None,
            game_prefix,
        };
        locate::find(&self.roots, &hints)
    }

    /// Looks for the log again (it wasn't found, said nothing yet, or the player named another).
    fn locate(&mut self, now: Millis) {
        let found = self.find_log();
        if found == self.found {
            return;
        }
        self.dirty = true;
        self.tell_log(found.as_ref());
        let played_with = found.as_ref().and_then(|found| self.played_with(found));
        self.presence.update_played_with(played_with, now);
        self.presence
            .follow(found.as_ref().map(|found| found.log.as_path()), now);
        self.found = found;
    }

    /// What the card names as the launcher: the kind of the place the log is in, also for a log the player named
    /// there (locate::played_kind).
    fn played_with(&self, found: &Candidate) -> Option<PlayedWith<'static>> {
        PlayedWith::found(locate::played_kind(&self.roots, found), self.roots.os)
    }

    /// Says where the log is, by what the place is and never by its path (a home folder has a name in it).
    fn tell_log(&self, found: Option<&Candidate>) {
        if self.level == PresenceLevel::Normal {
            return;
        }
        match found {
            Some(found) => (self.notes)(&format!("following the log: {}", found.label())),
            None => (self.notes)(&format!(
                "no Overwatch.log found yet; still looking (`{0} where` lists the places, `{0} log <path>` names it)",
                crate::APP_NAME
            )),
        }
    }

    // What is told.

    /// Tells the state, if anything in it changed since it was last told.
    fn publish(&mut self, on_state: &mut impl FnMut(&State)) {
        let connection = self.presence.sink.connection();
        let changes = self.presence.changes();
        if !self.dirty && connection == self.seen_connection && changes == self.seen_changes {
            return;
        }
        self.dirty = false;
        self.seen_connection = connection;
        self.seen_changes = changes;
        let state = self.state();
        if self.told.as_ref() != Some(&state) {
            on_state(&state);
            self.told = Some(state);
        }
    }

    /// Everything a window shows, as it is now.
    pub fn state(&self) -> State {
        let (connected, accepted) = self.presence.sink.connection();
        State {
            level: self.level,
            power: self.power,
            game: self.game.is_some(),
            log: self.found.clone(),
            live: self.presence.live().cloned(),
            card: self.presence.shown().cloned(),
            profile: self.profile_state.clone(),
            connected,
            accepted,
            answer: self.answer.clone(),
        }
    }

    /// Support's report: level, power, Discord's answers, the log, the card in use and how many are the player's
    /// own, whether a BattleTag is set, OverFast's last answer; never names, the tag, a path or what a card shows.
    // Swift: also which of Recall's hooks ran, and what Discord said of the listing; neither is here.
    pub fn report(&self) -> Value {
        let (connected, accepted) = self.presence.sink.connection();
        let log = match self.presence.log_report() {
            LogState::NotRunning => json!({"state": "not_running"}),
            LogState::Missing => json!({"state": "missing"}),
            LogState::Found { events } => json!({"state": "found", "events": events}),
        };
        let mut report = settings_report(&self.settings, &self.shelf, self.career.last_code());
        report["level"] = json!(self.level.raw());
        report["allowed"] = json!(self.allowed());
        report["game"] = json!(self.game.is_some());
        report["connected"] = json!(connected);
        report["accepted"] = json!(accepted);
        let answer = self.presence.sink.last_answer();
        report["last_answer"] = json!(answer.unwrap_or_else(|| "none".into()));
        report["log"] = log;
        let kind = self
            .found
            .as_ref()
            .map_or("none", |found| found.kind.title());
        report["played_with"] = json!(kind);
        report
    }
}

/// What the settings alone say for the support report (the command line's `status` has no more to go on).
pub fn settings_report(
    settings: &Settings,
    shelf: &DiscordCardShelf,
    last_code: Option<i64>,
) -> Value {
    let in_use = shelf.in_use();
    let server = match settings.over_fast_server() {
        None => "standard",
        Some(named) if overfast::server(named).is_none() => "invalid",
        Some(_) => "custom",
    };
    let default_id = settings.application_id() == STANDARD_APPLICATION_ID;
    json!({
        "v": 1,
        "level": settings.level().raw(),
        "power": if settings.power() { "on" } else { "off" },
        "app_id": if default_id { "default" } else { "custom" },
        "server": server,
        "card": if in_use.is_ready_made() { in_use.id.as_str() } else { "own" },
        "own_cards": shelf.mine.len(),
        "career_profile": {
            "battletag_set": !settings.battle_tag().is_empty(),
            "last_code": last_code.map_or_else(|| json!("none"), |code| json!(code)),
        },
    })
}

/// The OverFast server: the public one, unless the settings name another ("overFastServer"). One that isn't a
/// server means no lookups, never the public one (CareerProfile checks it).
fn server(settings: &Settings) -> Option<&str> {
    Some(settings.over_fast_server().unwrap_or(overfast::STANDARD))
}

/// The player's own days: the computer's zone, and the day their week starts on.
pub fn calendar(first_weekday: Weekday) -> Calendar {
    Calendar::new(TimeZone::system(), first_weekday)
}

/// The day the player's week starts on: the system's own (Swift: Calendar.current.firstWeekday), unless the
/// settings name one ("firstWeekday").
// Swift: the Mac's calendar always. Here the settings can name another day, and off a Mac, where the system isn't
// asked, they are the only way to a week that doesn't start on Monday.
pub fn first_weekday(settings: &Settings) -> Weekday {
    let system = crate::time::system_first_weekday;
    settings.named_first_weekday().unwrap_or_else(system)
}

/// A look's answer in words, without what it found.
fn told(status: &Status) -> &'static str {
    match status {
        Status::None => "nothing to look up",
        Status::Looking => "looking",
        Status::Found(_) => "found",
        Status::NotPublic { .. } => "private",
        Status::NotFound { .. } => "no player has this BattleTag",
        Status::SameName { .. } => "others have the name; found after the next game",
        Status::InvalidTag => "not a BattleTag",
        Status::Unavailable => "no useful answer",
        Status::Unreachable => "no answer",
        Status::Busy { .. } => "asked too often; waiting",
    }
}

/// The sessions as a spreadsheet: in the file named, or in Downloads under the app's name, numbered when that is
/// taken (never written over). The file written.
// Swift: "Recall sessions.csv", in Downloads always. Here under this app's name, or where the player says.
pub fn export(
    history: &CareerHistory,
    heroes: &Heroes,
    calendar: &Calendar,
    to: Option<&Path>,
    roots: &Roots,
) -> io::Result<PathBuf> {
    let csv = history.csv_on(heroes, calendar, roots.os == Os::Mac);
    if let Some(file) = to {
        // The player's own choice of file: written whole, in place of one already there.
        paths::write_atomic(file, csv.as_bytes())?;
        return Ok(file.to_path_buf());
    }
    let none = || io::Error::new(io::ErrorKind::NotFound, "no Downloads folder");
    let downloads = paths::downloads(roots.os, roots.env).ok_or_else(none)?;
    std::fs::create_dir_all(&downloads)?;
    let name = text("{0} sessions", &[crate::APP_NAME]);
    let mut file = downloads.join(format!("{name}.csv"));
    let mut copy = 2;
    loop {
        let mut options = std::fs::OpenOptions::new();
        match options.write(true).create_new(true).open(&file) {
            Ok(mut made) => {
                io::Write::write_all(&mut made, csv.as_bytes())?;
                return Ok(file);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && copy < 10_000 => {
                file = downloads.join(format!("{name} {copy}.csv"));
                copy += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

/// Erases what is remembered, with no instance running: the history's file and the profile's records. The cards
/// and the settings stay.
pub fn erase_history(paths: &AppPaths) {
    let history = Arc::new(CareerHistoryStore::new(Some(paths.history_file())));
    history.erase();
    remove_beside(&paths.history_file());
    let _ = std::fs::remove_file(paths.profile_file());
}

/// Forgets everything: this program's own files go (the settings with the BattleTag and the cards, the history, the
/// profile's records), and its folders when nothing else is in them. Nothing of the game's is touched.
// Swift: Uninstall moves Recall's folder to the Trash, where Put Back restores it. Here the files are removed.
pub fn forget_everything(paths: &AppPaths) {
    erase_history(paths);
    let settings = paths.settings_file();
    let _ = std::fs::remove_file(&settings);
    remove_beside(&settings);
    let _ = std::fs::remove_file(paths.data.join(lock::FILE));
    // Only an empty folder goes: the system refuses any other.
    let _ = std::fs::remove_dir(&paths.data);
    let _ = std::fs::remove_dir(&paths.config);
}

/// The copies a file's keeper made beside it: one set aside as unreadable, and the history's dated copies.
fn remove_beside(file: &Path) {
    let (Some(folder), Some(stem)) = (file.parent(), file.file_stem()) else {
        return;
    };
    let stem = stem.to_string_lossy();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let rest = name.strip_prefix(&*stem).unwrap_or("");
        if rest == ".unreadable.json" || (rest.starts_with(".kept-") && rest.ends_with(".json")) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests;
