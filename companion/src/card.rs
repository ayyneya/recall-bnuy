//! The card at Basic and Live (Swift: PresenceCard, PresenceFacts, PresenceTexts). English only. What goes to
//! Discord passes `rules::clean` first, as every card does. Full's and Custom's card comes from its design
//! (design/activity.rs).

use crate::design::assets;
use crate::locate::Kind;
use crate::paths::Os;
use crate::rules;
use crate::settings::PresenceLevel;
use crate::tracker::{GroupVoice, PresenceState};
use crate::words::text;
use crate::Millis;
use serde_json::{json, Value};

/// What the game is played with, when there is a launcher to name: its name, and where to get it.
// Swift: always Recall there (Brand.name, Brand.repository). This app runs beside any launcher, or none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayedWith<'a> {
    pub name: &'a str,
    /// Where the card's first button leads ("Get Recall for Mac").
    pub link: &'a str,
}

impl PlayedWith<'static> {
    /// Recall, as its own card names it.
    pub const RECALL: Self = Self {
        name: assets::RECALL,
        link: assets::RECALL_REPOSITORY,
    };

    /// The launcher to name for a game found in a place of this kind: Recall on a Mac, so the card is word for
    /// word the one Recall shows. No other setup has a launcher to name yet.
    pub fn found(kind: Kind, os: Os) -> Option<Self> {
        (kind == Kind::Recall && os == Os::Mac).then_some(Self::RECALL)
    }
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

    /// The app's words (Swift: PresenceTexts.app). The badge's: "Playing on Mac with Recall" when the game is
    /// played with Recall, as Recall's own card says.
    // Swift: always with Brand.name, always on a Mac. With no launcher to name the badge says "Playing on Mac", and
    // off a Mac it has no words at all.
    pub fn app(played_with: Option<&PlayedWith>, mac: bool) -> Self {
        let badge = match played_with {
            _ if !mac => String::new(),
            Some(with) => text("Playing on Mac with {0}", &[with.name]),
            None => text("Playing on Mac", &[]),
        };
        Self::new(
            &text("In Menus", &[]),
            &text("In a Match", &[]),
            &text("In Group Voice", &[]),
            &badge,
        )
    }
}

/// Pictures and their hover texts, off unless given. A text without its picture is never sent.
/// Swift: the card always has the Mac badge (DiscordAssets.macBadge) as its small picture, with `texts.badge` under
/// it. Here the badge is `small`, and the caller's to give (`Images::badge`: only a Mac has the Mac's badge).
#[derive(Clone, Debug, Default)]
pub struct Images {
    pub large: Option<String>,
    pub large_text: Option<String>,
    pub small: Option<String>,
    /// The small picture's own words; without them, the badge's.
    pub small_text: Option<String>,
}

impl Images {
    /// The card's pictures at Basic and Live: the Mac badge on a Mac, none elsewhere.
    pub fn badge(mac: bool) -> Self {
        Self {
            small: mac.then(|| assets::MAC_BADGE.to_string()),
            ..Self::default()
        }
    }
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
    level: PresenceLevel,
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
        // Swift: the badge always has words. Without any (off a Mac) none are sent.
        if let Some(words) = words.filter(|words| !words.is_empty()) {
            assets.insert(format!("{key}_text"), json!(words));
        }
    }
    if !assets.is_empty() {
        card["assets"] = Value::Object(assets);
    }
    // Full and Custom have their own card; asked here, they get Live's.
    if level == PresenceLevel::Normal {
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
            PresenceLevel::Live,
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
                PresenceLevel::Normal,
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
        assert_eq!(
            crate::settings::STANDARD_APPLICATION_ID,
            "356875221078245376"
        );
        let recall = PresenceTexts::app(Some(&PlayedWith::RECALL), true);
        assert!(!recall.badge.contains('\u{F8FF}'));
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
        let words = PresenceTexts::app(Some(&PlayedWith::RECALL), true);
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

    /// Swift names Recall on every card. Here only a game played with Recall on a Mac does.
    #[test]
    fn who_the_game_is_played_with() {
        assert_eq!(
            PlayedWith::found(Kind::Recall, Os::Mac),
            Some(PlayedWith {
                name: "Recall",
                link: "https://github.com/AsherJN/recall"
            })
        );
        for (kind, os) in [
            (Kind::Recall, Os::Linux),
            (Kind::Recall, Os::Windows),
            (Kind::CrossOver, Os::Mac),
            (Kind::Chosen, Os::Mac),
            (Kind::Steam, Os::Linux),
            (Kind::Windows, Os::Windows),
        ] {
            assert_eq!(PlayedWith::found(kind, os), None, "{kind:?} {os:?}");
        }
        let hover = |with: Option<&PlayedWith>, mac| PresenceTexts::app(with, mac).badge;
        assert_eq!(
            hover(Some(&PlayedWith::RECALL), true),
            "Playing on Mac with Recall"
        );
        assert_eq!(hover(None, true), "Playing on Mac");
        assert_eq!(hover(None, false), "");
        assert_eq!(hover(Some(&PlayedWith::RECALL), false), "");
        // The Mac badge at Basic and Live: with its words on a Mac, and no picture at all elsewhere.
        let card = |with: Option<&PlayedWith>, mac| {
            activity(
                &PresenceFacts::default(),
                PresenceLevel::Normal,
                LAUNCHED,
                &PresenceTexts::app(with, mac),
                &Images::badge(mac),
            )
        };
        let swift = card(Some(&PlayedWith::RECALL), true);
        assert_eq!(
            swift["assets"],
            json!({"small_image": assets::MAC_BADGE, "small_text": "Playing on Mac with Recall"})
        );
        assert_eq!(card(None, true)["assets"]["small_text"], "Playing on Mac");
        assert!(card(None, false).get("assets").is_none());
        // A picture of the caller's with no words has none sent.
        let wordless = activity(
            &PresenceFacts::default(),
            PresenceLevel::Normal,
            LAUNCHED,
            &PresenceTexts::app(None, false),
            &badge(),
        );
        assert_eq!(wordless["assets"], json!({"small_image": BADGE}));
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
            PresenceLevel::Normal,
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
            PresenceLevel::Normal,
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
            PresenceLevel::Normal,
            LAUNCHED,
            &texts(),
            &both,
        );
        assert_eq!(card["assets"].as_object().unwrap().len(), 3);
    }
}
