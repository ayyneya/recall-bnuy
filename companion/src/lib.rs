//! Discord Rich Presence for Overwatch, on its own: finds the game, follows its log, tells Discord.
//! Ported from Recall's Swift (app/Sources/Discord/DiscordPresence.swift), which is the reference.

pub mod app;
pub mod card;
pub mod career;
pub mod cli;
pub mod design;
pub mod event;
pub mod http;
pub mod ipc;
pub mod locate;
pub mod paths;
pub mod presence;
pub mod process;
pub mod quiet;
pub mod rules;

pub mod settings;
pub mod sleep;
pub mod tail;
pub mod time;
pub mod tracker;
pub mod transport;
pub mod words;

/// The app's name where the card or a file says it (Swift: Brand.name). A working name: the real one isn't chosen yet,
/// so nothing else spells it out.
pub const APP_NAME: &str = "ow-presence";

/// Milliseconds since 1970 (UTC), the log's own precision.
pub type Millis = i64;

pub fn now_millis() -> Millis {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as Millis)
}

/// A random UUID (version 4 layout) from the standard library's OS-seeded hasher: fine for nonces and party ids,
/// not for secrets.
pub fn random_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let half = || {
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
    };
    let (a, b) = (half(), half());
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xfff,
        0x8000 | ((b >> 48) & 0x3fff),
        b & 0xffff_ffff_ffff
    )
}

/// After a burst of work (a look at the profile, the history read or written) what it freed goes back to the
/// system. glibc keeps freed memory for the next burst, which here is ten minutes or a night away; the other
/// systems' allocators hand it back themselves, so there this does nothing.
pub(crate) fn give_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim takes no pointer and gives none: it only returns free pages of the allocator's own to
    // the system, under the allocator's own locks, and may be called from any thread at any time.
    unsafe {
        libc::malloc_trim(0);
    }
}
