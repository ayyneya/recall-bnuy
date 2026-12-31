//! The command line, read by hand: a few options don't need a crate.

use crate::card::{Images, Level};
use crate::rules;
use std::ffi::OsString;
use std::path::PathBuf;

/// Blizzard's Overwatch listing, so the card reads "Playing Overwatch" (Swift: DiscordAssets.standardID).
pub const STANDARD_APP_ID: &str = "356875221078245376";

pub const USAGE: &str = "\
Shows Overwatch in Discord while the game runs.

Usage: ow-presence [options]

  --level basic|live   basic: playing, and for how long
                       live: also menus or match, match timer, group voice (default)
  --log <file>         Overwatch.log, instead of looking for it
  --recall-root <dir>  Recall's data folder, when it isn't the default one
  --app-id <digits>    the Discord application the card runs under
  --large-image <url>  pictures (https), off unless given; each may have a hover text:
  --small-image <url>  --large-text <text>, --small-text <text>
  --dry-run            print each activity as a line of JSON instead of telling Discord
                       (null: the card is taken down)
  --verbose            log events and state changes to stderr
  --help, --version

Ctrl-C takes the card down and quits.
";

#[derive(Debug)]
pub struct Options {
    pub level: Level,
    pub log: Option<PathBuf>,
    pub recall_root: Option<PathBuf>,
    pub app_id: String,
    pub images: Images,
    pub dry_run: bool,
    pub verbose: bool,
    /// For the tests, not in the help: the game counts as running, opened at an unknown time.
    pub assume_running: bool,
}

#[derive(Debug)]
pub enum Parsed {
    Run(Options),
    Help,
    Version,
}

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Parsed, String> {
    let mut options = Options {
        level: Level::Live,
        log: None,
        recall_root: None,
        app_id: STANDARD_APP_ID.into(),
        images: Images::default(),
        dry_run: false,
        verbose: false,
        assume_running: false,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        // Both "--log file" and "--log=file".
        let arg = match arg.into_string() {
            Ok(text) => text,
            Err(raw) => return Err(format!("not an option: {}", raw.to_string_lossy())),
        };
        let (name, mut inline) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(OsString::from(value))),
            None => (arg.as_str(), None),
        };
        let mut value = || {
            inline
                .take()
                .or_else(|| args.next())
                .filter(|v| !v.is_empty())
                .ok_or(format!("{name} needs a value"))
        };
        let text = |v: OsString| {
            v.into_string()
                .map_err(|_| format!("{name}: not readable text"))
        };
        let image = |v: String| {
            rules::image(&v).is_some().then_some(v).ok_or(format!(
                "{name} takes an https address of 300 characters at most"
            ))
        };
        match name {
            "--level" => {
                options.level = match text(value()?)?.as_str() {
                    "basic" => Level::Basic,
                    "live" => Level::Live,
                    other => return Err(format!("--level is basic or live, not {other}")),
                }
            }
            "--log" => options.log = Some(value()?.into()),
            "--recall-root" => options.recall_root = Some(value()?.into()),
            "--app-id" => {
                options.app_id = text(value()?)?;
                if !(17..=20).contains(&options.app_id.len())
                    || !options.app_id.bytes().all(|b| b.is_ascii_digit())
                {
                    return Err("--app-id takes 17 to 20 digits".into());
                }
            }
            "--large-image" => options.images.large = Some(image(text(value()?)?)?),
            "--small-image" => options.images.small = Some(image(text(value()?)?)?),
            "--large-text" => options.images.large_text = Some(text(value()?)?),
            "--small-text" => options.images.small_text = Some(text(value()?)?),
            "--dry-run" => options.dry_run = true,
            "--verbose" => options.verbose = true,
            "--assume-running" => options.assume_running = true,
            "--help" | "-h" => return Ok(Parsed::Help),
            "--version" => return Ok(Parsed::Version),
            _ => return Err(format!("not an option: {arg}")),
        }
        if inline.is_some() {
            return Err(format!("{name} takes no value"));
        }
    }
    Ok(Parsed::Run(options))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Result<Options, String> {
        match parse(args.iter().map(OsString::from))? {
            Parsed::Run(options) => Ok(options),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn options() {
        let plain = run(&[]).unwrap();
        assert_eq!(
            (plain.level, plain.app_id.as_str()),
            (Level::Live, STANDARD_APP_ID)
        );
        let all = run(&["--level=basic", "--log", "/a b/O.log", "--dry-run"]).unwrap();
        assert_eq!(all.level, Level::Basic);
        assert_eq!(all.log, Some("/a b/O.log".into()));
        assert!(all.dry_run && !all.verbose);
        for bad in [
            &["--level", "full"][..],
            &["--log"],
            &["--app-id", "12"],
            &["--dry-run=yes"],
            &["--small-image", "http://x/a.png"],
            &["log"],
        ] {
            assert!(run(bad).is_err(), "{bad:?}");
        }
    }
}
