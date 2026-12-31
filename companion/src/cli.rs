//! The command line, read by hand: a few commands don't need a crate.
//!
//! `run` (or nothing) is the program itself (main.rs). The others change the settings file or tell something, and
//! return at once; an instance that is running reads the settings file again within a few seconds.
// Swift: none of this; Recall has a window.

use crate::app::lock::Instance;
use crate::app::{self, cards};
use crate::career::battletag;
use crate::career::history::CareerHistoryStore;
use crate::career::model::{CareerCard, Heroes};
use crate::career::profile::CareerProfile;
use crate::http::{FetchError, Response};
use crate::locate::{self, Hints, Roots};
use crate::paths::{self, AppPaths, Os, HOME_VARIABLE};
use crate::process::Scanner;
use crate::settings::{PresenceLevel, Settings};
use crate::{now_millis, transport, APP_NAME};
use serde_json::json;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::Duration;

pub const USAGE: &str = "\
Shows Overwatch in Discord while the game runs.

Usage: ow-presence [run] [options]    runs until Ctrl-C (the card comes down)
       ow-presence <command>

Options for run (for this run only, not saved):
  --level basic|live|full|custom
  --log <file>      Overwatch.log, instead of looking for it
  --dry-run         print each card as a line of JSON instead of telling Discord
                    (null: the card came down)
  --verbose         tell events and states on stderr (never names)

Settings (a running ow-presence picks a change up within seconds):
  level basic|live|full|custom
      basic   playing, and for how long
      live    also menus or match, the match timer, the group's voice (default)
      full    also your name, rank and last session, and a Career Profile button
      custom  the card you chose with `card use`
  on | off                   the card, without quitting
  tag <Name#1234>            your BattleTag, for full and custom
  tag --remove
  card list                  the cards, the one in use marked *
  card use <id or name>
  card add <share code>
  card code <id or name>     its share code
  card remove <id or name>
  log <file> | log --auto    where Overwatch.log is, or look for it again

Telling:
  status                     the settings, the game, its log, Discord
  where                      every place the log is looked for
  export [file]              the sessions as CSV (into Downloads without a file)
  erase --yes                forget the sessions and the kept profile
  erase --everything --yes   also the settings: all of this program's files

  --home <dir>               keep all files in this folder (or OW_PRESENCE_HOME)
  --help, --version
";

/// What `run` was started with: for this run only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunOptions {
    pub level: Option<PresenceLevel>,
    pub log: Option<PathBuf>,
    pub dry_run: bool,
    pub verbose: bool,
    /// For the tests, not in the help: the game counts as running, opened at an unknown time.
    pub assume_running: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardAction {
    List,
    Use(String),
    Add(String),
    Code(String),
    Remove(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Run(RunOptions),
    Level(PresenceLevel),
    Power(bool),
    /// None removes it.
    Tag(Option<String>),
    Card(CardAction),
    /// None: looked for in the usual places again.
    Log(Option<PathBuf>),
    Status,
    Where,
    Export(Option<PathBuf>),
    Erase {
        yes: bool,
        everything: bool,
    },
    Help,
    Version,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    /// `--home`: everything is kept in this folder.
    pub home: Option<PathBuf>,
    pub action: Action,
}

/// The options that take a value ("--log file" and "--log=file").
const VALUED: [&str; 3] = ["--home", "--level", "--log"];

/// The words and options as given, before any command makes sense of them.
#[derive(Default)]
struct Given {
    words: Vec<OsString>,
    options: Vec<(String, Option<OsString>)>,
}

impl Given {
    fn read(args: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut given = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let option = arg
                .to_str()
                .filter(|text| text.starts_with("--") || *text == "-h");
            let Some(option) = option else {
                given.words.push(arg);
                continue;
            };
            let (name, inline) = match option.split_once('=') {
                Some((name, value)) => (name, Some(OsString::from(value))),
                None => (option, None),
            };
            let value = if VALUED.contains(&name) {
                let value = inline.or_else(|| args.next()).filter(|v| !v.is_empty());
                Some(value.ok_or(format!("{name} needs a value"))?)
            } else if inline.is_some() {
                return Err(format!("{name} takes no value"));
            } else {
                None
            };
            given.options.push((name.to_string(), value));
        }
        Ok(given)
    }

    /// Takes an option out: whether it was given, with its value if it has one.
    fn take(&mut self, name: &str) -> Option<Option<OsString>> {
        let at = self.options.iter().position(|(given, _)| given == name)?;
        Some(self.options.remove(at).1)
    }

    fn flag(&mut self, name: &str) -> bool {
        self.take(name).is_some()
    }

    /// Nothing may be left that the command didn't take.
    fn done(self, command: &str) -> Result<(), String> {
        match self.options.first() {
            Some((name, _)) => Err(format!("{name} doesn't go with `{command}`")),
            None => Ok(()),
        }
    }
}

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Invocation, String> {
    let mut given = Given::read(args)?;
    let home = given.take("--home").flatten().map(PathBuf::from);
    let action = if given.flag("--help") || given.flag("-h") {
        Action::Help
    } else if given.flag("--version") {
        Action::Version
    } else {
        command(given)?
    };
    Ok(Invocation { home, action })
}

