//! The player's cards in the settings, and what My cards does with them (Swift: DiscordCardShelf.load and save, and
//! DiscordStudio's use, importCode, delete and code).

use crate::design::code::{self, Read};
use crate::design::template::{DiscordCardDesign, DiscordCardShelf, JsonValue, Saved};
use crate::settings::{key, Settings};
use crate::words::text;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
use unicode_segmentation::UnicodeSegmentation;

/// Where something under "discordCards" that isn't a shelf is kept, before anything is saved over it.
pub const UNREADABLE: &str = "discordCards.unreadable";
/// A card's name in My cards: one line, this many characters at most.
const LONGEST_NAME: usize = 24;

/// The shelf the settings hold: a new one when nothing was saved yet, or when what was saved isn't a shelf.
// Swift: the shelf is JSON inside a Data, under "discordCards" in the app's settings. Here the same JSON is the
// value itself, under the same key, so the settings file reads plainly; the JSON as one text (what a Data would
// hold) is read too, and written back as plain JSON.
pub fn read(settings: &Settings) -> DiscordCardShelf {
    settings.cards().and_then(shelf_of).unwrap_or_default()
}

fn shelf_of(kept: &JsonValue) -> Option<DiscordCardShelf> {
    match kept {
        JsonValue::String(json) => DiscordCardShelf::from_json(json.as_bytes()),
        kept => DiscordCardShelf::read(kept),
    }
}

/// Keeps the shelf in the settings (`Settings::save` writes the file). What was there and isn't a shelf is first
/// kept aside, as it was.
// Swift: kept aside as the shelf is read; here as the first one is saved over it, so reading changes nothing.
pub fn save(settings: &mut Settings, shelf: &DiscordCardShelf) {
    let odd = settings.cards().filter(|kept| shelf_of(kept).is_none());
    if let Some(odd) = odd.cloned() {
        settings.set_value(UNREADABLE, Some(odd));
    }
    settings.set_value(key::CARDS, Some(shelf.write()));
}

/// The cards My cards shows: the player's own first, then the ready-made ones that aren't hidden.
pub fn listed(shelf: &DiscordCardShelf) -> impl Iterator<Item = &DiscordCardDesign> {
    let shown = |design: &&DiscordCardDesign| !shelf.hidden.contains(&design.id);
    let ready = DiscordCardDesign::ready_made().iter().filter(shown);
    shelf.mine.iter().chain(ready)
}

/// A card by its id, or by the name it shows whatever its capitals; the player's own before a ready-made one.
pub fn find<'a>(shelf: &'a DiscordCardShelf, named: &str) -> Option<&'a DiscordCardDesign> {
    let named = named.trim();
    let all = || shelf.mine.iter().chain(DiscordCardDesign::ready_made());
    let by_name =
        |design: &&DiscordCardDesign| design.shown_name().to_lowercase() == named.to_lowercase();
    let found = all().find(|design| design.id == named);
    found.or_else(|| all().find(by_name))
}

/// Uses a card: the name it shows, or none when there is no such card.
pub fn choose(shelf: &mut DiscordCardShelf, named: &str) -> Option<String> {
    let card = find(shelf, named)?;
    let (id, name) = (card.id.clone(), card.shown_name().to_string());
    shelf.chosen = id;
    Some(name)
}

/// What became of a pasted code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Added {
    /// A new card of the player's own, under this name.
    Card(String),
    /// A newer version made the code.
    Newer,
    Invalid,
}

/// Adds the card a share code stands for to the player's own. It isn't put in use.
pub fn add(shelf: &mut DiscordCardShelf, pasted: &str) -> Added {
    let mut card = match code::read(pasted) {
        Read::Card(card) => *card,
        Read::Newer => return Added::Newer,
        Read::Invalid => return Added::Invalid,
    };
    card.name = card_name(&card.name);
    if card.name.is_empty() {
        // Swift: a card with no name takes its first line's label, which only the editor has words for.
        card.name = text("Shared card", &[]);
    }
    if listed(shelf).any(|kept| kept.shown_name() == card.name) {
        card.name = first(&text("{0} 2", &[&card.name]), LONGEST_NAME);
    }
    let name = card.name.clone();
    shelf.mine.push(card);
    Added::Card(name)
}

