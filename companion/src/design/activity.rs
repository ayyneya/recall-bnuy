//! The card Discord gets from a design, at Full and Custom (Swift: DiscordCardDesign.activity, Shown and nextTurn,
//! in DiscordCardTemplate.swift). The card comes out raw: what is sent passes `rules::clean` first, as every card
//! does.

use super::assets;
use super::catalog::{characters, CardImage, Known};
use super::template::{
    CardBadge, CardPicture, CardPiece, CardTimer, DiscordCardDesign, LineOne, PartyChoice,
};
use crate::card::{fit, party};
use crate::tracker::PresenceState;
use crate::words::text;
use crate::Millis;
use serde_json::{json, Map, Value};
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;

/// What each list has to show at this moment, in its order: the items with nothing to say are left out.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown<'d, 'a> {
    pub line_one: Vec<Option<Cow<'a, str>>>,
    pub line_two: Vec<(&'d CardPiece, String)>,
    /// None is Overwatch's own picture: the turn sends none, and Discord shows the game's icon.
    pub pictures: Vec<Option<CardImage>>,
    // Swift: never empty there (the Mac badge when nothing else shows). Off a Mac that badge shows nothing, and
    // the list can be empty.
    pub badges: Vec<CardBadge>,
    /// Where those pictures and badges are in the card's own lists (the editor marks them).
    pub picture_places: Vec<usize>,
    pub badge_places: Vec<usize>,
}

impl<'d, 'a> Shown<'d, 'a> {
    pub fn new(design: &'d DiscordCardDesign, i: &Known<'a>, turn: i64) -> Self {
        let rank = design.rank;
        let one = |item: &LineOne| match (item, &design.phrase) {
            (LineOne::Phrase, Some(phrase)) => {
                let said = i.phrase(phrase, rank).map(Cow::Owned);
                said.or_else(|| i.name().map(Cow::Borrowed))
            }
            _ => i.line_one(*item, rank),
        };
        let line_one = if design.line_one.is_empty() {
            vec![None]
        } else {
            design.line_one.iter().map(one).collect()
        };
        let lines = design.line_two.iter().filter_map(|line| {
            if i.in_match() && !(line.in_match && line.piece.safe_in_match()) {
                return None;
            }
            // Menus or a match, unknown: past results only, nothing that would read as this game's.
            if i.unsure() && !line.piece.safe_when_unsure() {
                return None;
            }
            let mut said = line.piece.text(i, rank)?;
            let second = line.second.as_ref();
            let second = second.filter(|second| !i.in_match() || second.safe_in_match());
            if let Some(more) = second.and_then(|second| second.text(i, rank)) {
                said.push_str(" · ");
                said.push_str(&more);
            }
            Some((&line.piece, said))
        });
        // Every picture takes its turn, in the menus and in a match alike; Overwatch's own as none.
        let own = design.pictures.iter().flatten().enumerate();
        let own = own.filter_map(|(place, picture)| match picture {
            CardPicture::Overwatch => Some((place, None)),
            picture => Some((place, Some(picture.image(i, rank, turn)?))),
        });
        let (picture_places, pictures) = own.unzip();
        // The rank in the badge's place, in the menus and in a match alike.
        let ranked = i.rank(rank).is_some();
        let says = |badge: &CardBadge| match badge {
            CardBadge::Rank => ranked,
            // Swift: always there. Only a Mac has the Mac's badge to show.
            CardBadge::Mac => i.mac,
            CardBadge::Recall => true,
        };
        let badges = design.badges.iter().enumerate();
        let (badge_places, mut badges): (Vec<usize>, Vec<CardBadge>) =
            badges.filter(|(_, badge)| says(badge)).unzip();
        if badges.is_empty() && i.mac {
            let listed = |badge| design.badges.contains(&badge);
            let app = listed(CardBadge::Recall) && !listed(CardBadge::Mac);
            badges.push(if app {
                CardBadge::Recall
            } else {
                CardBadge::Mac
            });
        }
        Self {
            line_one,
            line_two: lines.collect(),
            pictures,
            badges,
            picture_places,
            badge_places,
        }
    }
}

/// A list's item at a turn; none of an empty list.
fn pick<T>(list: &[T], turn: i64) -> Option<&T> {
    let count = i64::try_from(list.len()).ok().filter(|count| *count > 0)?;
    list.get(usize::try_from(turn.rem_euclid(count)).ok()?)
}

/// The same, taken out of the list.
fn take<T>(mut list: Vec<T>, turn: i64) -> Option<T> {
    let count = i64::try_from(list.len()).ok().filter(|count| *count > 0)?;
    let at = usize::try_from(turn.rem_euclid(count)).ok()?;
    Some(list.swap_remove(at))
}

/// A label's first 32 characters, as Discord takes it.
fn label(words: &str) -> String {
    words.graphemes(true).take(32).collect()
}

impl DiscordCardDesign {
    /// When the next turn starts, if anything would change then (some list has more than one item to show).
    pub fn next_turn(&self, i: &Known<'_>) -> Option<Millis> {
        let turn = self.turn(i.now);
        let shown = Shown::new(self, i, turn);
        // The top heroes take turns within their one picture.
        let heroes = || {
            if !i.menus() || i.top_heroes().len() <= 1 {
                return false;
            }
            match &self.pictures {
                Some(pictures) => pictures.contains(&CardPicture::TopHeroes),
                None => {
                    let first = shown.line_two.first().map(|(piece, _)| *piece);
                    let first = first.unwrap_or(&CardPiece::Highlights);
                    first.picture(i, self.rank) == CardPicture::TopHeroes
                }
            }
        };
        let turns = shown.line_one.len() > 1
            || shown.line_two.len() > 1
            || shown.pictures.len() > 1
            || shown.badges.len() > 1
            || heroes();
        let next = turn.saturating_add(1).saturating_mul(self.turn_seconds());
        turns.then(|| next.saturating_mul(1_000))
    }