fn command(mut given: Given) -> Result<Action, String> {
    let mut words = std::mem::take(&mut given.words).into_iter();
    let name = match words.next() {
        Some(word) => text(word)?,
        None => "run".to_string(),
    };
    let rest: Vec<OsString> = words.collect();
    let action = match name.as_str() {
        "run" => {
            none(&rest, &name)?;
            let level = given.take("--level").flatten();
            Action::Run(RunOptions {
                level: level.map(|named| level_named(&text(named)?)).transpose()?,
                log: given.take("--log").flatten().map(PathBuf::from),
                dry_run: given.flag("--dry-run"),
                verbose: given.flag("--verbose"),
                assume_running: given.flag("--assume-running"),
            })
        }
        "level" => Action::Level(level_named(&joined(rest, "level basic|live|full|custom")?)?),
        "on" | "off" => {
            none(&rest, &name)?;
            Action::Power(name == "on")
        }
        "tag" if given.flag("--remove") => {
            none(&rest, "tag --remove")?;
            Action::Tag(None)
        }
        "tag" => Action::Tag(Some(joined(rest, "tag <Name#1234>, or tag --remove")?)),
        "card" => Action::Card(card(rest)?),
        "log" if given.flag("--auto") => {
            none(&rest, "log --auto")?;
            Action::Log(None)
        }
        "log" => match <[OsString; 1]>::try_from(rest) {
            Ok([file]) => Action::Log(Some(absolute(file.into()))),
            Err(_) => return Err("log <file>, or log --auto".into()),
        },
        "status" | "where" => {
            none(&rest, &name)?;
            if name == "status" {
                Action::Status
            } else {
                Action::Where
            }
        }
        "export" => match rest.len() {
            0 => Action::Export(None),
            1 => Action::Export(rest.into_iter().next().map(|file| absolute(file.into()))),
            _ => return Err("export [file]".into()),
        },
        "erase" => {
            none(&rest, &name)?;
            Action::Erase {
                yes: given.flag("--yes"),
                everything: given.flag("--everything"),
            }
        }
        "help" => Action::Help,
        "version" => Action::Version,
        other => return Err(format!("not a command: {other}")),
    };
    given.done(&name)?;
    Ok(action)
}

fn card(rest: Vec<OsString>) -> Result<CardAction, String> {
    let usage = "card list, or card use|add|code|remove <id, name or code>";
    let mut rest = rest.into_iter();
    let verb = rest.next().map(text).transpose()?;
    let rest: Vec<OsString> = rest.collect();
    Ok(match verb.as_deref() {
        Some("list") | None => {
            none(&rest, "card list")?;
            CardAction::List
        }
        Some("use") => CardAction::Use(joined(rest, usage)?),
        Some("add") => CardAction::Add(joined(rest, usage)?),
        Some("code") => CardAction::Code(joined(rest, usage)?),
        Some("remove") => CardAction::Remove(joined(rest, usage)?),
        Some(_) => return Err(usage.into()),
    })
}

fn text(word: OsString) -> Result<String, String> {
    word.into_string()
        .map_err(|_| "not readable text".to_string())
}

