//! What the Discord card's window would look like drawn in pure Rust (egui on OpenGL), to put beside Bunni's own.
//! A prototype: its words come from the engine (ow-presence), but it neither reads the game nor talks to Discord.
//!
//!   ow-presence-window [--light|--dark] [--page discord|customize] [--stage-light] [--inter] [--reduce-motion]
//!   ow-presence-window --shot <file.png> --page discord|customize --light|--dark --scale 1|2
//!   ow-presence-window --measure
//!
//! For pictures of the other states: --level basic|live|full|customize, --off, --phone.
//! To set beside Bunni 1.6.7.2's screenshots: --stage-light --whole-points --shadow-up (its stage and card followed the
//! page then; the pictures are laid out on whole points, and the way they were taken turned the shadows over).
//! --card-light: a light card on the dark stage, as the Swift's comments have it.

mod art;
mod draw;
mod editor;
mod fonts;
mod home;
mod measure;
mod model;
mod motion;
mod popout;
mod shot;
mod theme;
mod view;
mod window;

use model::Page;
use ow_presence::settings::PresenceLevel;
use std::path::PathBuf;

pub struct Options {
    /// None: as the system is.
    pub dark: Option<bool>,
    pub page: Page,
    pub level: PresenceLevel,
    pub off: bool,
    /// Customize with the phone's card.
    pub phone: bool,
    pub stage_follows: bool,
    pub whole_points: bool,
    pub card_light: bool,
    pub shadow_up: bool,
    pub inter: bool,
    pub reduce_motion: bool,
    pub scale: f32,
    pub shot: Option<PathBuf>,
    pub measure: bool,
}

fn options() -> Result<Options, String> {
    let mut options = Options {
        dark: None,
        page: Page::Discord,
        level: PresenceLevel::STANDARD,
        off: false,
        phone: false,
        stage_follows: false,
        whole_points: false,
        card_light: false,
        shadow_up: false,
        inter: false,
        reduce_motion: false,
        scale: 1.0,
        shot: None,
        measure: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--light" => options.dark = Some(false),
            "--dark" => options.dark = Some(true),
            "--stage-light" => options.stage_follows = true,
            "--whole-points" => options.whole_points = true,
            "--card-light" => options.card_light = true,
            "--shadow-up" => options.shadow_up = true,
            "--inter" => options.inter = true,
            "--reduce-motion" => options.reduce_motion = true,
            "--off" => options.off = true,
            "--phone" => options.phone = true,
            "--measure" => options.measure = true,
            "--shot" => options.shot = Some(value()?.into()),
            "--page" => {
                options.page = match value()?.as_str() {
                    "discord" => Page::Discord,
                    "customize" => Page::Customize,
                    other => return Err(format!("no page {other}")),
                }
            }
            "--level" => {
                options.level = match value()?.as_str() {
                    "basic" => PresenceLevel::Normal,
                    "live" => PresenceLevel::Live,
                    "full" => PresenceLevel::Full,
                    "customize" => PresenceLevel::Custom,
                    other => return Err(format!("no level {other}")),
                }
            }
            "--scale" => {
                options.scale = value()?
                    .parse()
                    .ok()
                    .filter(|scale| (0.5..=4.0).contains(scale))
                    .ok_or("--scale takes 0.5 to 4")?;
            }
            other => return Err(format!("{other} isn't known")),
        }
    }
    Ok(options)
}

fn main() {
    let result = options().and_then(|options| window::run(options).map_err(|e| e.to_string()));
    if let Err(error) = result {
        eprintln!("ow-presence-window: {error}");
        std::process::exit(1);
    }
}