    /// The card Discord gets (SET_ACTIVITY), at Full and Custom; a preview can hold it at a turn.
    pub fn activity(&self, i: &Known<'_>, held: Option<i64>) -> Value {
        let turn = held.unwrap_or_else(|| self.turn(i.now));
        let shown = Shown::new(self, i, turn);
        let texts = i.texts;
        let start = match i.place {
            PresenceState::Match { since } if self.timer == CardTimer::Match => since,
            _ => i.launched,
        };
        let mut card = Map::new();
        card.insert("type".into(), json!(0));
        card.insert(
            "timestamps".into(),
            json!({"start": start.div_euclid(1_000)}),
        );
        let place = match (i.place, i.voice) {
            (PresenceState::Menu, _) => &texts.menu,
            (PresenceState::Match { .. }, _) => &texts.r#match,
            (PresenceState::Unknown, Some(_)) => &texts.group,
            (PresenceState::Unknown, None) => &texts.game,
        };
        let line = take(shown.line_two, turn);
        // Line 1 never says what Line 2 says ("Tank ↑ Emerald 1" twice): the name in its place.
        let mut lead = pick(&shown.line_one, turn).and_then(|lead| lead.as_deref());
        if let (Some(said), Some((_, state))) = (lead, &line) {
            if Some(said) != i.name() && state.starts_with(said) {
                lead = i.name();
            }
        }
        let one = match lead {
            Some(lead) => format!("{lead} · {place}"),
            None => place.clone(),
        };
        if characters(&one) >= 2 {
            card.insert("details".into(), fit(&one).into());
        }
        // Line 2, or the group's voice chat in its place, with Discord's own count after it.
        let (piece, mut state) = line.unzip();
        if let Some(voice) = i.voice.filter(|_| self.party != PartyChoice::NoCount) {
            if self.party == PartyChoice::SayVoice || state.is_none() {
                state = Some(texts.voice.clone());
            }
            card.insert("party".into(), party(voice));
        }
        if let Some(state) = state.filter(|state| characters(state) >= 2) {
            card.insert("state".into(), fit(&state).into());
        }
        let mut pictures = Map::new();
        // The large picture: Line 2's, or the next in its own list. Outside the menus only the player's icon.
        let picture = match &self.pictures {
            Some(_) => take(shown.pictures, turn).flatten(),
            None if i.menus() => {
                let piece = piece.unwrap_or(&CardPiece::Highlights);
                piece.image(i, self.rank, turn)
            }
            None => CardPicture::PlayerIcon.image(i, self.rank, turn),
        };
        let button = self
            .button
            .and_then(|button| i.button(button, picture.as_ref()));
        // One picture never shows twice: with the rank's emblem large, the badge is the Mac's.
        let large = picture.as_ref().map(|picture| picture.url.as_str());
        let badge = pick(&shown.badges, turn).copied();
        let emblem = i.rank(self.rank).filter(|_| badge == Some(CardBadge::Rank));
        let small = match emblem.filter(|rank| Some(rank.icon.as_str()) != large) {
            Some(rank) => {
                let mut all: Vec<String> =
                    i.all_ranks().into_iter().map(|(_, text)| text).collect();
                // Swift: the badge always has words there. A caller with none adds none.
                if !texts.badge.is_empty() {
                    all.push(texts.badge.clone());
                }
                Some((rank.icon.as_str(), fit(&all.join(" · "))))
            }
            None if badge == Some(CardBadge::Recall) => Some((assets::BADGE, texts.badge.clone())),
            // Swift: the Mac's badge whatever the computer. Off a Mac it shows nothing.
            None => i.mac.then(|| (assets::MAC_BADGE, texts.badge.clone())),
        };
        if let Some(picture) = picture {
            pictures.insert("large_image".into(), picture.url.into());
            if let Some(hover) = picture.hover.filter(|hover| characters(hover) >= 2) {
                pictures.insert("large_text".into(), fit(&hover).into());
            }
        }
        if let Some((image, hover)) = small {
            pictures.insert("small_image".into(), image.into());
            // Swift: the badge always has words there. Without any (off a Mac) none are sent.
            if !hover.is_empty() {
                pictures.insert("small_text".into(), hover.into());
            }
        }
        // Swift: always has the badge at least. With nothing to show, there are no assets.
        if !pictures.is_empty() {
            card.insert("assets".into(), pictures.into());
        }
        // The launcher's own button first, always ("for Mac" says what it is); Discord shows buttons to everyone
        // but the player.
        // Swift: always "Get Recall for Mac", to Recall's repository. Here it names what the game is played with
        // (word for word Swift's when that is Recall on a Mac); with no launcher to name there is no first button,
        // and off a Mac it wouldn't say "for Mac".
        let mut buttons = Vec::new();
        if let Some(with) = i.played_with {
            let get = if i.mac {
                text("Get {0} for Mac", &[with.name])
            } else {
                text("Get {0}", &[with.name])
            };
            buttons.push(json!({"label": label(&get), "url": with.link}));
        }
        if let Some((words, url)) = button {
            buttons.push(json!({"label": label(&words), "url": url}));
        }
        // Swift: always has the first button at least. With none at all, the card has no buttons.
        if !buttons.is_empty() {
            card.insert("buttons".into(), buttons.into());
        }
        card.into()
    }
}

/// Swift: tests/DiscordCardTests.swift, the card itself: Full's card in the menus, in a match and in the group's
/// voice, the lists taking turns, the designs, and what every card promises. design/catalog.rs has the made-up
/// player.
#[cfg(test)]
mod tests {
    use super::super::assets::{MAC_BADGE, RECALL, RECALL_REPOSITORY, RECALL_REPOSITORY_PATH};
    use super::super::catalog::tests::{
        at, day, history, in_match, profile, rank, record, run, scene, sixes_only, times,
        with_history, with_profile, Scene,
    };
    use super::super::code::tests::{random_design, Dice};
    use super::super::template::{
        BestLine, CardArt, CardLine, CardMoment, CareerPeriod, HeroLine, LinePhrase, PhraseBlank,
        PhraseWords, RankLine, RecordMode, SecondButton, TitleLine, TonightLine,
    };
    use super::*;
    use crate::card::{PlayedWith, PresenceTexts};
    use crate::career::history::CareerHistory;
    use crate::career::model::{CareerCard, LastSession, Role, Tally, COMPETITIVE};
    use crate::rules;
    use crate::tracker::GroupVoice;
    use std::collections::HashSet;
    use CardPiece::{Best, Hero, Moment, Rank, Title, Tonight};
    use CareerPeriod::{Last, Week};
    use RecordMode::{Both, Competitive};

