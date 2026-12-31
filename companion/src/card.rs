//! The card at Basic and Live (Swift: PresenceCard, PresenceFacts, PresenceTexts). English only. What goes to
//! Discord passes `rules::clean` first, as every card does.

use crate::rules;
use crate::tracker::{GroupVoice, PresenceState};
use crate::words::text;
use crate::Millis;
use serde_json::{json, Value};

/// Swift's `normal` and `live`; Full and Custom are not ported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Playing, and the time since the game opened.
    Basic,
    /// Adds the menus or a match, the match's timer and the group's voice.
    Live,
}

/// What each source knows, on its own: for now the game's log. The card is made from these alone, so a new source
/// only adds facts here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PresenceFacts {
    pub place: PresenceState,
    pub voice: Option<GroupVoice>,
    /// Whether the match is competitive: nothing can tell yet.
    pub competitive: Option<bool>,
}

/// The card's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresenceTexts {
    pub menu: String,
    pub r#match: String,
    /// Line 2 in the group's voice, which Discord follows with the count ("In Group Voice (3 of 5)").
    pub voice: String,
    /// The hover text of the small badge.
    pub badge: String,
    /// Where the log can't tell menus from a match: in the group's voice, or not.
    pub group: String,
    pub game: String,
}

impl PresenceTexts {
    /// With Swift's own words for `group` and `game`.
    pub fn new(menu: &str, r#match: &str, voice: &str, badge: &str) -> Self {
        Self {
            menu: menu.into(),
            r#match: r#match.into(),
            voice: voice.into(),
            badge: badge.into(),
            group: text("In Group", &[]),
            game: text("In a Match", &[]),
        }
    }

    /// The words of the app called `name` (Swift: PresenceTexts.app, with Brand.name).
    pub fn app(name: &str) -> Self {
        Self::new(
            &text("In Menus", &[]),
            &text("In a Match", &[]),
            &text("In Group Voice", &[]),
            &text("Playing on Mac with {0}", &[name]),
        )
    }
}

/// Pictures and their hover texts, off unless given. A text without its picture is never sent.
/// Swift: the card always has the Mac badge (DiscordAssets.macBadge) as its small picture, with `texts.badge` under
/// it. Here the badge is `small`, and the caller's to give.
#[derive(Clone, Debug, Default)]
pub struct Images {
    pub large: Option<String>,
    pub large_text: Option<String>,
    pub small: Option<String>,
    /// The small picture's own words; without them, the badge's.
    pub small_text: Option<String>,
}

/// Discord takes 128 characters at most in a line or a hover text (`rules::clean` applies it to every card).
pub fn fit(line: &str) -> String {
    rules::text(Some(line), rules::LINE, 0).unwrap_or_else(|| line.to_string())
}

/// Overwatch's largest group: six (6v6).
pub const LARGEST_GROUP: usize = 6;

/// The group's count for Discord ("3 of 5"): of five, the usual team, unless six are in it.
pub fn party(voice: &GroupVoice) -> Value {
    let count = voice.count.min(LARGEST_GROUP);
    json!({"id": voice.party, "size": [count, count.max(5)]})
}

