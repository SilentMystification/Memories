//! Every key and what it does, in one table. The app looks up what was pressed here, the
//! buttons take the keys that they name from here, and a test compares the help with it.
//!
//! A stroke is a character, or the name of a key without one, such as `F1` or `Left`, with
//! `Ctrl+` and `Shift+` before it where those count. `Ctrl` is Command on a Mac. A small
//! letter stands for the capital one as well, unless that has a line of its own.

use crate::Key;

/// Of the strokes of a command, the first is the one that its button names.
pub(crate) const KEYS: &[(&str, Key)] = &[
    // Around the photos.
    ("Left", Key::Left),
    ("Right", Key::Right),
    ("Up", Key::Up),
    ("Down", Key::Down),
    ("Shift+Left", Key::Tilt(false)),
    ("Shift+Right", Key::Tilt(true)),
    ("Home", Key::Home),
    // As in browsers. Plus needs shift on some keyboards.
    ("+", Key::Plus),
    ("=", Key::Plus),
    ("Ctrl++", Key::Plus),
    ("Ctrl+=", Key::Plus),
    ("-", Key::Minus),
    ("Ctrl+-", Key::Minus),
    ("Ctrl+_", Key::Minus),
    ("Ctrl+0", Key::Fit),
    ("Ctrl+)", Key::Fit),
    ("Esc", Key::Escape),
    ("Back", Key::Escape),
    ("Forward", Key::Forward),
    ("Enter", Key::Enter),
    // While a group is chosen: and others.
    ("Ctrl+Enter", Key::Enter),
    ("Space", Key::Space),
    ("Tab", Key::Tab(false)),
    ("Shift+Tab", Key::Tab(true)),
    ("Backspace", Key::Backspace),
    ("Ctrl+Backspace", Key::EraseWord),
    ("Ctrl+Delete", Key::EraseWord),
    ("Delete", Key::Remove),
    // The window and its parts.
    ("Ctrl+Tab", Key::NextTab(false)),
    ("Ctrl+Shift+Tab", Key::NextTab(true)),
    ("Ctrl+w", Key::CloseTab),
    ("f", Key::Fullscreen),
    ("F11", Key::Fullscreen),
    ("m", Key::Menu),
    ("Menu", Key::Menu),
    ("Shift+F10", Key::Menu),
    (",", Key::Settings),
    ("F1", Key::Help),
    ("F3", Key::Debug),
    ("Shift+F3", Key::Profile),
    ("F4", Key::Random),
    ("Shift+F4", Key::RandomBack),
    // The library. The key with the tilde, with or without shift: on some keyboards it waits
    // for another letter, so there are others.
    ("Ctrl+f", Key::Search),
    ("~", Key::Search),
    ("`", Key::Search),
    ("/", Key::Search),
    ("t", Key::Timeline),
    ("v", Key::Grid),
    ("h", Key::GroupColors),
    ("F9", Key::Groups),
    ("j", Key::Trips),
    ("o", Key::AddFolder),
    ("Ctrl+i", Key::Import),
    ("Ctrl+r", Key::Rescan),
    ("d", Key::FindDuplicates),
    ("F7", Key::People),
    ("F5", Key::Slides),
    ("a", Key::Slides),
    ("F6", Key::Map),
    ("w", Key::Map),
    ("F8", Key::Sort),
    ("q", Key::Sort),
    // Photos.
    ("s", Key::Select),
    ("l", Key::Select),
    ("Ctrl+a", Key::SelectAll),
    ("Ctrl+Shift+i", Key::Invert),
    ("p", Key::Flag(true)),
    ("x", Key::Flag(false)),
    ("g", Key::AddToGroup),
    ("k", Key::Keywords),
    ("e", Key::Eyes),
    ("F2", Key::Rename),
    // Changes.
    ("r", Key::Turn(true)),
    ("R", Key::Turn(false)),
    ("c", Key::Edit),
    ("b", Key::Original),
    ("Ctrl+c", Key::CopyFile),
    ("Ctrl+Shift+c", Key::CopyJpeg),
    ("Ctrl+x", Key::Cut),
    ("Ctrl+v", Key::PasteEdit),
    ("Ctrl+z", Key::Undo),
    ("Ctrl+Shift+z", Key::Redo),
    ("Ctrl+y", Key::Redo),
];

