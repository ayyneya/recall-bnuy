//! The card's words, in English whatever the computer's language (Swift: CardWords).

/// The words with `{0}`, `{1}`… filled in from `values` (Swift: CardWords.text). A brace that isn't a known number
/// stays as written.
pub fn text(english: &str, values: &[&str]) -> String {
    if values.is_empty() {
        return english.to_string();
    }
    let mut result = String::with_capacity(english.len());
    let mut rest = english;
    while let Some(open) = rest.find('{') {
        result.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let filled = after.find('}').and_then(|close| {
            let index: usize = after[..close].parse().ok()?;
            Some((values.get(index)?, close))
        });
        match filled {
            Some((value, close)) => {
                result.push_str(value);
                rest = &after[close + 1..];
            }
            None => {
                result.push('{');
                rest = after;
            }
        }
    }
    result + rest
}

#[cfg(test)]
mod tests {
    use super::text;

    #[test]
    fn fills_the_numbered_places() {
        assert_eq!(text("Comp {0}–{1}", &["2", "1"]), "Comp 2–1");
        assert_eq!(text("{1} then {0}", &["a", "b"]), "b then a");
        assert_eq!(text("{0}{0}", &["x"]), "xx");
        assert_eq!(text("In Menus", &[]), "In Menus");
        assert_eq!(text("{0}", &[]), "{0}");
        assert_eq!(text("{2} {x} {", &["a"]), "{2} {x} {");
        assert_eq!(text("{0} {", &["a"]), "a {");
    }
}