/// What became of a card to remove.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Removed {
    /// Gone (a ready-made one is only hidden), with the card now in use when it was this one.
    Gone {
        now_using: Option<String>,
    },
    /// The only card can't go (Default counts as the player's until hidden).
    Only,
    Unknown,
}

pub fn remove(shelf: &mut DiscordCardShelf, named: &str) -> Removed {
    let Some(card) = find(shelf, named) else {
        return Removed::Unknown;
    };
    let (id, ready) = (card.id.clone(), card.is_ready_made());
    let default_counts = usize::from(!shelf.hidden.iter().any(|hidden| hidden == "default"));
    if (!ready || id == "default") && shelf.mine.len() + default_counts <= 1 {
        return Removed::Only;
    }
    let in_use = shelf.in_use().id == id;
    if ready {
        if !shelf.hidden.contains(&id) {
            shelf.hidden.push(id);
        }
    } else {
        shelf.mine.retain(|kept| kept.id != id);
    }
    if !in_use {
        return Removed::Gone { now_using: None };
    }
    let next = listed(shelf).next().map(|card| card.id.clone());
    shelf.chosen = next.unwrap_or_else(|| "default".to_string());
    Removed::Gone {
        now_using: Some(shelf.in_use().shown_name().to_string()),
    }
}

/// The card as a code to share: the code is the card itself.
pub fn share(shelf: &DiscordCardShelf, named: &str) -> Option<String> {
    let mut card = find(shelf, named)?.clone();
    if card.is_ready_made() {
        card.name = card.shown_name().to_string();
    }
    Some(code::encode(&card))
}

/// A card's name as My cards keeps it: one line, 24 characters at most (Swift: DiscordStudio.cardName).
pub fn card_name(typed: &str) -> String {
    use GeneralCategory::{Control, LineSeparator, ParagraphSeparator};
    let breaks = |c: &char| {
        matches!(
            c.general_category(),
            Control | LineSeparator | ParagraphSeparator
        )
    };
    let line: String = typed.chars().filter(|c| !breaks(c)).collect();
    first(
        line.trim_matches(crate::career::battletag::is_blank),
        LONGEST_NAME,
    )
}