/// A name of several words needs no quotes: `card use private profile`.
fn joined(words: Vec<OsString>, usage: &str) -> Result<String, String> {
    if words.is_empty() {
        return Err(usage.to_string());
    }
    let words: Result<Vec<String>, String> = words.into_iter().map(text).collect();
    Ok(words?.join(" "))
}

fn none(rest: &[OsString], command: &str) -> Result<(), String> {
    if rest.is_empty() {
        Ok(())
    } else {
        Err(format!("`{command}` takes nothing more"))
    }
}

/// Basic is the settings' "normal" (Swift: DiscordPresenceLevel.normal, titled Basic).
fn level_named(named: &str) -> Result<PresenceLevel, String> {
    match named.to_lowercase().as_str() {
        "basic" => Ok(PresenceLevel::Normal),
        other => PresenceLevel::from_raw(other)
            .ok_or_else(|| "the level is basic, live, full or custom".to_string()),
    }
}

/// What the command line calls a level.
pub fn level_name(level: PresenceLevel) -> &'static str {
    match level {
        PresenceLevel::Normal => "basic",
        other => other.raw(),
    }
}

/// A file named here is found from anywhere later: the settings keep its whole path.
fn absolute(file: PathBuf) -> PathBuf {
    std::path::absolute(&file).unwrap_or(file)
}

/// Where the program keeps its files: in `--home` when given, else as the system has it (or OW_PRESENCE_HOME).
pub fn app_paths(home: Option<&Path>) -> Option<AppPaths> {
    let named = |name: &str| match home {
        Some(home) if name == HOME_VARIABLE => Some(home.as_os_str().to_os_string()),
        _ => paths::system_env(name),
    };
    AppPaths::resolve(Os::current(), &named)
}

/// Does what a command asks (every one but `run`), and says what it did on `out`.
pub fn execute(action: &Action, paths: &AppPaths, out: &mut dyn Write) -> Result<(), String> {
    let mut said = String::new();
    match action {
        Action::Run(_) => return Err("run is the program itself".into()),
        Action::Help => said.push_str(USAGE),
        Action::Version => said = format!("{APP_NAME} {}\n", env!("CARGO_PKG_VERSION")),
        Action::Level(level) => {
            change(paths, &mut said, |settings| {
                settings.set_level(*level);
                Ok(format!("Level: {}.", level_name(*level)))
            })?;
        }
        Action::Power(on) => {
            change(paths, &mut said, |settings| {
                settings.set_power(*on);
                Ok(format!("The card is {}.", if *on { "on" } else { "off" }))
            })?;
        }
        Action::Tag(tag) => change(paths, &mut said, |settings| {
            set_tag(settings, tag.as_deref())
        })?,
        Action::Card(CardAction::List) => said = card_list(&Settings::load(paths.settings_file())),
        Action::Card(CardAction::Code(named)) => {
            let shelf = cards::read(&Settings::load(paths.settings_file()));
            let code = cards::share(&shelf, named).ok_or("no such card (see `card list`)")?;
            said = format!("{code}\n");
        }
        Action::Card(action) => {
            change(paths, &mut said, |settings| change_cards(settings, action))?
        }
        Action::Log(log) => {
            // The settings file is text: a path that isn't can't be kept in it (Settings::set_log_path).
            if log.as_deref().is_some_and(|log| log.to_str().is_none()) {
                return Err(
                    "that path isn't text and can't be kept; name it with --log for one run".into(),
                );
            }
            change(paths, &mut said, |settings| {
                settings.set_log_path(log.as_deref());
                Ok(match log {
                    Some(_) => "The log is read where you said.".to_string(),
                    None => "The log is looked for in the usual places.".to_string(),
                })
            })?;
        }
        Action::Status => said = status(paths),
        Action::Where => said = places(paths),
        Action::Export(to) => {
            let file = export(paths, to.as_deref())?;
            said = format!("Sessions written to {}\n", file.display());
        }
        Action::Erase { yes, everything } => said = erase(paths, *yes, *everything)?,
    }
    // Whoever was reading is gone: nothing left to say.
    let _ = out.write_all(said.as_bytes()).and_then(|()| out.flush());
    Ok(())
}