/// The card at Basic and Live: Basic is what any player gets, with the badge; Live adds place, match timer and group
/// voice.
pub fn activity(
    facts: &PresenceFacts,
    level: Level,
    launched: Millis,
    texts: &PresenceTexts,
    images: &Images,
) -> Value {
    let mut card = json!({"type": 0, "timestamps": {"start": launched.div_euclid(1000)}});
    let mut assets = serde_json::Map::new();
    for (key, url, words) in [
        ("large", &images.large, images.large_text.as_deref()),
        (
            "small",
            &images.small,
            Some(images.small_text.as_deref().unwrap_or(&texts.badge)),
        ),
    ] {
        let Some(url) = url.as_deref().and_then(rules::image) else {
            continue;
        };
        assets.insert(format!("{key}_image"), json!(url));
        if let Some(words) = words {
            assets.insert(format!("{key}_text"), json!(words));
        }
    }
    if !assets.is_empty() {
        card["assets"] = Value::Object(assets);
    }
    if level == Level::Basic {
        return card;
    }
    match facts.place {
        // Menus and matches can't be told apart (voice chat off, or a group's voice): only that the game is on.
        PresenceState::Unknown => {
            if facts.voice.is_none() {
                card["details"] = json!(texts.game);
            }
        }
        PresenceState::Menu => card["details"] = json!(texts.menu),
        PresenceState::Match { since } => {
            card["details"] = json!(texts.r#match);
            card["timestamps"] = json!({"start": since.div_euclid(1000)});
        }
    }
    // The party's size is the voice chat's: the line says so, since the log never tells the group's own.
    if let Some(voice) = &facts.voice {
        card["state"] = json!(texts.voice);
        card["party"] = party(voice);
    }
    card
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAUNCHED: Millis = 1_792_000_000_000;
    const SINCE: Millis = 1_792_000_600_000;
    const BADGE: &str = "https://example.org/Discord/MacBadge.png";

    fn texts() -> PresenceTexts {
        PresenceTexts::new(
            "In Menus",
            "In a Match",
            "In Group Voice",
            "Playing on Mac with Recall",
        )
    }
    fn badge() -> Images {
        Images {
            small: Some(BADGE.into()),
            ..Images::default()
        }
    }
    fn facts(place: PresenceState, voice: Option<(usize, &str, &str)>) -> PresenceFacts {
        PresenceFacts {
            place,
            voice: voice.map(|(count, channel, party)| GroupVoice {
                count,
                channel: channel.into(),
                party: party.into(),
            }),
            competitive: None,
        }
    }
    fn live(place: PresenceState, voice: Option<(usize, &str, &str)>) -> Value {
        activity(
            &facts(place, voice),
            Level::Live,
            LAUNCHED,
            &texts(),
            &badge(),
        )
    }
    fn start(card: &Value) -> Option<i64> {
        card["timestamps"]["start"].as_i64()
    }
    fn missing(card: &Value, keys: &[&str]) -> bool {
        keys.iter().all(|key| card.get(key).is_none())
    }

    /// Swift: DiscordPresenceTests.cards.
    #[test]
    fn the_card_at_each_level() {
        let since = PresenceState::Match { since: SINCE };
        let badged = json!({"small_image": BADGE, "small_text": "Playing on Mac with Recall"});
        // Basic is what a PC player gets, whatever the log says: the game, and the time since it opened; with the
        // badge, as at every level.
        for place in [PresenceState::Unknown, PresenceState::Menu, since] {
            let card = activity(
                &facts(place, Some((3, "773141270", "a1b2"))),
                Level::Basic,
                LAUNCHED,
                &texts(),
                &badge(),
            );
            assert_eq!(card["type"], 0);
            assert_eq!(start(&card), Some(1_792_000_000));
            assert!(missing(&card, &["details", "party", "state"]));
            assert_eq!(card["assets"], badged);
        }
        // Menus and a match can't be told apart: only that the game is on (in the group's voice, its line says so).
        let unknown = live(PresenceState::Unknown, None);
        assert_eq!(unknown["details"], "In a Match");
        assert_eq!(start(&unknown), Some(1_792_000_000));
        let unknown_group = live(PresenceState::Unknown, Some((3, "P", "a")));
        assert!(missing(&unknown_group, &["details"]));
        assert_eq!(unknown_group["state"], "In Group Voice");
        let menu = live(PresenceState::Menu, None);
        assert_eq!(menu["details"], "In Menus");
        assert_eq!(start(&menu), Some(1_792_000_000));
        let matched = live(since, None);
        assert_eq!(matched["details"], "In a Match");
        assert_eq!(start(&matched), Some(1_792_000_600));
        assert!(missing(&menu, &["state", "party"]));
        // In the group's voice chat: Discord shows "In Group Voice (3 of 5)" under where the player is (nothing, when
        // the log cannot say). The party's size is the voice chat's, which the line names.
        let group = live(PresenceState::Unknown, Some((3, "773141270", "a1b2")));
        assert!(missing(&group, &["details"]));
        assert_eq!(group["state"], "In Group Voice");
        assert_eq!(group["party"], json!({"id": "a1b2", "size": [3, 5]}));
        let voiced = live(since, Some((3, "773141270", "a1b2")));
        assert_eq!(voiced["details"], "In a Match");
        assert_eq!(voiced["state"], "In Group Voice");
        assert_eq!(start(&voiced), Some(1_792_000_600));
        // Never more than six of six.
        let crowded = live(PresenceState::Menu, Some((8, "x", "c3")));
        assert_eq!(crowded["party"]["size"], json!([6, 6]));
        // The badge on every Live card; its words never use the logo's private character, which Discord off Apple's
        // systems can't draw.
        for card in [&unknown, &menu, &group, &matched] {
            assert_eq!(card["assets"], badged);
        }
        assert_eq!(crate::cli::STANDARD_APP_ID, "356875221078245376");
        assert!(!PresenceTexts::app("Recall").badge.contains('\u{F8FF}'));
        // Discord wants two characters at least in a line, and no more than 128.
        for line in [&menu["details"], &matched["details"], &group["state"]] {
            assert!((2..=128).contains(&line.as_str().unwrap().chars().count()));
        }
        // Nothing the rules would change.
        for card in [unknown, menu, group, matched, voiced, crowded] {
            assert_eq!(rules::clean(card.clone()), card);
        }
    }

    #[test]
    fn the_apps_words() {
        let words = PresenceTexts::app("Recall");
        assert_eq!(
            words,
            PresenceTexts {
                menu: "In Menus".into(),
                r#match: "In a Match".into(),
                voice: "In Group Voice".into(),
                badge: "Playing on Mac with Recall".into(),
                group: "In Group".into(),
                game: "In a Match".into(),
            }
        );
        assert_eq!(texts(), words);
        assert_eq!(
            PresenceFacts::default(),
            facts(PresenceState::Unknown, None)
        );
    }

    #[test]
    fn a_line_is_made_to_fit() {
        assert_eq!(fit(" In Menus "), "In Menus");
        assert_eq!(fit(""), "");
        let long = fit(&"é".repeat(200));
        assert_eq!(long.encode_utf16().count(), 128);
        assert!(long.ends_with('…'));
    }

    /// Swift has one picture, always there. Here they are the caller's: none, one or both.
    #[test]
    fn pictures_are_the_callers() {
        let plain = activity(
            &PresenceFacts::default(),
            Level::Basic,
            LAUNCHED,
            &texts(),
            &Images::default(),
        );
        assert_eq!(
            plain,
            json!({"type": 0, "timestamps": {"start": 1_792_000_000}})
        );
        let images = Images {
            large: Some("http://x/a.png".into()),
            large_text: Some("never sent alone".into()),
            small: Some("https://x/b.png".into()),
            small_text: Some("é".repeat(200)),
        };
        let card = activity(
            &PresenceFacts::default(),
            Level::Basic,
            LAUNCHED,
            &texts(),
            &images,
        );
        let assets = card["assets"].as_object().unwrap();
        assert_eq!(assets.len(), 2);
        assert_eq!(assets["small_image"], "https://x/b.png");
        // Its own words, cut as the rules have it once the card is sent.
        let sent = rules::clean(card);
        let words = sent["assets"]["small_text"].as_str().unwrap();
        assert!(words.ends_with('…') && words.encode_utf16().count() == 128);
        let both = Images {
            large: Some("https://x/a.png".into()),
            large_text: None,
            ..images
        };
        let card = activity(
            &PresenceFacts::default(),
            Level::Basic,
            LAUNCHED,
            &texts(),
            &both,
        );
        assert_eq!(card["assets"].as_object().unwrap().len(), 3);
    }
}
