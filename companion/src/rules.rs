//! Discord's limits, applied to every card as it's sent (Swift: DiscordRules): one field past them and Discord
//! refuses the whole card. Lengths in UTF-16, as Discord counts.

use serde_json::{Map, Value};
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
use unicode_segmentation::UnicodeSegmentation;

/// A line or a hover text.
pub const LINE: usize = 128;
const LABEL: usize = 32;
const BUTTON_URL: usize = 512;
const IMAGE_URL: usize = 300;
const BUTTONS: usize = 2;

/// The card within Discord's limits: what doesn't fit is cut or left out. Anything that isn't a card comes back as
/// it is.
pub fn clean(mut card: Value) -> Value {
    let Some(fields) = card.as_object_mut() else {
        return card;
    };
    for key in ["details", "state"] {
        let kept = text(fields.get(key).and_then(Value::as_str), LINE, 2);
        put(fields, key, kept);
    }
    // As Swift's casts have it: assets, buttons or a party in another shape than the card's own are left alone.
    if let Some(assets) = fields.get_mut("assets").and_then(strings) {
        for key in ["large_text", "small_text"] {
            let kept = text(assets.get(key).and_then(Value::as_str), LINE, 2);
            put(assets, key, kept);
        }
        for key in ["large_image", "small_image"] {
            let fits = assets.get(key).and_then(Value::as_str).and_then(image);
            if fits.is_none() {
                assets.remove(key);
            }
        }
        if assets.is_empty() {
            fields.remove("assets");
        }
    }
    if let Some(kept) = fields.get("buttons").and_then(buttons) {
        if kept.is_empty() {
            fields.remove("buttons");
        } else {
            fields.insert("buttons".into(), Value::Array(kept));
        }
    }
    if fields
        .get("party")
        .and_then(Value::as_object)
        .is_some_and(|party| !fine(party))
    {
        fields.remove("party");
    }
    card
}

fn put(fields: &mut Map<String, Value>, key: &str, value: Option<String>) {
    match value {
        Some(value) => fields.insert(key.into(), Value::String(value)),
        None => fields.remove(key),
    };
}

/// The fields when every one of them is text (Swift: `as? [String:String]`).
fn strings(value: &mut Value) -> Option<&mut Map<String, Value>> {
    value
        .as_object_mut()
        .filter(|fields| fields.values().all(Value::is_string))
}

/// The first two buttons Discord would take: a label of 1 to 32, an https address of 512 at most. None when the list
/// isn't one of buttons.
fn buttons(value: &Value) -> Option<Vec<Value>> {
    let all: Vec<&Map<String, Value>> = value
        .as_array()?
        .iter()
        .map(|button| {
            button
                .as_object()
                .filter(|fields| fields.values().all(Value::is_string))
        })
        .collect::<Option<_>>()?;
    let kept = all.into_iter().filter_map(|button| {
        let label = text(button.get("label").and_then(Value::as_str), LABEL, 1)?;
        let url = button.get("url").and_then(Value::as_str)?;
        (utf16(url) <= BUTTON_URL && is_https(url))
            .then(|| serde_json::json!({"label": label, "url": url}))
    });
    Some(kept.take(BUTTONS).collect())
}

/// A party with an id of 2 to 128 and a real size: one to its most.
fn fine(party: &Map<String, Value>) -> bool {
    let id = party.get("id").and_then(Value::as_str);
    let size: Option<Vec<i64>> = party
        .get("size")
        .and_then(Value::as_array)
        .and_then(|size| size.iter().map(Value::as_i64).collect());
    id.is_some_and(|id| (2..=128).contains(&utf16(id)))
        && size.is_some_and(|size| size.len() == 2 && size[0] >= 1 && size[0] <= size[1])
}