/// Changes the settings file: read, changed, written whole. What was done is said, and that a running instance
/// picks it up.
fn change(
    paths: &AppPaths,
    said: &mut String,
    with: impl FnOnce(&mut Settings) -> Result<String, String>,
) -> Result<(), String> {
    let mut settings = Settings::load(paths.settings_file());
    // A file that wasn't settings was set aside as it was read, and this command starts a new one: said, whatever
    // becomes of the command, so the level, the BattleTag and the cards in the old one aren't gone without a word.
    let aside = (settings.trouble() == Some(crate::settings::Trouble::SetAside))
        .then(|| crate::settings::Trouble::SetAside.said());
    let done = with(&mut settings).map_err(|problem| match aside {
        Some(aside) => format!("{problem} ({aside})"),
        None => problem,
    })?;
    // A settings file that couldn't be read is kept as it is, and nothing is written over it.
    let changed = settings.changed();
    let written = settings
        .save()
        .map_err(|error| format!("can't save the settings: {error}"))?;
    if changed && !written {
        return Err("the settings file can't be read, so it is left as it is".into());
    }
    if let Some(aside) = aside {
        said.push_str(&format!("{aside}; a new one is started.\n"));
    }
    said.push_str(&done);
    said.push('\n');
    Ok(())
}

/// Swift: commitBattleTag keeps whatever was typed, and the look-up says when it isn't a BattleTag. Here there
/// may be no look-up to say so, so it is said at once. The tag itself is never repeated.
fn set_tag(settings: &mut Settings, tag: Option<&str>) -> Result<String, String> {
    let tag = tag.map(battletag::clean).unwrap_or_default();
    if !tag.is_empty() && battletag::player_id(&tag).is_none() {
        return Err("that isn't a BattleTag: it reads Name#1234".into());
    }
    if tag != settings.battle_tag() {
        settings.set_battle_tag(&tag);
        // The new BattleTag belongs to whichever Discord account is signed in next.
        settings.set_discord_account(None);
    }
    Ok(if tag.is_empty() {
        "BattleTag removed.".to_string()
    } else {
        "BattleTag kept. The full and custom levels show its profile.".to_string()
    })
}

fn change_cards(settings: &mut Settings, action: &CardAction) -> Result<String, String> {
    let mut shelf = cards::read(settings);
    let unknown = || "no such card (see `card list`)".to_string();
    let said = match action {
        CardAction::Use(named) => {
            let name = cards::choose(&mut shelf, named).ok_or_else(unknown)?;
            let mut said = format!("Now using \u{201c}{name}\u{201d}.");
            if settings.level() != PresenceLevel::Custom {
                said += &format!(" It shows at the custom level: {APP_NAME} level custom");
            }
            said
        }
        CardAction::Add(code) => match cards::add(&mut shelf, code) {
            cards::Added::Card(name) => {
                format!("Added \u{201c}{name}\u{201d}. To use it: {APP_NAME} card use {name}")
            }
            cards::Added::Newer => {
                return Err(format!(
                    "a newer version made this card; update {APP_NAME} to add it"
                ))
            }
            cards::Added::Invalid => return Err("no card has that code".into()),
        },
        CardAction::Remove(named) => match cards::remove(&mut shelf, named) {
            cards::Removed::Gone { now_using: None } => "Removed.".to_string(),
            cards::Removed::Gone {
                now_using: Some(name),
            } => format!("Removed. Now using \u{201c}{name}\u{201d}."),
            cards::Removed::Only => return Err("the only card stays".into()),
            cards::Removed::Unknown => return Err(unknown()),
        },
        CardAction::List | CardAction::Code(_) => return Ok(String::new()),
    };
    cards::save(settings, &shelf);
    Ok(said)
}

/// The cards: the one in use marked, each with the id or name `card use` takes. One of the player's own goes by its
/// name; when that name reaches another card first (`cards::find`: an earlier card of the same name, or a card
/// whose id it is), its id is told too.
fn card_list(settings: &Settings) -> String {
    let shelf = cards::read(settings);
    let in_use = &shelf.in_use().id;
    let mut list = String::new();
    for card in cards::listed(&shelf) {
        let mark = if &card.id == in_use { '*' } else { ' ' };
        let name = card.shown_name();
        if card.is_ready_made() {
            list += &format!("{mark} {:<10} {name}\n", card.id);
        } else if cards::find(&shelf, name).is_some_and(|found| found.id == card.id) {
            list += &format!("{mark} {:<10} {name}\n", "(yours)");
        } else {
            list += &format!("{mark} {:<10} {name}  (id {})\n", "(yours)", card.id);
        }
    }
    list
}

