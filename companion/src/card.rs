//! The card (Swift: PresenceCard at Normal and Live, PresenceTexts, DiscordRules). English only.

use crate::tracker::{GroupVoice, PresenceState};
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

const MENU: &str = "In Menus";
const MATCH: &str = "In a Match";
/// Discord follows it with the count: "In Group Voice (3 of 5)".
const VOICE: &str = "In Group Voice";
/// Where the log can't tell menus from a match. Recall's words for it are the match's too (PresenceTexts.game).
const GAME: &str = "In a Match";
/// Overwatch's largest group: six (6v6).
const LARGEST_GROUP: usize = 6;

/// Pictures and their hover texts, off unless given. A text without its picture is never sent.
#[derive(Clone, Debug, Default)]
pub struct Images {
    pub large: Option<String>,
    pub large_text: Option<String>,
    pub small: Option<String>,
    pub small_text: Option<String>,
}

pub fn activity(
    place: PresenceState,
    voice: Option<&GroupVoice>,
    level: Level,
    launched: Millis,
    images: &Images,
) -> Value {
    let mut card = json!({"type": 0, "timestamps": {"start": launched.div_euclid(1000)}});
    let mut assets = serde_json::Map::new();
    for (key, url, words) in [
        ("large", &images.large, &images.large_text),
        ("small", &images.small, &images.small_text),
    ] {
        let Some(url) = url.as_deref().filter(|u| fits_as_image(u)) else {
            continue;
        };
        assets.insert(format!("{key}_image"), json!(url));
        if let Some(words) = words.as_deref().and_then(|t| clean_text(t, 128)) {
            assets.insert(format!("{key}_text"), json!(words));
        }
    }
    if !assets.is_empty() {
        card["assets"] = Value::Object(assets);
    }
    if level == Level::Basic {
        return card;
    }
    match place {
        PresenceState::Unknown => {
            if voice.is_none() {
                card["details"] = json!(GAME);
            }
        }
        PresenceState::Menu => card["details"] = json!(MENU),
        PresenceState::Match { since } => {
            card["details"] = json!(MATCH);
            card["timestamps"] = json!({"start": since.div_euclid(1000)});
        }
    }
    // The party's size is the voice chat's: the line says so, since the log never tells the group's own.
    if let Some(voice) = voice {
        let count = voice.count.min(LARGEST_GROUP);
        card["state"] = json!(VOICE);
        card["party"] = json!({"id": voice.party, "size": [count, count.max(5)]});
    }
    card
}

/// A picture Discord loads itself: https, 300 characters at most.
pub fn fits_as_image(url: &str) -> bool {
    url.starts_with("https://") && url.encode_utf16().count() <= 300
}

/// Trimmed, without control or direction characters, cut with "…"; none when under Discord's two characters. Swift
/// cuts at a whole grapheme; this cuts at a whole code point (only the hover texts given on the command line are ever
/// long).
fn clean_text(value: &str, limit: usize) -> Option<String> {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}' | '\u{200c}' | '\u{200e}' | '\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let kept: String = value.chars().filter(|c| !hidden(*c)).collect();
    let mut text = kept.trim().to_string();
    if text.encode_utf16().count() > limit {
        let mut units = 1;
        let cut: String = text
            .chars()
            .take_while(|c| {
                units += c.len_utf16();
                units <= limit
            })
            .collect();
        text = format!("{}…", cut.trim_end());
    }
    (text.encode_utf16().count() >= 2).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAUNCHED: Millis = 1_792_000_000_000;
    const SINCE: Millis = 1_792_000_600_000;

    fn voice(count: usize) -> GroupVoice {
        GroupVoice {
            count,
            party: "a1b2".into(),
        }
    }
    fn live(place: PresenceState, group: Option<usize>) -> Value {
        activity(
            place,
            group.map(voice).as_ref(),
            Level::Live,
            LAUNCHED,
            &Images::default(),
        )
    }

    #[test]
    fn basic_says_only_playing() {
        for place in [
            PresenceState::Unknown,
            PresenceState::Menu,
            PresenceState::Match { since: SINCE },
        ] {
            assert_eq!(
                activity(
                    place,
                    Some(&voice(3)),
                    Level::Basic,
                    LAUNCHED,
                    &Images::default()
                ),
                json!({"type": 0, "timestamps": {"start": 1_792_000_000}})
            );
        }
    }

    #[test]
    fn live_adds_place_timer_and_voice() {
        let start = |s: i64| json!({"start": s});
        assert_eq!(
            live(PresenceState::Unknown, None),
            json!({"type": 0, "timestamps": start(1_792_000_000), "details": "In a Match"})
        );
        assert_eq!(
            live(PresenceState::Menu, None),
            json!({"type": 0, "timestamps": start(1_792_000_000), "details": "In Menus"})
        );
        assert_eq!(
            live(PresenceState::Match { since: SINCE }, None),
            json!({"type": 0, "timestamps": start(1_792_000_600), "details": "In a Match"})
        );
        let party = json!({"id": "a1b2", "size": [3, 5]});
        assert_eq!(
            live(PresenceState::Unknown, Some(3)),
            json!({"type": 0, "timestamps": start(1_792_000_000), "state": "In Group Voice", "party": party})
        );
        assert_eq!(
            live(PresenceState::Match { since: SINCE }, Some(3)),
            json!({"type": 0, "timestamps": start(1_792_000_600), "details": "In a Match", "state": "In Group Voice", "party": party})
        );
        assert_eq!(
            live(PresenceState::Menu, Some(8))["party"]["size"],
            json!([6, 6])
        );
    }

    #[test]
    fn images_follow_discords_rules() {
        let long = "é".repeat(200);
        let images = Images {
            large: Some("http://x/a.png".into()),
            large_text: Some("never sent alone".into()),
            small: Some("https://x/b.png".into()),
            small_text: Some(long),
        };
        let card = activity(PresenceState::Menu, None, Level::Basic, LAUNCHED, &images);
        let assets = card["assets"].as_object().unwrap();
        assert_eq!(assets.len(), 2);
        let text = assets["small_text"].as_str().unwrap();
        assert!(text.ends_with('…') && text.encode_utf16().count() == 128);
        assert_eq!(clean_text("a\u{202e}b\u{7}c", 128).as_deref(), Some("abc"));
        assert_eq!(clean_text(" x ", 128), None);
    }
}