/// What a stroke does. `text` is the character or the name of the key, without what was
/// held, and `shift` and `ctrl` say what was.
pub fn key_for(text: &str, shift: bool, ctrl: bool) -> Option<Key> {
    let digit = text.parse::<u8>().ok().filter(|_| text.len() == 1);
    if let Some(digit) = digit.filter(|_| !ctrl) {
        return Some(Key::Digit(digit));
    }
    let find = |stroke: String| {
        let found = KEYS.iter().find(|(known, _)| *known == stroke);
        found.map(|(_, key)| *key)
    };
    // Only one letter has a small and a capital form, names are as they are.
    let small = match text.chars().count() {
        1 => text.to_lowercase(),
        _ => text.to_owned(),
    };
    let held = if ctrl { "Ctrl+" } else { "" };
    // With shift if that has a line, and as without it otherwise.
    let shifted = shift.then(|| find(format!("{held}Shift+{small}")));
    let own = || (!ctrl).then(|| find(text.to_owned())).flatten();
    shifted
        .flatten()
        .or_else(own)
        .or_else(|| find(format!("{held}{small}")))
}

/// Whether a key that is held down does this again and again. Not with random photos: one
/// press is one step.
pub fn repeats(key: Key) -> bool {
    !matches!(key, Key::Random | Key::RandomBack)
}

/// The stroke of a command as people write it, such as "Ctrl + I".
pub(crate) fn written(key: Key) -> String {
    let stroke = KEYS.iter().find(|(_, known)| *known == key);
    let Some((stroke, _)) = stroke else {
        return String::new();
    };
    let (held, last) = match stroke.strip_prefix("Ctrl+") {
        Some(last) => ("Ctrl + ", last),
        None => ("", *stroke),
    };
    match last.chars().count() {
        1 => format!("{held}{}", last.to_uppercase()),
        _ => format!("{held}{last}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::help;

    #[test]
    fn no_stroke_does_two_things() {
        let mut seen = std::collections::HashSet::new();
        for (stroke, _) in KEYS {
            assert!(seen.insert(*stroke), "{stroke} is there twice");
        }
    }

    #[test]
    fn strokes_are_found_with_and_without_what_is_held() {
        assert_eq!(key_for("r", false, false), Some(Key::Turn(true)));
        assert_eq!(key_for("R", true, false), Some(Key::Turn(false)));
        assert_eq!(key_for("G", true, false), Some(Key::AddToGroup));
        assert_eq!(key_for("0", false, false), Some(Key::Digit(0)));
        assert_eq!(key_for("0", false, true), Some(Key::Fit));
        assert_eq!(key_for("Z", true, true), Some(Key::Redo));
        assert_eq!(key_for("z", false, true), Some(Key::Undo));
        assert_eq!(key_for("Left", true, false), Some(Key::Tilt(false)));
        assert_eq!(key_for("Esc", true, false), Some(Key::Escape));
        assert_eq!(key_for("g", false, true), None);
        assert_eq!(key_for("j", false, false), Some(Key::Trips));
        for (shift, back) in [(false, Key::Random), (true, Key::RandomBack)] {
            assert_eq!(key_for("F4", shift, false), Some(back));
            assert!(!repeats(back) && repeats(Key::Right));
        }
    }

    /// Every key that the help names does something.
    #[test]
    fn the_keys_of_the_help_are_known() {
        // What the mouse does, and what stands between the first and the last digit.
        const OTHER: [&str; 9] = [
            "Arrows",
            "Wheel",
            "Drag",
            "Click",
            "Double click",
            "Right click",
            "–",
            "0 to 5",
            "1 to 9",
        ];
        let mut checked = 0;
        for (heading, rows) in help::SHORTCUTS {
            for &text in rows.iter().flat_map(|(keys, _)| keys.iter()) {
                let mouse = ["click", "drag"].iter().any(|how| text.ends_with(how));
                if OTHER.contains(&text) || mouse || text == "6 to 9" {
                    continue;
                }
                let mut rest = text;
                let mut held = |name: &str| {
                    let found = rest.strip_prefix(name).filter(|rest| !rest.is_empty());
                    rest = found.unwrap_or(rest);
                    found.is_some()
                };
                let (ctrl, shift) = (held("Ctrl "), held("Shift "));
                let name = match rest {
                    "←" => "Left".to_owned(),
                    "→" => "Right".to_owned(),
                    "↑" => "Up".to_owned(),
                    "↓" => "Down".to_owned(),
                    "Del" => "Delete".to_owned(),
                    // A capital letter in the help is the key without shift.
                    letter if letter.len() == 1 => match shift && !ctrl {
                        true => letter.to_owned(),
                        false => letter.to_lowercase(),
                    },
                    other => other.to_owned(),
                };
                let found = key_for(&name, shift, ctrl);
                assert!(found.is_some(), "{heading}: {text}");
                checked += 1;
            }
        }
        assert!(checked > 60, "only {checked} were checked");
    }
}
