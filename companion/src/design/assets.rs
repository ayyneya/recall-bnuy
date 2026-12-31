//! What Discord loads for the card's own pictures, and where its first button leads (Swift: DiscordAssets, and
//! Brand's name and repository). The application id the card runs under is in `crate::settings`.
//!
//! The addresses are Swift's own: the pictures live there, and a card must look the same from both apps.

/// The repository's address up to the pictures' folder, at the fixed tag.
macro_rules! official {
    () => {
        "https://raw.githubusercontent.com/ayyneya/recall-bnuy/discord-art-1/app/Resources/"
    };
}

/// The repository the pictures are in (Swift: Brand.forkPath).
pub const FORK_PATH: &str = "ayyneya/recall-bnuy";
/// Pictures load from the repository at a fixed tag, so a later rename on main can't break an installed card.
pub const TAG: &str = "discord-art-1";
// Swift: a test build can point `preview` at a branch whose pictures aren't on the tag yet; not here.
pub const OFFICIAL: &str = official!();

/// The app's badge (Recall's icon) and the Mac badge (scripts/mac_badge.swift).
pub const BADGE_FILE: &str = "AppIcon.png";
pub const MAC_BADGE_FILE: &str = "MacBadge.png";
/// The app's own icon, beside its other pictures.
pub const BADGE: &str = concat!(official!(), "AppIcon.png");
pub const MAC_BADGE: &str = concat!(official!(), "Discord/MacBadge.png");

/// The feature's own pictures, in app/Resources/Discord.
// Swift: appendingPathComponent, which also escapes a name; these are the card's own file names.
pub fn art(file: &str) -> String {
    format!("{OFFICIAL}Discord/{file}")
}

/// Recall, and where the card's first button leads when the game is played with it ("Get Recall for Mac"): Swift's
/// Brand.name, Brand.repositoryPath and Brand.repository, so that card reads the same from both apps.
// Swift: every card names Recall. Here only a game played with Recall does (card::PlayedWith).
pub const RECALL: &str = "Recall";
pub const RECALL_REPOSITORY_PATH: &str = "AsherJN/recall";
pub const RECALL_REPOSITORY: &str = "https://github.com/AsherJN/recall";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::template::CardArt;
    use std::path::Path;

    /// Swift: DiscordCardTests.promises (its last lines) and DiscordPresenceTests.cards (https).
    #[test]
    fn every_picture_is_in_the_repository_under_its_tag() {
        assert_eq!(TAG, "discord-art-1");
        assert!(OFFICIAL.contains(&format!("/{FORK_PATH}/{TAG}/")));
        assert!(OFFICIAL.starts_with("https://") && OFFICIAL.ends_with("/app/Resources/"));
        let resources = Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/Resources");
        assert!(resources.join(BADGE_FILE).is_file());
        assert_eq!(BADGE, format!("{OFFICIAL}{BADGE_FILE}"));
        assert!(BADGE.ends_with("/app/Resources/AppIcon.png"));
        assert_eq!(MAC_BADGE, art(MAC_BADGE_FILE));
        let files = CardArt::ALL.iter().map(|art| art.file());
        for file in std::iter::once(MAC_BADGE_FILE).chain(files) {
            assert!(resources.join("Discord").join(file).is_file(), "{file}");
            let address = art(file);
            assert!(
                address.ends_with(&format!("/app/Resources/Discord/{file}")),
                "{file}"
            );
            assert!(crate::rules::image(&address).is_some(), "{file}");
        }
        assert!(crate::rules::image(BADGE).is_some());
    }

    #[test]
    fn the_first_button_leads_to_recalls_repository() {
        assert_eq!(
            RECALL_REPOSITORY,
            format!("https://github.com/{RECALL_REPOSITORY_PATH}")
        );
        assert_eq!(RECALL_REPOSITORY, "https://github.com/AsherJN/recall");
        assert!(!RECALL_REPOSITORY.contains('?'));
        assert_eq!(RECALL, "Recall");
    }
}
