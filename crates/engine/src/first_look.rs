//! What the window needs before the library is open: its colors, and whether anything may move.
//! They are in a small file of our own beside the catalog, because that takes too long to open.

use crate::Preferences;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

const FILE: &str = "look.txt";
/// The name of a theme is short.
const LONGEST: u64 = 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FirstLook {
    /// See [`Preferences::theme`]. Empty if nothing is known.
    pub theme: String,
    /// See [`Preferences::still`].
    pub still: bool,
    /// See [`Preferences::drawing_gpu`].
    pub gpu: String,
}

impl FirstLook {
    /// As it was at the last time. Reads one short file.
    pub fn read(data_dir: &Path) -> Self {
        let mut text = String::new();
        let file = File::open(data_dir.join(FILE));
        let read = file.and_then(|file| file.take(LONGEST).read_to_string(&mut text));
        if read.is_err() {
            return Self::default();
        }
        let mut lines = text.lines();
        Self {
            theme: lines.next().unwrap_or_default().to_owned(),
            still: lines.next() == Some("still"),
            gpu: lines.next().unwrap_or_default().to_owned(),
        }
    }

    /// Remembers it for the next start. Without it, that only has the usual colors, so
    /// nobody is told if it cannot be written.
    pub(crate) fn keep(data_dir: &Path, preferences: &Preferences) {
        let new = Self {
            theme: preferences.theme.clone(),
            still: preferences.still,
            gpu: preferences.drawing_gpu.clone(),
        };
        if Self::read(data_dir) == new {
            return;
        }
        let text = format!(
            "{}\n{}\n{}\n",
            new.theme,
            if new.still { "still" } else { "moving" },
            new.gpu,
        );
        let beside = data_dir.join("look.new");
        if let Err(error) =
            fs::write(&beside, text).and_then(|()| fs::rename(&beside, data_dir.join(FILE)))
        {
            memories_log::debug!("the colors for the next start are not saved: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_there_before_the_library() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(FirstLook::read(dir.path()), FirstLook::default());
        for (theme, still) in [("Paper", true), ("Ember", false)] {
            let preferences = Preferences {
                theme: theme.into(),
                still,
                drawing_gpu: "10de:2206 #2".into(),
                ..Default::default()
            };
            FirstLook::keep(dir.path(), &preferences);
            let read = FirstLook::read(dir.path());
            assert_eq!((read.theme.as_str(), read.still), (theme, still));
            assert_eq!(read.gpu, "10de:2206 #2");
        }
        // Whatever is in it does no harm.
        fs::write(dir.path().join(FILE), [0xFF; 5000]).unwrap();
        assert_eq!(FirstLook::read(dir.path()), FirstLook::default());
    }
}
