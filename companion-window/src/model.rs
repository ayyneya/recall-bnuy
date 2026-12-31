//! What the window shows: the page, the level, the part being changed; and the card itself, made by the engine.

use ow_presence::card::{self, Images, PlayedWith, PresenceFacts, PresenceTexts};
use ow_presence::career::history::CareerHistory;
use ow_presence::design::catalog::{CardInputs, Known};
use ow_presence::design::template::DiscordCardDesign;
use ow_presence::settings::PresenceLevel;
use ow_presence::time::Calendar;
use ow_presence::tracker::{GroupVoice, PresenceState};
use ow_presence::{rules, Millis};
use serde_json::Value;

/// How long the game has been open as the window opens (42:21 with the first ticks), as Bunni's example has it.
pub const OPENED: Millis = 2_538_000;
/// How long the example's match has run.
const MATCH: Millis = 192_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Discord,
    Customize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Desktop,
    Phone,
}

/// The states the stage's chip goes through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    Menus,
    Match,
    MenusVoice,
    MatchVoice,
}

impl Scene {
    pub fn next(self) -> Self {
        match self {
            Self::Menus => Self::Match,
            Self::Match => Self::MenusVoice,
            Self::MenusVoice => Self::MatchVoice,
            Self::MatchVoice => Self::Menus,
        }
    }

    pub fn in_match(self) -> bool {
        matches!(self, Self::Match | Self::MatchVoice)
    }

    pub fn voice(self) -> bool {
        matches!(self, Self::MenusVoice | Self::MatchVoice)
    }
}

/// The card's parts, in the rail's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Image,
    Badge,
    LineOne,
    LineTwo,
    Timer,
    Buttons,
    Party,
}

impl Slot {
    pub const ALL: [Self; 7] = [
        Self::Image,
        Self::Badge,
        Self::LineOne,
        Self::LineTwo,
        Self::Timer,
        Self::Buttons,
        Self::Party,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Image => "Image",
            Self::Badge => "Badge",
            Self::LineOne => "Line 1",
            Self::LineTwo => "Line 2",
            Self::Timer => "Timer",
            Self::Buttons => "Buttons",
            Self::Party => "Party",
        }
    }

    /// The panel's line under its heading.
    pub fn about(self) -> &'static str {
        match self {
            Self::Image => {
                "The large picture. In a match it shows your player icon, or your own list."
            }
            Self::Badge => "The small circle on the image. Shows in the menus and in matches.",
            Self::LineOne => {
                "Where you are, read live from the game, and what goes in front of it."
            }
            Self::LineTwo => {
                "The second line under Overwatch. The lines in the list take turns, in this order."
            }
            Self::Timer => "Discord always shows a timer.",
            Self::Buttons => {
                "Friends see them under your card. Discord never shows you your own."
            }
            Self::Party => {
                "While you’re in the group’s voice chat. Discord can show how many are in it, never who."
            }
        }
    }
}

pub fn level_title(level: PresenceLevel) -> &'static str {
    match level {
        PresenceLevel::Normal => "Basic",
        PresenceLevel::Live => "Live",
        PresenceLevel::Full => "Full",
        PresenceLevel::Custom => "Customize",
    }
}

pub fn level_detail(level: PresenceLevel) -> &'static str {
    match level {
        PresenceLevel::Normal => "Playing Overwatch, for how long, and the Mac badge.",
        PresenceLevel::Live => {
            "Plus menus or match, a match timer, and how many are in your group’s voice."
        }
        PresenceLevel::Full => {
            "Plus your in-game name, rank, last session, and a Career Profile button."
        }
        PresenceLevel::Custom => "Pick what your card shows, part by part.",
    }
}

pub struct Model {
    pub page: Page,
    pub level: PresenceLevel,
    pub power: bool,
    pub scene: Scene,
    pub device: Device,
    pub slot: Slot,
    /// Line 2's topic, by its place among the tiles.
    pub topic: usize,
    pub scroll: f32,
    /// When the window opened.
    pub opened: Millis,
    history: CareerHistory,
    texts: PresenceTexts,
    calendar: Calendar,
}

/// The card as it's drawn: what Discord would get, read back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub line_one: Option<String>,
    pub line_two: Option<String>,
    /// Seconds since 1970.
    pub start: i64,
    pub badge: bool,
    pub buttons: Vec<String>,
}

impl Model {
    pub fn new(opened: Millis) -> Self {
        Self {
            page: Page::Discord,
            level: PresenceLevel::STANDARD,
            power: true,
            scene: Scene::Menus,
            device: Device::Desktop,
            slot: Slot::LineTwo,
            topic: 2,
            scroll: 0.0,
            opened,
            history: CareerHistory::default(),
            texts: PresenceTexts::app(Some(&PlayedWith::RECALL), true),
            calendar: Calendar::system(),
        }
    }

    /// The card at a moment, as the engine makes it for Discord, for a player with no BattleTag yet.
    pub fn card(&self, now: Millis) -> Card {
        let launched = self.opened - OPENED;
        let place = if self.scene.in_match() {
            PresenceState::Match {
                since: self.opened - MATCH,
            }
        } else {
            PresenceState::Menu
        };
        let voice = self.scene.voice().then(|| GroupVoice {
            count: 3,
            channel: "preview".into(),
            party: "preview".into(),
        });
        let level = if self.page == Page::Discord {
            self.level
        } else {
            PresenceLevel::Custom
        };
        let made = match level {
            PresenceLevel::Normal | PresenceLevel::Live => {
                let facts = PresenceFacts {
                    place,
                    voice,
                    competitive: None,
                };
                card::activity(&facts, level, launched, &self.texts, &Images::badge(true))
            }
            PresenceLevel::Full | PresenceLevel::Custom => {
                let mut inputs = CardInputs::new(
                    &self.history,
                    &self.texts,
                    &self.calendar,
                    launched,
                    now,
                    true,
                );
                inputs.place = place;
                inputs.voice = voice.as_ref();
                inputs.matches = if self.scene.in_match() { 4 } else { 3 };
                inputs.played_with = Some(PlayedWith::RECALL);
                DiscordCardDesign::standard().activity(&Known::new(inputs), Some(0))
            }
        };
        read(&rules::clean(made))
    }
}

fn read(card: &Value) -> Card {
    let line = |key: &str| card[key].as_str().map(str::to_owned);
    // Discord puts the party's size after line 2.
    let size = card["party"]["size"]
        .as_array()
        .and_then(|size| Some((size.first()?.as_i64()?, size.get(1)?.as_i64()?)));
    Card {
        line_one: line("details"),
        line_two: line("state").map(|state| match size {
            Some((count, of)) => format!("{state} ({count} of {of})"),
            None => state,
        }),
        start: card["timestamps"]["start"].as_i64().unwrap_or_default(),
        badge: card["assets"]["small_image"].is_string(),
        buttons: card["buttons"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|button| button["label"].as_str().map(str::to_owned))
            .collect(),
    }
}

/// "42:21", "1:02:03".
pub fn clock(seconds: i64) -> String {
    let (h, m, s) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}
