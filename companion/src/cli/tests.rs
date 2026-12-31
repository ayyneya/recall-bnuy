//! The command line's tests: what is read, and what each command does to the files. The program itself, started as
//! a process, is in tests/program.rs.

use super::*;
use crate::paths::TempFolder;
use crate::tracker::PlayedRun;

fn read(args: &[&str]) -> Result<Invocation, String> {
    parse(args.iter().map(OsString::from))
}

fn action(args: &[&str]) -> Action {
    read(args)
        .unwrap_or_else(|problem| panic!("{args:?}: {problem}"))
        .action
}

#[test]
fn the_program_itself() {
    assert_eq!(action(&[]), Action::Run(RunOptions::default()));
    assert_eq!(action(&["run"]), Action::Run(RunOptions::default()));
    let all = [
        "run",
        "--level=basic",
        "--log",
        "/a b/O.log",
        "--dry-run",
        "--verbose",
    ];
    let options = RunOptions {
        level: Some(PresenceLevel::Normal),
        log: Some("/a b/O.log".into()),
        dry_run: true,
        verbose: true,
        assume_running: false,
    };
    assert_eq!(action(&all), Action::Run(options.clone()));
    // The same without the word, in any order.
    assert_eq!(
        action(&[
            "--verbose",
            "--dry-run",
            "--log=/a b/O.log",
            "--level",
            "basic"
        ]),
        Action::Run(options)
    );
    let custom = action(&["--level", "Custom", "--assume-running"]);
    let Action::Run(custom) = custom else {
        panic!()
    };
    assert_eq!(custom.level, Some(PresenceLevel::Custom));
    assert!(custom.assume_running && !custom.dry_run);
    // Where everything is kept, with any command.
    let at_home = read(&["--home", "/tmp/x", "status"]).unwrap();
    assert_eq!(at_home.home.as_deref(), Some(Path::new("/tmp/x")));
    assert_eq!(at_home.action, Action::Status);
    assert_eq!(read(&["status"]).unwrap().home, None);
    for bad in [
        &["--level", "ultra"][..],
        &["--level"],
        &["--log"],
        &["--log="],
        &["--dry-run=yes"],
        &["--nope"],
        &["run", "extra"],
        &["--home"],
    ] {
        assert!(read(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_commands() {
    use Action::*;
    assert_eq!(action(&["level", "basic"]), Level(PresenceLevel::Normal));
    assert_eq!(action(&["level", "normal"]), Level(PresenceLevel::Normal));
    assert_eq!(action(&["level", "FULL"]), Level(PresenceLevel::Full));
    assert_eq!(action(&["on"]), Power(true));
    assert_eq!(action(&["off"]), Power(false));
    assert_eq!(action(&["tag", "Name#1234"]), Tag(Some("Name#1234".into())));
    assert_eq!(action(&["tag", "--remove"]), Tag(None));
    assert_eq!(action(&["card"]), Card(CardAction::List));
    assert_eq!(action(&["card", "list"]), Card(CardAction::List));
    // A name of several words needs no quotes.
    let named = CardAction::Use("private profile".into());
    assert_eq!(action(&["card", "use", "private", "profile"]), Card(named));
    assert_eq!(
        action(&["card", "add", "D7KQ-2M9X"]),
        Card(CardAction::Add("D7KQ-2M9X".into()))
    );
    assert_eq!(
        action(&["card", "code", "main"]),
        Card(CardAction::Code("main".into()))
    );
    assert_eq!(
        action(&["card", "remove", "main"]),
        Card(CardAction::Remove("main".into()))
    );
    assert_eq!(action(&["log", "--auto"]), Log(None));
    let Log(Some(log)) = action(&["log", "Overwatch.log"]) else {
        panic!()
    };
    assert!(
        log.is_absolute() && log.ends_with("Overwatch.log"),
        "the whole path is kept"
    );
    assert_eq!(action(&["status"]), Status);
    assert_eq!(action(&["where"]), Where);
    assert_eq!(action(&["export"]), Export(None));
    let Export(Some(file)) = action(&["export", "out.csv"]) else {
        panic!()
    };
    assert!(file.is_absolute());
    assert_eq!(
        action(&["erase"]),
        Erase {
            yes: false,
            everything: false
        }
    );
    assert_eq!(
        action(&["erase", "--everything", "--yes"]),
        Erase {
            yes: true,
            everything: true
        }
    );
    for help in [&["--help"][..], &["-h"], &["help"], &["level", "--help"]] {
        assert_eq!(action(help), Help);
    }
    assert_eq!(action(&["--version"]), Version);
    for bad in [
        &["level"][..],
        &["level", "ultra"],
        &["level", "live", "--dry-run"],
        &["on", "now"],
        &["on", "--yes"],
        &["tag"],
        &["tag", "--remove", "Name#1"],
        &["card", "use"],
        &["card", "paint", "x"],
        &["card", "list", "all"],
        &["log"],
        &["log", "a", "b"],
        &["status", "now"],
        &["export", "a", "b"],
        &["erase", "all"],
        &["status", "--verbose"],
        &["nope"],
    ] {
        assert!(read(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_help_names_every_command() {
    for word in [
        "run",
        "--level",
        "--log",
        "--dry-run",
        "--verbose",
        "--home",
        "OW_PRESENCE_HOME",
        "level",
        "on | off",
        "tag <Name#1234>",
        "tag --remove",
        "card list",
        "card use",
        "card add",
        "card code",
        "card remove",
        "log --auto",
        "status",
        "where",
        "export",
        "erase --yes",
        "--help",
        "--version",
    ] {
        assert!(USAGE.contains(word), "{word}");
    }
    assert!(
        USAGE.lines().all(|line| line.chars().count() <= 80),
        "fits a terminal"
    );
    assert!(!USAGE.contains("--assume-running"), "the tests' own");
}

/// A test's own folders, and the commands run in them.
struct Bench {
    folder: TempFolder,
    paths: AppPaths,
}

impl Bench {
    fn new(name: &str) -> Self {
        let folder = TempFolder::new(name);
        let paths = AppPaths {
            config: folder.path("config"),
            data: folder.path("data"),
        };
        Self { folder, paths }
    }
    fn run(&self, args: &[&str]) -> Result<String, String> {
        let mut out = Vec::new();
        execute(&action(args), &self.paths, &mut out)?;
        Ok(String::from_utf8(out).unwrap())
    }
    fn settings(&self) -> Settings {
        Settings::load(self.paths.settings_file())
    }
}

#[test]
fn commands_change_the_settings_file() {
    let bench = Bench::new("cli-settings");
    assert_eq!(bench.run(&["level", "full"]).unwrap(), "Level: full.\n");
    assert_eq!(bench.settings().level(), PresenceLevel::Full);
    assert_eq!(bench.run(&["level", "basic"]).unwrap(), "Level: basic.\n");
    assert_eq!(bench.settings().level(), PresenceLevel::Normal);
    assert_eq!(bench.run(&["off"]).unwrap(), "The card is off.\n");
    assert!(!bench.settings().power());
    assert_eq!(bench.run(&["on"]).unwrap(), "The card is on.\n");
    assert!(bench.settings().power());

    // The BattleTag: kept clean, never repeated; the account it belonged to is let go with the old one.
    let mut settings = bench.settings();
    settings.set_discord_account(Some("someone"));
    settings.save().unwrap();
    let said = bench.run(&["tag", " pyxee#11248 "]).unwrap();
    assert!(
        !said.contains("pyxee") && said.starts_with("BattleTag kept."),
        "{said}"
    );
    assert_eq!(bench.settings().battle_tag(), "pyxee#11248");
    assert_eq!(bench.settings().discord_account(), None);
    let mut settings = bench.settings();
    settings.set_discord_account(Some("someone"));
    settings.save().unwrap();
    bench.run(&["tag", "pyxee#11248"]).unwrap();
    assert_eq!(
        bench.settings().discord_account(),
        Some("someone"),
        "the same tag keeps its account"
    );
    let problem = bench.run(&["tag", "pyxee"]).unwrap_err();
    assert!(!problem.contains("pyxee"), "{problem}");
    assert_eq!(bench.settings().battle_tag(), "pyxee#11248");
    assert_eq!(
        bench.run(&["tag", "--remove"]).unwrap(),
        "BattleTag removed.\n"
    );
    assert_eq!(bench.settings().battle_tag(), "");

    // The log.
    let log = bench.paths.data.join("Overwatch.log");
    bench.run(&["log", &log.to_string_lossy()]).unwrap();
    assert_eq!(bench.settings().log_path(), Some(log));
    bench.run(&["log", "--auto"]).unwrap();
    assert_eq!(bench.settings().log_path(), None);

    // A settings file that isn't one is set aside, never written over half-read.
    std::fs::write(bench.paths.settings_file(), "not json").unwrap();
    bench.run(&["off"]).unwrap();
    assert!(!bench.settings().power());
    assert!(bench
        .paths
        .config
        .join("settings.unreadable.json")
        .is_file());
}

#[test]
fn the_cards() {
    let bench = Bench::new("cli-cards");
    let list = bench.run(&["card", "list"]).unwrap();
    let lines: Vec<&str> = list.lines().collect();
    assert_eq!(lines.len(), 6);
    assert_eq!(lines[0], "* default    Default");
    assert_eq!(lines[5], "  private    Private profile");
    // A card's code, and the card it makes.
    let code = bench.run(&["card", "code", "show-off"]).unwrap();
    let said = bench.run(&["card", "add", code.trim()]).unwrap();
    assert_eq!(
        said,
        "Added \u{201c}Show-off 2\u{201d}. To use it: ow-presence card use Show-off 2\n"
    );
    let said = bench.run(&["card", "use", "show-off", "2"]).unwrap();
    assert!(
        said.starts_with("Now using \u{201c}Show-off 2\u{201d}."),
        "{said}"
    );
    assert!(
        said.contains("level custom"),
        "said while the level isn't custom: {said}"
    );
    bench.run(&["level", "custom"]).unwrap();
    let said = bench.run(&["card", "use", "Show-off 2"]).unwrap();
    assert_eq!(said, "Now using \u{201c}Show-off 2\u{201d}.\n");
    let list = bench.run(&["card", "list"]).unwrap();
    assert_eq!(list.lines().next(), Some("* (yours)    Show-off 2"));
    assert_eq!(list.lines().count(), 7);
    let shelf = cards::read(&bench.settings());
    assert_eq!((shelf.mine.len(), &shelf.chosen), (1, &shelf.mine[0].id));
    // Removed while in use: the next one is.
    let said = bench.run(&["card", "remove", "Show-off 2"]).unwrap();
    assert_eq!(said, "Removed. Now using \u{201c}Default\u{201d}.\n");
    assert_eq!(
        bench.run(&["card", "remove", "climber"]).unwrap(),
        "Removed.\n"
    );
    assert_eq!(bench.run(&["card", "list"]).unwrap().lines().count(), 5);
    for (bad, why) in [
        (&["card", "use", "nope"][..], "no such card"),
        (&["card", "code", "nope"], "no such card"),
        (&["card", "remove", "nope"], "no such card"),
        (&["card", "remove", "default"], "the only card stays"),
        (&["card", "add", "nope"], "no card has that code"),
    ] {
        let problem = bench.run(bad).unwrap_err();
        assert!(problem.starts_with(why), "{bad:?}: {problem}");
    }
}

#[test]
fn telling() {
    let bench = Bench::new("cli-telling");
    bench.run(&["tag", "pyxee#11248"]).unwrap();
    bench.run(&["level", "full"]).unwrap();
    let log = bench.paths.data.join("Overwatch.log");
    std::fs::create_dir_all(&bench.paths.data).unwrap();
    std::fs::write(&log, "").unwrap();
    bench.run(&["log", &log.to_string_lossy()]).unwrap();
    let status = bench.run(&["status"]).unwrap();
    for line in [
        "Level:       full",
        "Card:        on",
        "BattleTag:   set",
        "Card in use: default",
        "Running:     no",
        "Log:         Chosen log: ",
    ] {
        assert!(status.contains(line), "{line}: {status}");
    }
    assert!(
        !status.contains("pyxee") && !status.contains("11248"),
        "{status}"
    );
    assert!(status.lines().any(|line| line.starts_with("Overwatch:")));
    assert!(status.lines().any(|line| line.starts_with("Discord:")));
    // Every place looked in: the one the player named is the only one then.
    let places = bench.run(&["where"]).unwrap();
    assert_eq!(places.lines().count(), 1, "{places}");
    assert!(places.starts_with("* [there]  Chosen log: "), "{places}");
    std::fs::remove_file(&log).unwrap();
    assert!(bench
        .run(&["where"])
        .unwrap()
        .starts_with("* [no log] Chosen log: "));
    assert!(bench
        .run(&["status"])
        .unwrap()
        .contains("(not written yet)"));
    assert_eq!(
        bench.run(&["--version"]).unwrap(),
        format!("ow-presence {}\n", env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(bench.run(&["--help"]).unwrap(), USAGE);
    // A path below the home folder is told without the account's name.
    let home = Path::new("/home/someone");
    assert_eq!(
        short(&home.join("a/b.log"), Some(home)),
        Path::new("~").join("a/b.log").display().to_string()
    );
    assert_eq!(
        short(Path::new("/elsewhere/b.log"), Some(home)),
        "/elsewhere/b.log"
    );
    // Nor with the name Wine gives the folder after drive_c/users, the login's, below the home folder or not.
    let below = "drive_c/users/janedoe/Documents/Overwatch/Logs/Overwatch.log";
    let told = "drive_c/users/<user>/Documents/Overwatch/Logs/Overwatch.log";
    for (prefix, shown) in [
        ("/home/someone/.wine", "~/.wine"),
        ("/mnt/games/pfx", "/mnt/games/pfx"),
    ] {
        let short = short(&Path::new(prefix).join(below), Some(home));
        assert_eq!(Path::new(&short), Path::new(shown).join(told), "{short}");
        assert!(!short.contains("janedoe"), "{short}");
    }
    // The last part is what was asked after, never a login's folder.
    for whole in [
        "/pfx/drive_c/users/Overwatch.log",
        "/pfx/drive_c/users",
        "/users/me/drive_c/a/b",
    ] {
        assert_eq!(
            Path::new(&short(Path::new(whole), Some(home))),
            Path::new(whole)
        );
    }
}

/// `status` and `where` tell a log in a Wine prefix without the login's name.
#[test]
fn telling_of_a_wine_prefix_names_nobody() {
    let bench = Bench::new("cli-prefix");
    let logs = "prefix/drive_c/users/janedoe/Documents/Overwatch/Logs";
    let log = bench.folder.path(logs).join("Overwatch.log");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, "").unwrap();
    bench.run(&["log", &log.to_string_lossy()]).unwrap();
    for command in ["status", "where"] {
        let said = bench.run(&[command]).unwrap();
        assert!(!said.contains("janedoe"), "{command}: {said}");
        let told = said.lines().find(|line| line.contains("Chosen log: "));
        let told = told.unwrap_or_else(|| panic!("{command}: {said}"));
        let shown = Path::new("drive_c")
            .join("users")
            .join("<user>")
            .join("Documents");
        assert!(
            told.contains(&*shown.to_string_lossy()),
            "{command}: {said}"
        );
        assert!(told.ends_with("Overwatch.log"), "{command}: {said}");
    }
}

/// A path that isn't text can't be kept in the settings file: said, and nothing is changed.
#[test]
fn a_log_whose_path_is_not_text() {
    #[cfg(unix)]
    let odd: OsString = {
        use std::os::unix::ffi::OsStringExt;
        OsString::from_vec(b"/tmp/\xff\xfe/Overwatch.log".to_vec())
    };
    #[cfg(windows)]
    let odd: OsString = {
        use std::os::windows::ffi::OsStringExt;
        let mut wide: Vec<u16> = r"C:\logs\".encode_utf16().collect();
        wide.push(0xD800);
        OsString::from_wide(&wide)
    };
    let bench = Bench::new("cli-odd-log");
    let named = Action::Log(Some(PathBuf::from(odd)));
    // Before any settings file, and with a log already chosen.
    for chosen in [None, Some(bench.paths.data.join("Overwatch.log"))] {
        if let Some(log) = &chosen {
            bench.run(&["log", &log.to_string_lossy()]).unwrap();
        }
        let before = std::fs::read(bench.paths.settings_file()).ok();
        let mut out = Vec::new();
        let problem = execute(&named, &bench.paths, &mut out).unwrap_err();
        assert!(problem.starts_with("that path isn't text"), "{problem}");
        assert!(out.is_empty(), "nothing is said to have been done");
        assert_eq!(std::fs::read(bench.paths.settings_file()).ok(), before);
        assert_eq!(bench.settings().log_path(), chosen);
    }
}

/// Two of the player's own cards under one name: the later one is told with its id, the one way to reach it.
#[test]
fn two_cards_of_one_name() {
    let bench = Bench::new("cli-same-name");
    let code = bench.run(&["card", "code", "show-off"]).unwrap();
    for _ in 0..3 {
        bench.run(&["card", "add", code.trim()]).unwrap();
    }
    let shelf = cards::read(&bench.settings());
    let names: Vec<&str> = shelf.mine.iter().map(|card| card.shown_name()).collect();
    assert_eq!(names, ["Show-off 2", "Show-off 2", "Show-off 2"]);
    let later = shelf.mine[1].id.clone();
    let list = bench.run(&["card", "list"]).unwrap();
    let lines: Vec<&str> = list.lines().collect();
    assert_eq!(lines[0], "  (yours)    Show-off 2");
    assert_eq!(lines[1], format!("  (yours)    Show-off 2  (id {later})"));
    assert_eq!(
        lines[2],
        format!("  (yours)    Show-off 2  (id {})", shelf.mine[2].id)
    );
    assert_eq!(lines[3], "* default    Default");
    // By the id the list tells, it is used, shared and removed.
    bench.run(&["card", "use", &later]).unwrap();
    assert_eq!(cards::read(&bench.settings()).chosen, later);
    let list = bench.run(&["card", "list"]).unwrap();
    assert_eq!(
        list.lines().nth(1),
        Some(&*format!("* (yours)    Show-off 2  (id {later})"))
    );
    let by_name = bench.run(&["card", "code", "Show-off 2"]).unwrap();
    assert_eq!(bench.run(&["card", "code", &later]).unwrap(), by_name);
    bench.run(&["card", "remove", &later]).unwrap();
    let left = cards::read(&bench.settings());
    assert_eq!(left.mine.len(), 2);
    assert!(left.mine.iter().all(|card| card.id != later));
    // A name that is another card's id reaches that card: the player's own one is told with its id too.
    let mut settings = bench.settings();
    let mut shelf = cards::read(&settings);
    shelf.mine[0].name = "main".into();
    cards::save(&mut settings, &shelf);
    settings.save().unwrap();
    let list = bench.run(&["card", "list"]).unwrap();
    // Without the mark: which one is in use after the removal isn't this test's.
    let lines: Vec<&str> = list.lines().map(|line| &line[2..]).collect();
    assert_eq!(
        lines[0],
        format!("(yours)    main  (id {})", shelf.mine[0].id)
    );
    assert_eq!(
        lines[1], "(yours)    Show-off 2",
        "the one left of that name"
    );
}

#[test]
fn export_and_erase() {
    let bench = Bench::new("cli-erase");
    bench.run(&["tag", "pyxee#11248"]).unwrap();
    let played = PlayedRun {
        start: 1_800_000_000_000,
        end: 1_800_003_600_000,
        matches: Some(4),
        slept: None,
    };
    let keep = || {
        let history = CareerHistoryStore::new(Some(bench.paths.history_file()));
        history.update(|history| history.ran(played.clone(), played.end));
        std::fs::write(bench.paths.profile_file(), "{}").unwrap();
    };
    keep();
    let file = bench.folder.path("out").join("sessions.csv");
    let said = bench.run(&["export", &file.to_string_lossy()]).unwrap();
    assert_eq!(said, format!("Sessions written to {}\n", file.display()));
    assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 2);
    // Erasing asks to be sure, and then leaves the settings.
    let problem = bench.run(&["erase"]).unwrap_err();
    assert!(
        problem.contains("--yes") && problem.contains("sessions"),
        "{problem}"
    );
    assert!(bench.paths.history_file().is_file());
    assert_eq!(bench.run(&["erase", "--yes"]).unwrap(), "Erased.\n");
    assert!(!bench.paths.history_file().exists() && !bench.paths.profile_file().exists());
    assert_eq!(bench.settings().battle_tag(), "pyxee#11248");
    // While an instance runs, it is the one to erase: asked through the settings file.
    keep();
    let running = Instance::take(&bench.paths.data).unwrap().unwrap();
    assert!(bench.run(&["status"]).unwrap().contains("Running:     yes"));
    let said = bench.run(&["erase", "--yes"]).unwrap();
    assert_eq!(said, "The running ow-presence erases it within seconds.\n");
    assert!(bench.settings().value(app::ERASE_ASKED).is_some());
    assert!(
        bench.paths.history_file().is_file(),
        "left to the one that runs"
    );
    let problem = bench.run(&["erase", "--everything", "--yes"]).unwrap_err();
    assert!(problem.contains("is running"), "{problem}");
    drop(running);
    // Everything: asked first, then every file of the program's own.
    assert!(bench
        .run(&["erase", "--everything"])
        .unwrap_err()
        .contains("--yes"));
    assert!(bench.paths.settings_file().is_file());
    assert_eq!(
        bench.run(&["erase", "--everything", "--yes"]).unwrap(),
        "Everything is forgotten.\n"
    );
    assert!(!bench.paths.settings_file().exists() && !bench.paths.history_file().exists());
    assert!(!bench.paths.data.exists() && !bench.paths.config.exists());
    assert!(file.is_file(), "what was exported is the player's own");
}