/// The settings, and what is found right now. Never the BattleTag, a name, or what a card shows.
fn status(paths: &AppPaths) -> String {
    let settings = Settings::load(paths.settings_file());
    let roots = Roots::system();
    let (game, hints) = look(&settings);
    let shelf = cards::read(&settings);
    let in_use = shelf.in_use();
    let card = if in_use.is_ready_made() {
        in_use.id.as_str()
    } else {
        "one of yours"
    };
    let log = match locate::find(&roots, &hints) {
        Some(found) => {
            let there = if found.log.is_file() {
                ""
            } else {
                " (not written yet)"
            };
            format!(
                "{}: {}{there}",
                found.label(),
                short(&found.log, roots.home.as_deref())
            )
        }
        None => "not found".to_string(),
    };
    let yes = |yes: bool, a: &'static str, b: &'static str| if yes { a } else { b };
    let lines = [
        ("Version", env!("CARGO_PKG_VERSION").to_string()),
        ("Level", level_name(settings.level()).to_string()),
        ("Card", yes(settings.power(), "on", "off").to_string()),
        (
            "BattleTag",
            yes(!settings.battle_tag().is_empty(), "set", "not set").to_string(),
        ),
        ("Card in use", card.to_string()),
        (
            "Running",
            yes(Instance::running(&paths.data), "yes", "no").to_string(),
        ),
        ("Overwatch", yes(game, "running", "not running").to_string()),
        ("Log", log),
        (
            "Discord",
            yes(discord_listens(), "its socket is there", "not found").to_string(),
        ),
        (
            "Settings",
            short(&paths.settings_file(), roots.home.as_deref()),
        ),
        ("Data", short(&paths.data, roots.home.as_deref())),
    ];
    let mut said = String::new();
    for (name, value) in lines {
        said += &format!("{:<12} {value}\n", format!("{name}:"));
    }
    // What is told above is then not what the file holds: said, by the files' names alone.
    if let Some(trouble) = settings.trouble() {
        said += &format!("{}.\n", trouble.said());
    }
    said
}

/// Every place the log is looked for, in the order looked, with what the place is; the one followed marked.
fn places(paths: &AppPaths) -> String {
    let settings = Settings::load(paths.settings_file());
    let roots = Roots::system();
    let (_, hints) = look(&settings);
    let followed = locate::find(&roots, &hints).map(|found| found.log);
    let all = locate::candidates(&roots, &hints);
    if all.is_empty() {
        return format!(
            "No place Overwatch.log could be in is on this computer.\nName it: {APP_NAME} log <file>\n"
        );
    }
    let mut said = String::new();
    for place in &all {
        let mark = if Some(&place.log) == followed.as_ref() {
            '*'
        } else {
            ' '
        };
        let there = if place.log.is_file() {
            "there"
        } else {
            "no log"
        };
        said += &format!(
            "{mark} {:<8} {}: {}\n",
            format!("[{there}]"),
            place.label(),
            short(&place.log, roots.home.as_deref())
        );
    }
    said
}

/// Whether the game runs now, and what is known of where its log is: the settings' own word, and the prefix the
/// running game is in.
fn look(settings: &Settings) -> (bool, Hints) {
    let mut scanner = Scanner::new().ok();
    let game = scanner.as_mut().and_then(Scanner::look);
    let prefix = scanner.as_ref().and_then(Scanner::prefix);
    let hints = Hints {
        log: settings.log_path(),
        recall_root: None,
        game_prefix: prefix.map(Path::to_path_buf),
    };
    (game.is_some(), hints)
}

/// A path with the home folder as "~", and the folder after a Wine prefix's drive_c/users, which Wine names after
/// the login, as "<user>": the account's name stays out of what gets pasted elsewhere.
fn short(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(below) => Path::new("~").join(nameless(below)).display().to_string(),
        None => nameless(path).display().to_string(),
    }
}