/// A text's first whole characters.
fn first(text: &str, most: usize) -> String {
    text.graphemes(true).take(most).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::template::{CardLine, CardPiece, TonightLine};
    use serde_json::json;

    fn named(name: &str) -> DiscordCardDesign {
        DiscordCardDesign {
            line_two: vec![CardLine::new(CardPiece::Tonight(TonightLine::Matches))],
            ..DiscordCardDesign::new(crate::random_id(), name)
        }
    }

    #[test]
    fn the_shelf_is_plain_json_under_recalls_key() {
        let mut settings = Settings::in_memory();
        assert_eq!(read(&settings), DiscordCardShelf::default());
        let mut shelf = DiscordCardShelf::default();
        shelf.mine.push(named("Mine"));
        shelf.chosen = shelf.mine[0].id.clone();
        save(&mut settings, &shelf);
        let kept = settings.value("discordCards").unwrap();
        assert_eq!(kept["chosen"], shelf.chosen.as_str());
        assert_eq!(kept["mine"][0]["name"], "Mine");
        assert_eq!(read(&settings), shelf);
        // What Swift's Data holds, as one text: read too.
        let text = String::from_utf8(shelf.to_json()).unwrap();
        settings.set_cards(Some(json!(text)));
        assert_eq!(read(&settings), shelf);
        // Not a shelf at all: a new one, and what was there is kept aside before anything is saved over it.
        settings.set_cards(Some(json!([1, 2, 3])));
        assert_eq!(read(&settings), DiscordCardShelf::default());
        assert!(settings.value(UNREADABLE).is_none());
        save(&mut settings, &shelf);
        assert_eq!(settings.value(UNREADABLE), Some(&json!([1, 2, 3])));
        assert_eq!(read(&settings), shelf);
    }

    #[test]
    fn a_card_is_found_by_id_or_name() {
        let mut shelf = DiscordCardShelf::default();
        shelf.mine.push(named("Climber"));
        let own = shelf.mine[0].id.clone();
        assert_eq!(
            find(&shelf, "climber").unwrap().id,
            "climber",
            "an id first"
        );
        assert_eq!(
            find(&shelf, "Climber").unwrap().id,
            own,
            "then the player's own by name"
        );
        assert_eq!(find(&shelf, " show-OFF ").unwrap().id, "showoff");
        assert_eq!(find(&shelf, &own).unwrap().id, own);
        assert!(find(&shelf, "nope").is_none());
        assert_eq!(
            choose(&mut shelf, "private profile").as_deref(),
            Some("Private profile")
        );
        assert_eq!(shelf.chosen, "private");
        assert_eq!(choose(&mut shelf, "nope"), None);
        assert_eq!(shelf.chosen, "private");
        let ids: Vec<&str> = listed(&shelf).map(|card| card.id.as_str()).collect();
        assert_eq!(ids[0], own);
        assert_eq!(
            ids[1..],
            ["default", "climber", "main", "grinder", "showoff", "private"]
        );
    }

    /// Swift: DiscordStudio.importCode.
    #[test]
    fn a_share_code_becomes_a_card_of_the_players_own() {
        let mut shelf = DiscordCardShelf::default();
        let shared = named("Night shift");
        let code = code::encode(&shared);
        assert_eq!(
            add(&mut shelf, &format!("try this: {code} !")),
            Added::Card("Night shift".into())
        );
        assert_eq!(shelf.mine.len(), 1);
        assert_ne!(shelf.mine[0].id, shared.id, "a new card, with its own id");
        assert_eq!(shelf.mine[0].line_two, shared.line_two);
        assert_eq!(shelf.chosen, "default", "added, not put in use");
        // The same again: its name tells it apart.
        assert_eq!(add(&mut shelf, &code), Added::Card("Night shift 2".into()));
        // No name: one of the app's own. A ready-made card's name is taken: told apart too.
        assert_eq!(
            add(&mut shelf, &code::encode(&named(""))),
            Added::Card("Shared card".into())
        );
        let climber = share(&shelf, "climber").unwrap();
        assert_eq!(add(&mut shelf, &climber), Added::Card("Climber 2".into()));
        assert_eq!(add(&mut shelf, "not a code"), Added::Invalid);
        assert_eq!(shelf.mine.len(), 4);
        assert_eq!(share(&shelf, "nope"), None);
        assert_eq!(
            code::decode(&share(&shelf, "Night shift").unwrap())
                .unwrap()
                .name,
            "Night shift"
        );
    }

    /// Swift: DiscordStudio.canDelete and delete.
    #[test]
    fn a_card_goes_unless_it_is_the_only_one() {
        let mut shelf = DiscordCardShelf::default();
        assert_eq!(remove(&mut shelf, "default"), Removed::Only);
        assert_eq!(remove(&mut shelf, "nope"), Removed::Unknown);
        // A ready-made card is only hidden.
        assert_eq!(
            remove(&mut shelf, "Climber"),
            Removed::Gone { now_using: None }
        );
        assert_eq!(shelf.hidden, ["climber"]);
        assert!(listed(&shelf).all(|card| card.id != "climber"));
        shelf.mine.push(named("Mine"));
        let own = shelf.mine[0].id.clone();
        // The card in use goes: the first of those left is used.
        shelf.chosen = "default".into();
        assert_eq!(
            remove(&mut shelf, "default"),
            Removed::Gone {
                now_using: Some("Mine".into())
            }
        );
        assert_eq!(shelf.chosen, own);
        assert_eq!(
            remove(&mut shelf, "Mine"),
            Removed::Only,
            "the last of the player's own"
        );
        shelf.mine.push(named("Other"));
        assert_eq!(
            remove(&mut shelf, "Mine"),
            Removed::Gone {
                now_using: Some("Other".into())
            }
        );
        assert_eq!(shelf.mine.len(), 1);
    }

    #[test]
    fn a_cards_name_is_one_short_line() {
        assert_eq!(card_name("  Night\nshift\u{2028} "), "Nightshift");
        assert_eq!(card_name(&"é".repeat(40)).chars().count(), 24);
        assert_eq!(card_name(" \t "), "");
    }
}
