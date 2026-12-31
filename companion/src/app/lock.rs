//! One instance at a time: two would both write the history and both put a card up.
//!
//! A file in the data folder, locked by the system for as long as the program holds it open. A run that crashed
//! holds nothing: the system lets go of the lock with the process, so nothing is ever left stuck. The file itself
//! stays; it is empty.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::Path;

/// The lock file's name in the data folder.
pub const FILE: &str = "ow-presence.lock";

/// This program, running: let go of when dropped, or when the process ends however it ends.
#[derive(Debug)]
pub struct Instance {
    _held: File,
}

impl Instance {
    /// Takes the lock in this folder (made if it isn't there). None when another instance holds it.
    pub fn take(folder: &Path) -> io::Result<Option<Self>> {
        fs::create_dir_all(folder)?;
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        let file = options.open(folder.join(FILE))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _held: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    /// Whether an instance is running in this folder, asked without disturbing it.
    pub fn running(folder: &Path) -> bool {
        folder.join(FILE).exists() && matches!(Self::take(folder), Ok(None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::TempFolder;

    #[test]
    fn one_at_a_time_and_nothing_left_stuck() {
        let folder = TempFolder::new("lock");
        let data = folder.path("data");
        assert!(!Instance::running(&data));
        let first = Instance::take(&data).unwrap().expect("the first takes it");
        assert!(data.join(FILE).is_file());
        assert!(
            Instance::take(&data).unwrap().is_none(),
            "a second is refused"
        );
        assert!(Instance::running(&data));
        // Gone (quit, or crashed: the system lets go either way), the file is still there and holds no one back.
        drop(first);
        assert!(data.join(FILE).is_file());
        assert!(!Instance::running(&data));
        assert!(Instance::take(&data).unwrap().is_some());
    }
}