/// The path with "<user>" for the folder that follows drive_c/users, when more follows it (the last part is the
/// file or folder asked after).
fn nameless(path: &Path) -> PathBuf {
    let parts: Vec<&OsStr> = path.iter().collect();
    let is = |part: &OsStr, name: &str| {
        let part = part.to_str();
        part.is_some_and(|part| part.eq_ignore_ascii_case(name))
    };
    let user = |at: usize| {
        at + 1 < parts.len() && is(parts[at - 2], "drive_c") && is(parts[at - 1], "users")
    };
    let Some(user) = (2..parts.len()).find(|at| user(*at)) else {
        return path.to_path_buf();
    };
    let mut told: PathBuf = parts[..user].iter().collect();
    told.push("<user>");
    told.extend(&parts[user + 1..]);
    told
}

/// Whether Discord's socket is there, asked without connecting.
#[cfg(not(windows))]
fn discord_listens() -> bool {
    transport::default_paths().iter().any(|path| path.exists())
}

/// Windows: the pipes are listed, since asking after one by name would connect to it.
#[cfg(windows)]
fn discord_listens() -> bool {
    let names: Vec<OsString> = transport::default_paths()
        .iter()
        .filter_map(|path| path.file_name().map(OsString::from))
        .collect();
    std::fs::read_dir(r"\\.\pipe\")
        .into_iter()
        .flatten()
        .flatten()
        .any(|pipe| names.contains(&pipe.file_name()))
}

/// The sessions as a spreadsheet, read from the files (a running instance isn't asked).
fn export(paths: &AppPaths, to: Option<&Path>) -> Result<PathBuf, String> {
    let settings = Settings::load(paths.settings_file());
    let history = Arc::new(CareerHistoryStore::new(Some(paths.history_file())));
    let none = Heroes::new();
    let profile = kept_profile(paths, &settings, &history);
    let heroes = profile.as_ref().map_or(&none, |profile| &profile.heroes);
    let calendar = app::calendar(app::first_weekday(&settings));
    let roots = Roots::system();
    app::export(&history.current(), heroes, &calendar, to, &roots)
        .map_err(|error| format!("can't write the sessions: {error}"))
}

/// The profile as last kept, for its heroes' names: read from its file, and nothing is asked of anyone.
fn kept_profile(
    paths: &AppPaths,
    settings: &Settings,
    history: &Arc<CareerHistoryStore>,
) -> Option<CareerCard> {
    let nobody = |_: &str, _: Duration| -> Result<Response, FetchError> {
        Err(FetchError::NoAnswer("not asked".into()))
    };
    let file = Some(paths.profile_file());
    let profile = CareerProfile::new(None, file, history.clone(), Arc::new(nobody)).ok()?;
    let (told, kept) = mpsc::channel();
    profile.kept(settings.battle_tag(), move |_, card, _| {
        let _ = told.send(card);
    });
    kept.recv_timeout(Duration::from_secs(5)).ok().flatten()
}

fn erase(paths: &AppPaths, yes: bool, everything: bool) -> Result<String, String> {
    let running = Instance::running(&paths.data);
    if everything && running {
        return Err(format!(
            "{APP_NAME} is running: quit it first (Ctrl-C where it runs)"
        ));
    }
    if !yes {
        let what = if everything {
            "every file this program keeps (settings, cards, sessions, the kept profile)"
        } else {
            "the sessions and the kept profile (the settings and cards stay)"
        };
        return Err(format!(
            "this forgets {what}, and can't be undone. To go on, add --yes"
        ));
    }
    if everything {
        app::forget_everything(paths);
        return Ok("Everything is forgotten.\n".into());
    }
    if running {
        // The instance that runs holds the history: it is asked through the settings file, the one thing both
        // read.
        let mut said = String::new();
        change(paths, &mut said, |settings| {
            settings.set_value(app::ERASE_ASKED, Some(json!(now_millis())));
            Ok(format!("The running {APP_NAME} erases it within seconds."))
        })?;
        return Ok(said);
    }
    app::erase_history(paths);
    Ok("Erased.\n".into())
}

#[cfg(test)]
mod tests;
