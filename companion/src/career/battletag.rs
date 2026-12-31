//! A BattleTag as typed ("Name#1234") and as OverFast takes it ("Name-1234"), checked so a tag OverFast would refuse
//! is never sent (Swift: BattleTag).

use unicode_normalization::UnicodeNormalization;
use unicode_properties::{GeneralCategory, GeneralCategoryGroup, UnicodeGeneralCategory};

/// The name's letters and digits after its first letter: 2 to 11, so a name is 3 to 12 long.
const NAME_REST: std::ops::RangeInclusive<usize> = 2..=11;
const NUMBER: std::ops::RangeInclusive<usize> = 3..=8;

/// The tag as OverFast takes it; none when it isn't a BattleTag: a letter, 2 to 11 more letters or digits (of any
/// script), "#", and 3 to 8 digits.
pub fn player_id(tag: &str) -> Option<String> {
    let text = clean(tag);
    let (name, number) = text.split_once('#')?;
    let mut letters = name.chars();
    let starts_right = letters.next().is_some_and(is_letter);
    let mut rest = 0;
    let rest_right = letters.all(|c| {
        rest += 1;
        is_letter(c) || is_number(c)
    });
    // Swift: its pattern's "$" also takes a line break after the number, which would then go into the address. Here
    // the tag ends at its last digit.
    let number_right = NUMBER.contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit());
    (starts_right && rest_right && NAME_REST.contains(&rest) && number_right)
        .then(|| format!("{name}-{number}"))
}

/// A pasted tag: full-width characters made plain, accents composed, invisible marks and outer spaces gone.
pub fn clean(tag: &str) -> String {
    let visible = tag
        .chars()
        .filter(|c| c.general_category() != GeneralCategory::Format);
    let plain: String = visible.nfkc().collect();
    plain.trim_matches(is_blank).to_string()
}

/// Swift's `CharacterSet.whitespaces`: the space separators and the tab, not line breaks.
pub(crate) fn is_blank(c: char) -> bool {
    c == '\t' || c.general_category() == GeneralCategory::SpaceSeparator
}

fn is_letter(c: char) -> bool {
    c.general_category_group() == GeneralCategoryGroup::Letter
}

fn is_number(c: char) -> bool {
    c.general_category_group() == GeneralCategoryGroup::Number
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pasted_tag_is_the_same_tag() {
        // Full-width letters, decomposed accents, a byte-order or direction mark.
        assert_eq!(
            player_id("\u{FEFF}ｐｙｘｅｅ#１１２４８\u{200E} ").as_deref(),
            Some("pyxee-11248")
        );
        assert_eq!(
            player_id("Ame\u{0301}lie#1234").as_deref(),
            Some("Amélie-1234")
        );
        assert_eq!(player_id("Player#1234").as_deref(), Some("Player-1234"));
        assert_eq!(player_id(" Player#12345 ").as_deref(), Some("Player-12345"));
        assert_eq!(player_id("Jöhn#11248").as_deref(), Some("Jöhn-11248"));
        assert_eq!(
            player_id("한국어이름#3123").as_deref(),
            Some("한국어이름-3123")
        );
    }

    #[test]
    fn what_is_not_a_tag_is_never_sent() {
        // No #, a name too short or too long or starting with a digit, a short number, other characters.
        for bad in [
            "Player1234",
            "Pl#1234",
            "ThirteenChars#1234",
            "1Player#1234",
            "Player#12",
            "Play er#1234",
            "Player#12a4",
            "Player-1234",
            "",
        ] {
            assert_eq!(player_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_edges_of_a_tag() {
        assert_eq!(player_id("Abc#123").as_deref(), Some("Abc-123"));
        assert_eq!(
            player_id("TwelveLetter#12345678").as_deref(),
            Some("TwelveLetter-12345678")
        );
        assert_eq!(player_id("Abc#123456789"), None, "a number too long");
        assert_eq!(player_id("Abc#12#34"), None);
        assert_eq!(player_id("#1234"), None);
        // Digits of another script count in the name, never in the number.
        assert_eq!(player_id("Ab٣#1234").as_deref(), Some("Ab٣-1234"));
        assert_eq!(player_id("Abc#١٢٣٤"), None);
        // A line break is no outer space, and never part of a tag.
        assert_eq!(player_id("Player#1234\n"), None);
        assert_eq!(
            player_id("\tPlayer#1234\u{3000}").as_deref(),
            Some("Player-1234")
        );
        assert_eq!(clean(" \u{200B}Ｎame＃12 "), "Name#12");
    }
}