    fn standard() -> DiscordCardDesign {
        DiscordCardDesign::standard().clone()
    }
    /// A design of the tests' own, with these lines.
    fn with_lines<const N: usize>(id: &str, pieces: [CardPiece; N]) -> DiscordCardDesign {
        DiscordCardDesign {
            line_two: pieces.into_iter().map(CardLine::new).collect(),
            ..DiscordCardDesign::new(id, "")
        }
    }
    fn card(design: &DiscordCardDesign, scene: &Scene) -> Value {
        design.activity(&scene.known(), None)
    }
    fn details(card: &Value) -> Option<&str> {
        card["details"].as_str()
    }
    fn state(card: &Value) -> Option<&str> {
        card["state"].as_str()
    }
    fn asset<'c>(card: &'c Value, key: &str) -> Option<&'c str> {
        card["assets"][key].as_str()
    }
    fn start(card: &Value) -> Option<i64> {
        card["timestamps"]["start"].as_i64()
    }
    fn buttons(card: &Value) -> Vec<(&str, &str)> {
        let all = card["buttons"].as_array().map_or(&[][..], Vec::as_slice);
        fn pair(button: &Value) -> (Option<&str>, Option<&str>) {
            (button["label"].as_str(), button["url"].as_str())
        }
        all.iter()
            .map(|button| match pair(button) {
                (Some(label), Some(url)) => (label, url),
                _ => panic!("{button}"),
            })
            .collect()
    }
    fn voice(count: usize, party: &str) -> Option<GroupVoice> {
        Some(GroupVoice {
            count,
            channel: "P".into(),
            party: party.into(),
        })
    }
    fn hours() -> CardPiece {
        Hero(None, HeroLine::Hours)
    }
    /// Swift's own strings: its tests' game is played with Recall, as the fixtures' is.
    fn badge_words() -> String {
        "Playing on Mac with Recall".to_string()
    }
    fn get_button() -> (String, &'static str) {
        (
            "Get Recall for Mac".to_string(),
            "https://github.com/AsherJN/recall",
        )
    }
    fn unknown() -> Scene {
        Scene {
            place: PresenceState::Unknown,
            ..scene()
        }
    }
    fn playing(matches: i64) -> Scene {
        Scene {
            place: in_match(),
            matches,
            ..scene()
        }
    }
    fn private(matches: i64) -> Scene {
        Scene {
            profile: None,
            matches,
            ..scene()
        }
    }

    // Swift: DiscordCardTests.defaultCard.

    #[test]
    fn fulls_card_in_the_menus() {
        let design = standard();
        // Something just happened: the rank moved in today's session. Highlights' picture is the rank that moved,
        // as a Rank change line's is, and the badge is then the Mac's (one picture never shows twice).
        let shown = card(&design, &scene());
        assert_eq!(details(&shown), Some("pyxee · In Menus"));
        assert_eq!(state(&shown), Some("Tank ↑ Emerald 1"));
        assert_eq!(asset(&shown, "large_image"), Some("https://x/emerald.png"));
        assert_eq!(asset(&shown, "large_text"), Some("Tank: Emerald 1"));
        let mut news = standard();
        news.line_two = vec![CardLine::new(Moment(CardMoment::RankChange))];
        assert_eq!(card(&news, &scene())["assets"], shown["assets"]);
        assert_eq!(asset(&shown, "small_image"), Some(MAC_BADGE));
        assert_eq!(asset(&shown, "small_text"), Some(&*badge_words()));
        // With the last session's hero large, the badge is the rank, its hover every role's.
        let mut hero = standard();
        hero.line_two = vec![CardLine::new(record(Last, Both, false))];
        let with_hero = card(&hero, &scene());
        assert_eq!(
            asset(&with_hero, "large_image"),
            Some("https://x/widow.png")
        );
        assert_eq!(
            asset(&with_hero, "small_image"),
            Some("https://x/emerald.png")
        );
        let every_role = format!("Tank ↑ Emerald 1 · 6v6 Emerald 1 · {}", badge_words());
        assert_eq!(asset(&with_hero, "small_text"), Some(&*every_role));
        assert_eq!(start(&shown), Some(day(28, 19.0) / 1000));
        let get = get_button();
        let career = "https://overwatch.blizzard.com/en-us/career/pyxee-11248/";
        assert_eq!(
            buttons(&shown),
            [(&*get.0, get.1), ("Career Profile", career)]
        );
    }

    #[test]
    fn fulls_card_after_the_news() {
        let design = standard();
        // A game since, on a later night: the last session, with its hero and what was done on all heroes.
        let mut tomorrow = Scene {
            launched: day(29, 19.0),
            now: day(29, 20.0),
            ..scene()
        };
        let runs = &mut tomorrow.history.runs;
        runs.push(run(day(28, 15.0), day(28, 17.0), 4));
        let shown = card(&design, &tomorrow);
        assert_eq!(state(&shown), Some("Last night · Comp 1–0 · 1 other"));
        assert_eq!(asset(&shown, "large_image"), Some("https://x/widow.png"));
        let hover = "Most played last session: Widowmaker · All heroes: 31 eliminations, 7 deaths, 10,623 damage";
        assert_eq!(asset(&shown, "large_text"), Some(hover));
        // A profile kept from before the history (an earlier version): its last session still shows.
        let before = with_history(CareerHistory::default());
        assert_eq!(
            state(&card(&design, &before)),
            Some("Last · Comp 1–0 · 1 other")
        );
        // The first look, with no session yet: all-time; no profile: tonight's matches, the BattleTag's name, the
        // Mac badge.
        let mut first = with_history(CareerHistory::default());
        let seen = first.profile.as_mut().unwrap();
        (seen.last, seen.hero) = (None, None);
        let shown = card(&design, &first);
        assert_eq!(state(&shown), Some("This season · Comp 46–52"));
        assert_eq!(asset(&shown, "large_image"), Some("https://x/avatar.png"));
        assert_eq!(asset(&shown, "large_text"), Some("pyxee · :3"));
        let shown = card(&design, &with_profile(None));
        assert_eq!(details(&shown), Some("pyxee · In Menus"));
        assert_eq!(state(&shown), Some("2 matches tonight"));
        assert_eq!(asset(&shown, "large_image"), None);
        assert_eq!(asset(&shown, "small_image"), Some(MAC_BADGE));
        assert_eq!(asset(&shown, "small_text"), Some(&*badge_words()));
        assert_eq!(buttons(&shown).len(), 1);
        // No match yet tonight: the nights played instead.
        assert_eq!(state(&card(&design, &private(0))), Some("3 days in a row"));
        let nothing = Scene {
            history: CareerHistory::default(),
            ..private(0)
        };
        assert_eq!(state(&card(&design, &nothing)), None);
    }

    #[test]
    fn fulls_card_where_the_log_cannot_tell() {
        // "In a Match", or "In Group" in the group's voice; past results only (no news, no rank lines), the
        // player's icon as the only picture, and the rank badge.
        let design = standard();
        let shown = card(&design, &unknown());
        assert_eq!(details(&shown), Some("pyxee · In a Match"));
        assert_eq!(state(&shown), Some("Earlier today · Comp 1–0 · 1 other"));
        assert_eq!(asset(&shown, "large_image"), Some("https://x/avatar.png"));
        assert_eq!(asset(&shown, "small_image"), Some("https://x/emerald.png"));
        let mut grouped = standard();
        grouped.party = PartyChoice::AddCount;
        let in_group = Scene {
            voice: voice(3, "p"),
            ..unknown()
        };
        assert_eq!(
            details(&card(&grouped, &in_group)),
            Some("pyxee · In Group")
        );
        let mut ranked = with_lines::<2>(
            "r",
            [Rank(RankLine::Current), record(Week, Competitive, false)],
        );
        ranked.line_one = vec![LineOne::Rank];
        ranked.pace = 20;
        let unsure: HashSet<String> = (0..4)
            .filter_map(|turn| {
                let later = Scene {
                    now: day(28, 20.0) + turn * 20_000,
                    ..unknown()
                };
                state(&card(&ranked, &later)).map(str::to_string)
            })
            .collect();
        assert_eq!(unsure, HashSet::from(["This week · Comp 3–1".to_string()]));
        assert_eq!(
            details(&card(&ranked, &unknown())),
            Some("pyxee · In a Match")
        );
    }

    // Swift: DiscordCardTests.words (the two lines about the card).

    #[test]
    fn line_one_never_repeats_line_two() {
        // The name in its place.
        let mut echo = with_lines::<1>("e", [Rank(RankLine::Current)]);
        echo.line_one = vec![LineOne::Rank];
        let shown = card(&echo, &scene());
        assert_eq!(details(&shown), Some("pyxee · In Menus"));
        assert_eq!(state(&shown), Some("Tank ↑ Emerald 1"));
        echo.line_two = vec![CardLine::new(Tonight(TonightLine::Matches))];
        assert_eq!(
            details(&card(&echo, &scene())),
            Some("Tank ↑ Emerald 1 · In Menus")
        );
    }

    // Swift: DiscordCardTests.inAMatch.

    #[test]
    fn in_a_match() {
        let (since, design) = (day(28, 19.9), standard());
        // Highlights says past results only: no news, nothing about this match. The match's own timer, the
        // player's icon, the rank badge (in a match too).
        let shown = card(&design, &playing(3));
        assert_eq!(details(&shown), Some("pyxee · In a Match"));
        assert_eq!(state(&shown), Some("Earlier today · Comp 1–0 · 1 other"));
        assert_eq!(asset(&shown, "large_image"), Some("https://x/avatar.png"));
        let alone = Scene {
            profile: None,
            ..playing(3)
        };
        assert_eq!(state(&card(&design, &alone)), Some("Match 3 tonight"));
        assert_eq!(start(&shown), Some(since / 1000));
        assert_eq!(asset(&shown, "small_image"), Some("https://x/emerald.png"));
        // The buttons make no claim about the match.
        assert_eq!(buttons(&shown).len(), 2);
        // A source that knows the match is competitive keeps the rank on it.
        let known = Scene {
            competitive: Some(true),
            ..playing(2)
        };
        assert_eq!(
            asset(&card(&design, &known), "small_image"),
            Some("https://x/emerald.png")
        );
        // The session timer counts on through matches. Only lines that say nothing about the match show, and only
        // if asked.
        let mut mine = with_lines::<3>(
            "mine",
            [
                record(Week, Competitive, false),
                Tonight(TonightLine::Matches),
                hours(),
            ],
        );
        mine.name = "Mine".into();
        mine.line_two[2].in_match = false;
        mine.timer = CardTimer::Session;
        let shown = card(&mine, &playing(3));
        assert_eq!(state(&shown), Some("Match 3 tonight"));
        assert_eq!(start(&shown), Some(day(28, 19.0) / 1000));
        // A second piece follows the first, when it has something to say there too.
        let both = |second: CardPiece| CardLine {
            second: Some(second),
            ..CardLine::new(Tonight(TonightLine::Matches))
        };
        mine.line_two = vec![both(hours())];
        assert_eq!(
            state(&card(&mine, &playing(3))),
            Some("Match 3 tonight · Juno · 15h")
        );
        mine.line_two = vec![both(record(Week, Competitive, false))];
        assert_eq!(state(&card(&mine, &playing(3))), Some("Match 3 tonight"));
        let menus = Scene {
            matches: 3,
            ..scene()
        };
        assert_eq!(
            state(&card(&mine, &menus)),
            Some("3 matches tonight · This week · Comp 3–1")
        );
    }

    // Swift: DiscordCardTests.groupVoice.

    #[test]
    fn in_the_groups_voice() {
        let talking = |place: PresenceState| Scene {
            place,
            voice: voice(3, "party-id"),
            ..scene()
        };
        let mut design = standard();
        // Said on Line 2, with Discord's own count after it ("In Group Voice (3 of 5)").
        let shown = card(&design, &talking(PresenceState::Menu));
        assert_eq!(state(&shown), Some("In Group Voice"));
        assert_eq!(shown["party"], json!({"id": "party-id", "size": [3, 5]}));
        // Line 2 kept, the count added; and Line 2 alone.
        design.party = PartyChoice::AddCount;
        let shown = card(&design, &talking(PresenceState::Menu));
        assert_eq!(state(&shown), Some("Tank ↑ Emerald 1"));
        assert!(shown.get("party").is_some());
        // In a group: the past result kept, the count added.
        let past = Some("Earlier today · Comp 1–0 · 1 other");
        assert_eq!(
            state(&card(&design, &talking(PresenceState::Unknown))),
            past
        );
        // In a match too: the past result kept.
        let since = PresenceState::Match {
            since: day(28, 19.0),
        };
        assert_eq!(state(&card(&design, &talking(since))), past);
        // Nothing to keep: the voice.
        let nothing = Scene {
            profile: None,
            history: CareerHistory::default(),
            matches: 0,
            ..talking(since)
        };
        assert_eq!(state(&card(&design, &nothing)), Some("In Group Voice"));
        design.party = PartyChoice::NoCount;
        let shown = card(&design, &talking(PresenceState::Menu));
        assert_eq!(state(&shown), Some("Tank ↑ Emerald 1"));
        assert!(shown.get("party").is_none());
        // A group of more than six counts six.
        let crowd = Scene {
            voice: voice(9, "p"),
            ..scene()
        };
        assert_eq!(card(&standard(), &crowd)["party"]["size"], json!([6, 6]));
    }

    // Swift: DiscordCardTests.turns.

    #[test]
    fn the_lists_take_turns_on_one_clock() {
        // Three lines, 45 seconds each, on one clock: the turn is the time over the pace.
        let mut design = with_lines::<3>(
            "mine",
            [
                record(Week, Competitive, false),
                Tonight(TonightLine::Matches),
                hours(),
            ],
        );
        design.name = "Mine".into();
        let start = design.turn(day(28, 20.0)) * 45_000;
        let said = |design: &DiscordCardDesign, now: Millis| {
            state(&card(design, &at(now))).map(str::to_string)
        };
        let order = ["This week · Comp 3–1", "2 matches tonight", "Juno · 15h"];
        let first = said(&design, start).unwrap();
        let first = order.iter().position(|line| *line == first).unwrap();
        for turn in 0..6 {
            let line = said(&design, start + turn as i64 * 45_000 + 10_000);
            assert_eq!(line.as_deref(), Some(order[(first + turn) % 3]), "{turn}");
        }
        // The same turn, the same card.
        assert_eq!(said(&design, start + 44_000), said(&design, start));
        let soon = at(start + 10_000);
        assert_eq!(design.next_turn(&soon.known()), Some(start + 45_000));
        // A line with nothing to say takes no turn: two lines left.
        let idle: HashSet<String> = (0..4)
            .filter_map(|turn| {
                let later = Scene {
                    matches: 0,
                    ..at(start + turn * 45_000)
                };
                state(&card(&design, &later)).map(str::to_string)
            })
            .collect();
        let left = ["This week · Comp 3–1", "Juno · 15h"].map(str::to_string);
        assert_eq!(idle, HashSet::from(left));
        // One line, one picture, one badge: nothing turns, so no refresh is asked for; the top heroes turn within
        // one picture.
        assert_eq!(standard().next_turn(&scene().known()), None);
        let mut top = standard();
        top.pictures = Some(vec![CardPicture::TopHeroes]);
        assert!(top.next_turn(&scene().known()).is_some());
        assert_eq!(top.next_turn(&playing(2).known()), None);
        let heroes: HashSet<String> = (0..5)
            .filter_map(|turn| {
                let shown = card(&top, &at(start + turn * 45_000));
                asset(&shown, "large_image").map(str::to_string)
            })
            .collect();
        assert_eq!(heroes.len(), 5);
        // The pictures' own list and the badges turn with the lines; Overwatch's own picture takes its turn as
        // none.
        design.line_two = vec![CardLine::new(Tonight(TonightLine::Matches))];
        design.pictures = Some(vec![
            CardPicture::PlayerIcon,
            CardPicture::Hero("ana".into()),
            CardPicture::Overwatch,
        ]);
        design.badges = vec![CardBadge::Rank, CardBadge::Mac];
        type Seen = HashSet<Option<String>>;
        let pictures = |place: PresenceState| -> (Seen, Seen) {
            let shown = (0..4).map(|turn| {
                let later = Scene {
                    place,
                    ..at(start + turn * 45_000)
                };
                let shown = card(&design, &later);
                let picture = |key: &str| asset(&shown, key).map(str::to_string);
                (picture("large_image"), picture("small_image"))
            });
            shown.unzip()
        };
        let own = |pictures: &[&str]| -> Seen {
            pictures
                .iter()
                .map(|picture| Some(picture.to_string()).filter(|picture| !picture.is_empty()))
                .collect()
        };
        let large = own(&["https://x/avatar.png", "https://x/ana.png", ""]);
        let small = own(&["https://x/emerald.png", MAC_BADGE]);
        assert_eq!(
            pictures(PresenceState::Menu),
            (large.clone(), small.clone())
        );
        assert!(design.next_turn(&scene().known()).is_some());
        // In a match the pictures and badges turn just as in the menus.
        assert_eq!(pictures(in_match()), (large, small));
        // A pace below Discord's comfort is taken as 20 seconds.
        design.pace = 5;
        assert_eq!(design.turn(100_000), 5);
    }

    // Swift: DiscordCardTests.designs (the cards; template.rs has the shelf, catalog.rs the keys).

    #[test]
    fn the_ready_made_designs_are_working_cards() {
        // Private profile: all from this computer, with no profile at all; no BattleTag button.
        let privately = card(DiscordCardDesign::private_profile(), &private(2));
        let own = [
            "2 matches tonight",
            "3 days in a row",
            "This week · 5h played",
        ];
        assert!(own.contains(&state(&privately).unwrap()), "{privately}");
        assert_eq!(buttons(&privately).len(), 1);
        let main = &DiscordCardDesign::ready_made()[2];
        let shown = card(main, &scene());
        let own = ["Juno main", "Juno · 15h", "Support · Juno 15h"];
        assert!(own.contains(&state(&shown).unwrap()), "{shown}");
        let page = "https://overwatch.blizzard.com/en-us/heroes/juno/";
        assert_eq!(buttons(&shown).last(), Some(&("Juno", page)));
        let mut notes = standard();
        notes.button = Some(SecondButton::PatchNotes);
        let shown = card(&notes, &scene());
        assert_eq!(buttons(&shown).last().unwrap().0, "Patch notes");
        notes.button = None;
        assert_eq!(buttons(&card(&notes, &scene())).len(), 1);
        // Discord's limit on a hover text: 128 characters.
        let mut long = scene();
        let identity = long.profile.as_mut().unwrap().identity.as_mut().unwrap();
        identity.title = Some("Shieldbreaker ".repeat(12));
        let mut icon = standard();
        icon.pictures = Some(vec![CardPicture::PlayerIcon]);
        let shown = card(&icon, &long);
        let hover = asset(&shown, "large_text").unwrap();
        assert_eq!(characters(hover), 128);
    }

    // Swift: DiscordCardTests.personas.

    /// Players unlike pyxee, on every ready-made card and in every place: each field Discord gets is 2 to 128
    /// characters, nothing in a match reads as this match's (no rank, no hero, no news; past records only), and
    /// Highlights finds something true to say in the menus whenever there is anything.
    #[test]
    fn players_unlike_pyxee() {
        let played = CareerHistory {
            runs: vec![
                run(day(26, 20.0), day(26, 22.0), 3),
                run(day(27, 20.0), day(27, 22.0), 2),
            ],
            ..CareerHistory::default()
        };
        let mut quick = profile();
        quick.ranks = Vec::new();
        quick.totals.remove(COMPETITIVE);
        quick.last = Some(LastSession {
            quickplay: Tally::new(3, 2, 1),
            ..LastSession::default()
        });
        let mut sixes = profile();
        sixes.ranks = vec![sixes_only()];
        let mut unknown_hero = profile();
        unknown_hero.heroes.remove("juno");
        let mut legend = profile();
        legend.ranks = vec![rank(Role::Tank, "legend", 2, "legend")];
        let returning = CareerHistory {
            runs: vec![run(day(10, 20.0), day(10, 22.0), 4)],
            ..CareerHistory::default()
        };
        type Person = (
            &'static str,
            Option<CareerCard>,
            Option<&'static str>,
            CareerHistory,
            i64,
        );
        let people: [Person; 8] = [
            ("no BattleTag", None, None, CareerHistory::default(), 0),
            ("private", None, Some("pyxee"), played.clone(), 2),
            ("Quick Play only", Some(quick), None, played.clone(), 1),
            ("6v6 only", Some(sixes), None, played.clone(), 1),
            ("returning", None, Some("pyxee"), returning.clone(), 0),
            ("unknown hero", Some(unknown_hero), None, played.clone(), 2),
            ("unknown division", Some(legend), None, played, 2),
            ("pyxee", Some(profile()), None, history(), 2),
        ];
        let places = [
            (PresenceState::Menu, None),
            (in_match(), None),
            (PresenceState::Unknown, None),
            (PresenceState::Unknown, voice(4, "p")),
        ];
        for (who, profile, tag, past, matches) in people {
            for (place, voice) in places.clone() {
                let identity = profile
                    .as_ref()
                    .and_then(|profile| profile.identity.as_ref());
                let named = identity.map(|identity| identity.name.clone());
                let person = Scene {
                    place,
                    voice,
                    profile: profile.clone(),
                    history: past.clone(),
                    matches,
                    tag_name: tag.map(str::to_string).or(named),
                    ..scene()
                };
                for design in DiscordCardDesign::ready_made() {
                    let shown = card(design, &person);
                    let texts = [details(&shown), state(&shown)];
                    let hovers = ["large_text", "small_text"].map(|key| asset(&shown, key));
                    let labels = buttons(&shown).into_iter().map(|(label, _)| label);
                    let fields = texts.into_iter().chain(hovers).flatten().chain(labels);
                    for field in fields {
                        let length = characters(field);
                        assert!((2..=128).contains(&length), "{who}, {}: {field}", design.id);
                    }
                    if matches!(place, PresenceState::Match { .. }) {
                        // In a match the card's own pictures and rank badge keep turning, as in the menus, so only
                        // the lines are checked here.
                        let line = state(&shown).unwrap_or("");
                        let news = ["↑", "↓", "↟", "↡", "★", "Best"];
                        let told = news.iter().any(|mark| line.contains(mark));
                        assert!(!told, "{who}, {} in a match: {line}", design.id);
                    }
                }
                let nights = past.nights_in_a_row(person.now, true, None, &person.calendar);
                let anything = profile.is_some() || matches > 0 || nights >= 2;
                if place == PresenceState::Menu && anything {
                    let shown = card(DiscordCardDesign::standard(), &person);
                    assert!(state(&shown).is_some(), "{who}: Highlights has nothing");
                }
            }
        }
        // A returning player's first game says so.
        let back = Scene {
            profile: None,
            history: returning,
            ..scene()
        };
        assert_eq!(
            back.text(Moment(CardMoment::Comeback)).as_deref(),
            Some("First game in 17 days")
        );
    }

    // Swift: DiscordCardTests.promises (design/assets.rs checks the pictures' files).

    /// What the card promises, over every ready-made card and thousands made at random, in every place: the
    /// BattleTag only in the Career Profile button's link; one button of the app's own, first, plain; the app named
    /// only there and in the badge's hover; nothing claiming to be official or native; no fields Discord would show
    /// as the game's name.
    #[test]
    fn what_every_card_promises() {
        let mut dice = Dice { seed: 0x51ED };
        let mut designs = DiscordCardDesign::ready_made().to_vec();
        designs.extend((0..3000).map(|_| random_design(&mut dice)));
        let places = [PresenceState::Menu, in_match(), PresenceState::Unknown];
        let scenes: Vec<Scene> = places
            .into_iter()
            .flat_map(|place| {
                [None, voice(3, "p")].map(|voice| Scene {
                    place,
                    voice,
                    ..scene()
                })
            })
            .collect();
        let get = get_button();
        for design in &designs {
            for scene in &scenes {
                let shown = rules::clean(card(design, scene));
                let buttons = buttons(&shown);
                assert_eq!(buttons.first(), Some(&(&*get.0, get.1)), "{design:?}");
                assert!(!RECALL_REPOSITORY.contains('?') && buttons.len() <= 2);
                let others = &buttons[1..];
                let recalls = |(_, url): &(&str, &str)| url.contains(RECALL_REPOSITORY_PATH);
                assert!(!others.iter().any(recalls));
                let large = asset(&shown, "large_text");
                let texts: Vec<&str> = [details(&shown), state(&shown), large]
                    .into_iter()
                    .flatten()
                    .collect();
                let images = ["large_image", "small_image"].map(|key| asset(&shown, key));
                for text in texts.iter().copied().chain(images.into_iter().flatten()) {
                    assert!(
                        !text.contains("11248") && !text.contains("/career/"),
                        "{text}"
                    );
                }
                for (label, url) in others {
                    assert!(!label.contains("11248"), "{label}");
                    assert_eq!(url.contains("11248"), *label == "Career Profile", "{label}");
                }
                // The app's own picture carries the badge's words too.
                let own_picture = asset(&shown, "large_image") == Some(assets::BADGE);
                for text in &texts {
                    let badge = own_picture && Some(*text) == large;
                    assert!(badge || !text.contains(RECALL), "{text}");
                }
                let small = asset(&shown, "small_text").unwrap_or("");
                let labels = buttons.iter().map(|(label, _)| *label);
                for text in texts.iter().copied().chain([small]).chain(labels) {
                    for word in ["official", "native", "made for mac"] {
                        assert!(!text.to_lowercase().contains(word), "{text}");
                    }
                }
                assert!(shown.get("name").is_none());
                assert!(shown.get("status_display_type").is_none());
            }
        }
    }

    // Swift: DiscordCardTests.phrases.

    /// Line 1's phrase, the app's words with one blank from a list. Auto fills it from the player's data (the next
    /// rank up only in the menus); a chosen blank needs no profile.
    #[test]
    fn line_ones_phrase() {
        let one = |words: PhraseWords, blank: PhraseBlank, scene: &Scene| {
            let mut design = DiscordCardDesign::new("p", "");
            design.line_one = vec![LineOne::Phrase];
            design.phrase = Some(LinePhrase { words, blank });
            details(&card(&design, scene)).map(str::to_string)
        };
        let auto = |words: PhraseWords| one(words, PhraseBlank::Auto, &scene());
        assert_eq!(
            auto(PhraseWords::RoadTo).as_deref(),
            Some("Road to Diamond · In Menus")
        );
        // No rank above in a match: the name.
        assert_eq!(
            one(PhraseWords::RoadTo, PhraseBlank::Auto, &playing(2)).as_deref(),
            Some("pyxee · In a Match")
        );
        let juno = PhraseBlank::Hero("juno".into());
        assert_eq!(
            one(PhraseWords::Learning, juno, &with_profile(None)).as_deref(),
            Some("Learning Juno · In Menus")
        );
        let champion = PhraseBlank::Rank("champion".into());
        assert_eq!(
            one(PhraseWords::GrindingTo, champion, &scene()).as_deref(),
            Some("Grinding to Champion · In Menus")
        );
        assert_eq!(
            auto(PhraseWords::RolePlayer).as_deref(),
            Some("Support player · In Menus")
        );
        let tank = PhraseBlank::Role(Role::Tank);
        assert_eq!(
            one(PhraseWords::ClimbingIn, tank, &scene()).as_deref(),
            Some("Climbing in Tank · In Menus")
        );
        assert_eq!(
            auto(PhraseWords::ChillNight).as_deref(),
            Some("Chill night · In Menus")
        );
        // Without a phrase kept, the name.
        let mut design = DiscordCardDesign::new("p", "");
        design.line_one = vec![LineOne::Phrase];
        assert_eq!(details(&card(&design, &scene())), Some("pyxee · In Menus"));
    }

    // Swift: DiscordCardTests.cardUpdate (the card's part; catalog.rs has each line's).

    #[test]
    fn off_role_fun_words_and_the_retired() {
        let one = |words: PhraseWords, blank: PhraseBlank, scene: &Scene| {
            let mut design = DiscordCardDesign::new("p", "");
            design.line_one = vec![LineOne::Phrase];
            design.phrase = Some(LinePhrase { words, blank });
            details(&card(&design, scene)).map(str::to_string)
        };
        let auto = |words: PhraseWords| one(words, PhraseBlank::Auto, &scene());
        // Off-role's Auto is the least-played role played, never the main; one role or no profile: the name.
        assert_eq!(
            auto(PhraseWords::OffRole).as_deref(),
            Some("Off-role Damage · In Menus")
        );
        let mut one_role = scene();
        one_role.comp().heroes = times(&[("juno", 3600)]);
        one_role.quick().heroes = times(&[("juno", 3600)]);
        assert_eq!(
            one(PhraseWords::OffRole, PhraseBlank::Auto, &one_role).as_deref(),
            Some("pyxee · In Menus")
        );
        assert_eq!(
            one(PhraseWords::OffRole, PhraseBlank::Auto, &with_profile(None)).as_deref(),
            Some("pyxee · In Menus")
        );
        assert_eq!(
            auto(PhraseWords::RolePlayer).as_deref(),
            Some("Support player · In Menus")
        );
        // Competitive that is all 6v6 says so, where the log can't tell too.
        let mut sixes = scene();
        sixes.profile.as_mut().unwrap().ranks = vec![sixes_only()];
        sixes.place = PresenceState::Unknown;
        assert_eq!(
            state(&card(&standard(), &sixes)),
            Some("Earlier today · 6v6 1–0 · 1 other")
        );
        // Fun words, and the retired phrases: Practicing reads as Learning (not only tonight), the others as the
        // name.
        let ana = || PhraseBlank::Hero("ana".into());
        assert_eq!(
            auto(PhraseWords::Enjoyer).as_deref(),
            Some("Juno enjoyer · In Menus")
        );
        assert_eq!(
            one(PhraseWords::BannedFrom, ana(), &scene()).as_deref(),
            Some("Banned from Ana · In Menus")
        );
        assert_eq!(
            auto(PhraseWords::Hardstuck).as_deref(),
            Some("Hardstuck · In Menus")
        );
        assert_eq!(
            one(PhraseWords::Practicing, ana(), &scene()).as_deref(),
            Some("Learning Ana · In Menus")
        );
        assert_eq!(
            auto(PhraseWords::LastGame).as_deref(),
            Some("pyxee · In Menus")
        );
        assert_eq!(
            auto(PhraseWords::OneMore).as_deref(),
            Some("pyxee · In Menus")
        );
    }

    // Swift: DiscordCardTests.englishCard, as far as it goes with one language: the card's own words.

    #[test]
    fn the_cards_words_are_english() {
        let mut design = with_lines::<1>("p", [Tonight(TonightLine::Matches)]);
        design.line_one = vec![LineOne::Phrase];
        design.pictures = Some(vec![CardPicture::Art(CardArt::JetpackCat)]);
        design.badges = vec![CardBadge::Mac];
        design.phrase = Some(LinePhrase {
            words: PhraseWords::RoadTo,
            blank: PhraseBlank::Rank("diamond".into()),
        });
        let mut alone = private(2);
        alone.texts = PresenceTexts::app(alone.played_with.as_ref(), alone.mac);
        assert_eq!(alone.texts.menu, "In Menus");
        let shown = card(&design, &alone);
        let get = get_button();
        let cat = assets::art("JetpackCat.gif");
        let expected = json!({
            "type": 0,
            "timestamps": {"start": day(28, 19.0) / 1000},
            "details": "Road to Diamond · In Menus",
            "state": "2 matches tonight",
            "assets": {"large_image": cat, "large_text": "Jetpack Cat",
                       "small_image": MAC_BADGE, "small_text": badge_words()},
            "buttons": [{"label": get.0, "url": get.1}],
        });
        assert_eq!(shown, expected);
    }

    // Swift: DiscordCardTests.codes (its last block).

    #[test]
    fn jetpack_cat_goes_to_discord_as_the_large_image() {
        // An external address, which Discord lets be a GIF; 300 characters at most, with its name to point at.
        let mut cat = standard();
        cat.pictures = Some(vec![CardPicture::Art(CardArt::JetpackCat)]);
        let sent = card(&cat, &scene());
        let address = assets::art("JetpackCat.gif");
        assert_eq!(asset(&sent, "large_image"), Some(&*address));
        assert_eq!(asset(&sent, "large_text"), Some("Jetpack Cat"));
        assert!(address.encode_utf16().count() <= 300);
        assert_eq!(rules::clean(sent.clone()), sent);
    }

    // What follows is not in Swift's tests.

    /// The scene with the game played another way: no launcher to name, on a Mac or not, with the app's own words
    /// for it.
    fn played(mac: bool, played_with: Option<PlayedWith<'static>>, scene: Scene) -> Scene {
        Scene {
            mac,
            played_with,
            texts: PresenceTexts::app(played_with.as_ref(), mac),
            ..scene
        }
    }

    /// Swift names Recall on every card. Here the first button and the badge's words name what the game is played
    /// with: with Recall on a Mac they are Swift's, word for word.
    #[test]
    fn the_card_names_what_the_game_is_played_with() {
        let recall = played(true, Some(PlayedWith::RECALL), scene());
        assert_eq!(recall.texts, scene().texts);
        let shown = card(&standard(), &recall);
        assert_eq!(shown, card(&standard(), &scene()));
        let career = "https://overwatch.blizzard.com/en-us/career/pyxee-11248/";
        assert_eq!(
            shown["buttons"],
            json!([{"label": "Get Recall for Mac", "url": "https://github.com/AsherJN/recall"},
                   {"label": "Career Profile", "url": career}])
        );
        assert_eq!(
            asset(&shown, "small_text"),
            Some("Playing on Mac with Recall")
        );
        // On a Mac with no launcher to name (CrossOver, Whisky, a chosen log): no first button, and the badge
        // says only where.
        let plain = played(true, None, scene());
        let shown = card(&standard(), &plain);
        assert_eq!(buttons(&shown), [("Career Profile", career)]);
        assert_eq!(asset(&shown, "small_image"), Some(MAC_BADGE));
        assert_eq!(asset(&shown, "small_text"), Some("Playing on Mac"));
        // The rank as the badge: its hover ends with the same words.
        let mut hero = standard();
        hero.line_two = vec![CardLine::new(record(Last, Both, false))];
        assert_eq!(
            asset(&card(&hero, &plain), "small_text"),
            Some("Tank ↑ Emerald 1 · 6v6 Emerald 1 · Playing on Mac")
        );
        // No second button either: the card has no buttons at all, and the rules have nothing to take out.
        let private_card = DiscordCardDesign::private_profile();
        let shown = card(private_card, &played(true, None, private(2)));
        assert!(shown.get("buttons").is_none(), "{shown}");
        assert_eq!(asset(&shown, "small_text"), Some("Playing on Mac"));
        assert_eq!(rules::clean(shown.clone()), shown);
        // Everything else on the card is the same, whatever the game is played with.
        let mut with = card(&standard(), &recall);
        let mut without = card(&standard(), &plain);
        for shown in [&mut with, &mut without] {
            let fields = shown.as_object_mut().unwrap();
            fields.remove("buttons");
            fields["assets"]
                .as_object_mut()
                .unwrap()
                .remove("small_text");
        }
        assert_eq!(with, without);
        // No card says the app's own name in the launcher's place.
        for scene in [&recall, &plain] {
            let shown = card(&standard(), scene).to_string();
            assert!(!shown.contains(crate::APP_NAME), "{shown}");
        }
    }

    /// Swift has only Macs. Elsewhere the Mac badge has nothing to show and takes no turn, nothing says "Mac", and
    /// there is no launcher to name.
    #[test]
    fn off_a_mac_nothing_says_mac() {
        let elsewhere = |scene: Scene| played(false, None, scene);
        // The Mac badge alone: no badge at all, and with no picture no assets; no button either.
        let private_card = DiscordCardDesign::private_profile();
        let shown = card(private_card, &elsewhere(private(2)));
        assert!(shown.get("assets").is_none(), "{shown}");
        assert!(shown.get("buttons").is_none(), "{shown}");
        assert_eq!(rules::clean(shown.clone()), shown);
        // With the rank's emblem large, the badge isn't the Mac's in its place.
        let shown = card(&standard(), &elsewhere(scene()));
        assert_eq!(asset(&shown, "large_image"), Some("https://x/emerald.png"));
        assert_eq!(asset(&shown, "small_image"), None);
        assert_eq!(buttons(&shown).len(), 1);
        assert_eq!(buttons(&shown)[0].0, "Career Profile");
        assert!(!shown.to_string().contains("Mac"), "{shown}");
        // The rank as the badge: its hover is the ranks alone. The app's own badge has no words.
        let mut hero = standard();
        hero.line_two = vec![CardLine::new(record(Last, Both, false))];
        assert_eq!(
            asset(&card(&hero, &elsewhere(scene())), "small_text"),
            Some("Tank ↑ Emerald 1 · 6v6 Emerald 1")
        );
        hero.badges = vec![CardBadge::Recall];
        let own = card(&hero, &elsewhere(scene()));
        assert_eq!(asset(&own, "small_image"), Some(assets::BADGE));
        assert_eq!(asset(&own, "small_text"), None);
        // A launcher named off a Mac (none is yet) wouldn't be "for Mac".
        let named = played(false, Some(PlayedWith::RECALL), scene());
        assert_eq!(
            buttons(&card(&standard(), &named))[0],
            ("Get Recall", RECALL_REPOSITORY)
        );
        // The rank and the app's own badge show as on a Mac; the Mac's takes no turn between them.
        let mut turning = with_lines::<1>("t", [Tonight(TonightLine::Matches)]);
        turning.badges = vec![CardBadge::Rank, CardBadge::Mac, CardBadge::Recall];
        let places = |scene: &Scene| Shown::new(&turning, &scene.known(), 0).badge_places;
        assert_eq!(places(&scene()), [0, 1, 2]);
        assert_eq!(places(&elsewhere(scene())), [0, 2]);
        let small: HashSet<String> = (0..4)
            .filter_map(|turn| {
                let later = elsewhere(at(day(28, 20.0) + turn * 45_000));
                asset(&card(&turning, &later), "small_image").map(str::to_string)
            })
            .collect();
        let both = ["https://x/emerald.png", assets::BADGE].map(str::to_string);
        assert_eq!(small, HashSet::from(both));
        // One badge left: nothing turns.
        turning.badges = vec![CardBadge::Mac, CardBadge::Recall];
        assert_eq!(turning.next_turn(&elsewhere(scene()).known()), None);
        assert!(turning.next_turn(&scene().known()).is_some());
        // On a Mac a card with no badge to show has the Mac's.
        turning.badges = Vec::new();
        let mac = scene();
        let on_a_mac = Shown::new(&turning, &mac.known(), 0);
        assert_eq!(on_a_mac.badges, [CardBadge::Mac]);
        assert!(on_a_mac.badge_places.is_empty());
        let off = elsewhere(scene());
        assert!(Shown::new(&turning, &off.known(), 0).badges.is_empty());
    }

    #[test]
    fn a_badge_without_words_adds_none() {
        let mut quiet = scene();
        quiet.texts.badge = String::new();
        let mut hero = standard();
        hero.line_two = vec![CardLine::new(record(Last, Both, false))];
        let shown = card(&hero, &quiet);
        assert_eq!(
            asset(&shown, "small_text"),
            Some("Tank ↑ Emerald 1 · 6v6 Emerald 1")
        );
        // The Mac's badge alone: what is sent has the picture and no words.
        let sent = rules::clean(card(&standard(), &quiet));
        assert_eq!(asset(&sent, "small_image"), Some(MAC_BADGE));
        assert_eq!(asset(&sent, "small_text"), None);
    }

    #[test]
    fn what_each_list_has_to_show() {
        let mut mine = with_lines::<4>(
            "m",
            [
                Rank(RankLine::Current),
                Best(BestLine::Eliminations),
                Title(TitleLine::Flex),
                hours(),
            ],
        );
        mine.line_one = vec![LineOne::Name, LineOne::PlaceOnly, LineOne::Main];
        mine.pictures = Some(vec![
            CardPicture::Hero("nobody".into()),
            CardPicture::Overwatch,
            CardPicture::RankEmblem,
        ]);
        mine.badges = vec![CardBadge::Mac, CardBadge::Rank];
        let pyxee = scene();
        let known = pyxee.known();
        let shown = Shown::new(&mine, &known, 0);
        let ones: Vec<Option<&str>> = shown.line_one.iter().map(|one| one.as_deref()).collect();
        assert_eq!(ones, [Some("pyxee"), None, Some("Juno main")]);
        let lines: Vec<&str> = shown.line_two.iter().map(|(_, text)| &**text).collect();
        assert_eq!(lines, ["Tank ↑ Emerald 1", "Best: 53 elims", "Juno · 15h"]);
        assert_eq!(shown.line_two[2].0, &hours());
        // A hero the list doesn't have has no picture; Overwatch's own is none, and takes its turn.
        assert_eq!(shown.picture_places, [1, 2]);
        assert_eq!(shown.pictures[0], None);
        let emblem = shown.pictures[1].as_ref().unwrap();
        assert_eq!(emblem.url, "https://x/emerald.png");
        assert_eq!((shown.badges.len(), &shown.badge_places), (2, &vec![0, 1]));
        // In a match: only what says nothing about it. Without a profile: no rank badge.
        let playing = playing(2);
        let shown = Shown::new(&mine, &playing.known(), 0);
        let lines: Vec<&str> = shown.line_two.iter().map(|(_, text)| &**text).collect();
        assert_eq!(lines, ["Juno · 15h"]);
        let private = private(2);
        let shown = Shown::new(&mine, &private.known(), 0);
        assert!(shown.line_two.is_empty() && shown.pictures == [None]);
        assert_eq!(
            (shown.badges, shown.badge_places),
            (vec![CardBadge::Mac], vec![0])
        );
        // No Line 1 at all is the place alone.
        mine.line_one = Vec::new();
        assert_eq!(Shown::new(&mine, &known, 0).line_one, [None]);
        assert_eq!(details(&card(&mine, &pyxee)), Some("In Menus"));
    }

    #[test]
    fn a_held_turn_and_a_clock_before_1970() {
        let mut mine = with_lines::<2>("h", [Tonight(TonightLine::Matches), hours()]);
        mine.pictures = Some(vec![CardPicture::TopHeroes]);
        let pyxee = scene();
        let known = pyxee.known();
        let held = |turn: i64| mine.activity(&known, Some(turn));
        assert_eq!(state(&held(0)), Some("2 matches tonight"));
        assert_eq!(state(&held(1)), Some("Juno · 15h"));
        assert_eq!(state(&held(-1)), Some("Juno · 15h"));
        assert_eq!(asset(&held(0), "large_image"), Some("https://x/juno.png"));
        assert_eq!(
            asset(&held(-1), "large_image"),
            Some("https://x/wuyang.png")
        );
        assert_eq!(held(i64::MIN)["type"], 0);
        let long_ago = at(-100_000);
        assert_eq!(mine.next_turn(&long_ago.known()), Some(45_000));
        assert_eq!(start(&card(&mine, &long_ago)), Some(day(28, 19.0) / 1000));
    }
}