/// Trimmed, without control or direction characters, cut at a whole character with "…"; none when shorter than
/// `least` (Discord wants two in a line).
pub fn text(value: Option<&str>, limit: usize, least: usize) -> Option<String> {
    let shown: String = value?.chars().filter(|c| !hidden(*c)).collect();
    // What is left of Unicode's white space once the hidden ones are out is Swift's `.whitespaces`.
    let shown = shown.trim();
    let clean = if utf16(shown) > limit {
        let (mut units, mut end) = (0, 0);
        for (at, character) in shown.grapheme_indices(true) {
            if units + utf16(character) + 1 > limit {
                break;
            }
            units += utf16(character);
            end = at + character.len();
        }
        format!("{}…", shown[..end].trim())
    } else {
        shown.to_string()
    };
    (utf16(&clean) >= least).then_some(clean)
}

/// Controls, formats (the direction marks among them) and line breaks. The joiner stays: emoji are made with it.
fn hidden(c: char) -> bool {
    use GeneralCategory::{Control, Format, LineSeparator, ParagraphSeparator};
    c != '\u{200D}'
        && matches!(
            c.general_category(),
            Control | Format | LineSeparator | ParagraphSeparator
        )
}

/// A picture Discord loads itself: https, 300 characters at most.
pub fn image(url: &str) -> Option<&str> {
    (utf16(url) <= IMAGE_URL && is_https(url)).then_some(url)
}

/// Swift: `URL(string:)?.scheme == "https"`. Foundation also turns away a few addresses it can't read (a port
/// that is no number, say); here whatever follows the scheme is Discord's to judge.
fn is_https(url: &str) -> bool {
    url.starts_with("https:")
}

