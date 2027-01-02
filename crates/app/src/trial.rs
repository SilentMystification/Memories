//! A graphics card that the user has chosen for drawing is used from the next start on. If its
//! driver takes the program down before the library shows, the start after that goes without
//! it, because nobody could choose another one then.

use memories_log::debug;
use std::fs;
use std::path::{Path, PathBuf};

fn file(library: &Path) -> PathBuf {
    library.join("trying-card.txt")
}

/// Before the card with this key is opened. `false` if that has failed the last time.
pub fn begin(library: &Path, key: &str) -> bool {
    let file = file(library);
    if key.is_empty() {
        return true;
    }
    if fs::read_to_string(&file).is_ok_and(|last| last == key) {
        // The user can choose it once more.
        let _ = fs::remove_file(&file);
        return false;
    }
    if let Err(error) = memories_faults::whole::replace(&file, key.as_bytes()) {
        debug!("a failure of the graphics card would not be noticed: {error}");
    }
    true
}

/// It has drawn the library, or the program ends in order.
pub fn passed(library: &Path) {
    let _ = fs::remove_file(file(library));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_that_fails_is_left_out_once() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path();
        assert!(begin(library, "") && begin(library, "1:2"));
        // The program did not get to its end.
        assert!(!begin(library, "1:2"));
        assert!(begin(library, "1:2"), "chosen again");
        passed(library);
        assert!(begin(library, "1:2"));
        assert!(begin(library, "1:3"), "another one");
        passed(library);
        // Without a folder, it is used as before.
        assert!(begin(&library.join("none"), "1:2"));
    }
}