fn utf16(text: &str) -> usize {
    text.encode_utf16().count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Swift: DiscordPresenceTests.rules.
    #[test]
    fn every_card_is_kept_to_discords_limits() {
        let long = "é".repeat(200);
        let emoji = "👩‍👩‍👧".repeat(30);
        let clean = clean(json!({
            "details": long, "state": " x ",
            "assets": {"large_text": emoji, "small_text": "a\u{202E}b\u{0007}c", "large_image": "http://x/a.png",
                       "small_image": format!("https://x/{}", "a".repeat(300))},
            "buttons": [{"label": "", "url": "https://a"}, {"label": "One", "url": "https://a"},
                        {"label": "Two", "url": "http://b"}, {"label": "Three", "url": "https://c"},
                        {"label": "Four", "url": "https://d"}],
            "party": {"id": "p", "size": [3, 6]},
        }));
        let details = clean["details"].as_str().unwrap();
        assert_eq!(utf16(details), 128);
        assert!(details.ends_with('…'));
        assert!(clean.get("state").is_none());
        let assets = clean["assets"].as_object().unwrap();
        assert_eq!(assets["small_text"], "abc");
        assert!(!assets.contains_key("large_image") && !assets.contains_key("small_image"));
        let large = assets["large_text"].as_str().unwrap();
        assert!(utf16(large) <= 128);
        let whole = large.strip_suffix('…').unwrap();
        assert!(
            !whole.is_empty() && whole.graphemes(true).all(|c| c == "👩‍👩‍👧"),
            "cut between whole emoji"
        );
        let labels: Vec<&str> = clean["buttons"]
            .as_array()
            .unwrap()
            .iter()
            .map(|button| button["label"].as_str().unwrap())
            .collect();
        assert_eq!(labels, ["One", "Three"]);
        assert!(clean.get("party").is_none());
        let party = |size: Value| clean_party(json!({"party": {"id": "party-id", "size": size}}));
        assert!(party(json!([3, 6])));
        assert!(!party(json!([7, 6])));
    }
    fn clean_party(card: Value) -> bool {
        clean(card).get("party").is_some()
    }

    #[test]
    fn text_is_trimmed_cleaned_and_cut() {
        assert_eq!(text(None, 128, 2), None);
        assert_eq!(
            text(Some("  In Menus\n"), 128, 2).as_deref(),
            Some("In Menus")
        );
        assert_eq!(text(Some("x"), 128, 2), None);
        assert_eq!(text(Some("x"), 128, 1).as_deref(), Some("x"));
        assert_eq!(text(Some(" \u{200B} "), 32, 1), None);
        assert_eq!(text(Some(""), 128, 0).as_deref(), Some(""));
        // Direction marks, soft hyphens, zero-width spaces and line separators go; the joiner stays.
        assert_eq!(
            text(
                Some("a\u{200E}\u{AD}b\u{2028}c\u{FEFF}\u{200B}d\u{85}"),
                128,
                2
            )
            .as_deref(),
            Some("abcd")
        );
        assert_eq!(text(Some("👩‍👩‍👧"), 128, 2).as_deref(), Some("👩‍👩‍👧"));
        // No-break and ideographic spaces are trimmed too, and a tab inside is a control.
        assert_eq!(
            text(Some("\u{A0}\u{3000}a\tb\u{2003}"), 128, 2).as_deref(),
            Some("ab")
        );
        // The cut leaves room for the "…", and no space before it.
        assert_eq!(text(Some("abcdefgh"), 5, 2).as_deref(), Some("abcd…"));
        assert_eq!(text(Some("abc efgh"), 5, 2).as_deref(), Some("abc…"));
        assert_eq!(text(Some("abcde"), 5, 2).as_deref(), Some("abcde"));
        // Counted in UTF-16: an emoji outside the first plane is two, and is never cut in half.
        assert_eq!(text(Some("ab😀😀😀"), 6, 2).as_deref(), Some("ab😀…"));
        assert_eq!(text(Some("😀😀😀😀"), 2, 0).as_deref(), Some("…"));
        assert_eq!(text(Some("😀😀😀😀"), 2, 2), None);
    }

    #[test]
    fn pictures_are_https_and_short() {
        assert_eq!(image("https://x/a.png"), Some("https://x/a.png"));
        assert_eq!(image("http://x/a.png"), None);
        assert_eq!(image("HTTPS://x/a.png"), None);
        assert_eq!(image("mp:external/abc"), None);
        assert_eq!(image(""), None);
        let longest = format!("https://x/{}", "a".repeat(290));
        assert_eq!(image(&longest), Some(longest.as_str()));
        assert_eq!(image(&format!("{longest}a")), None);
    }

    #[test]
    fn other_shapes_are_left_alone() {
        // Not text: gone. Not a card at all: as it is.
        assert_eq!(clean(json!({"details": 5, "type": 0})), json!({"type": 0}));
        assert_eq!(clean(Value::Null), Value::Null);
        // Empty once cleaned: left out.
        assert_eq!(
            clean(json!({"assets": {"small_text": "alone", "small_image": "x"}, "buttons": []})),
            json!({"assets": {"small_text": "alone"}})
        );
        assert_eq!(clean(json!({"assets": {}})), json!({}));
        // Swift's casts fail on these, so they pass as they are.
        for odd in [
            json!({"assets": {"large_image": 5}}),
            json!({"buttons": ["Get it"]}),
            json!({"buttons": [{"label": "One", "url": 5}]}),
            json!({"party": "p"}),
        ] {
            assert_eq!(clean(odd.clone()), odd);
        }
        // A button keeps its label and address only; a long address is no button.
        let long = format!("https://x/{}", "a".repeat(510));
        assert_eq!(
            clean(
                json!({"buttons": [{"label": " Profile ", "url": "https://a", "more": "x"},
                                     {"label": "Long", "url": long}]})
            ),
            json!({"buttons": [{"label": "Profile", "url": "https://a"}]})
        );
        for party in [
            json!({"id": "ab"}),
            json!({"size": [1, 5]}),
            json!({"id": "ab", "size": [0, 5]}),
            json!({"id": "ab", "size": [1, 5, 6]}),
            json!({"id": "ab", "size": [1.5, 5]}),
            json!({"id": "a".repeat(129), "size": [1, 5]}),
        ] {
            assert!(!clean_party(json!({"party": party})), "{party}");
        }
        assert!(clean_party(
            json!({"party": {"id": "ab", "size": [5, 5], "privacy": 0}})
        ));
    }
}
