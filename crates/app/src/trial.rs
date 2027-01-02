//! A driver of a graphics card can take the program down at the start, again and again, and
//! nobody could choose another card then. So each one that is opened before the library shows is
//! noted, and one that did not get there is left out at the next start.
//!
//! One that the user has chosen has one try, and can be chosen again. The best one, which is used
//! without a choice, has two in a row: the program may have ended for another reason, such as a
//! power failure. A new version of the program tries all of them again.

use memories_log::debug;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// Starts in a row that fail with a card that the user did not choose.
const TRIES: u32 = 2;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Notes {
    /// Starts that did not get to their end, and this one, if it has not yet.
    begun: u32,
    /// The card that draws, or that is meant to. Empty until it is known.
    draws: String,
    /// Being opened right now, for whatever use.
    opening: Vec<String>,
    left_out: Vec<String>,
}

/// What to do at this start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// The one that the user has chosen can be used.
    pub chosen: bool,
    pub left_out: Vec<String>,
    /// One was left out just now.
    pub new: bool,
}

/// Until the library shows. Cards are opened on other threads too.
static NOW: Mutex<Option<(PathBuf, String, Notes)>> = Mutex::new(None);

fn file(library: &Path) -> PathBuf {
    library.join("trying-card.txt")
}

fn read(library: &Path, version: &str) -> Notes {
    let text = fs::read_to_string(file(library)).unwrap_or_default();
    let mut lines = text.lines();
    let mut out = Notes::default();
    if lines.next() != Some(version) {
        return out;
    }
    for (what, value) in lines.filter_map(|line| line.split_once('\t')) {
        match what {
            "begun" => out.begun = value.parse().unwrap_or(0),
            "draws" => out.draws = value.into(),
            "opening" => out.opening.push(value.into()),
            "out" => out.left_out.push(value.into()),
            _ => {}
        }
    }
    out
}

fn write(library: &Path, version: &str, notes: &Notes) {
    let file = file(library);
    if notes.begun == 0 && notes.left_out.is_empty() {
        let _ = fs::remove_file(file);
        return;
    }
    let mut text = format!(
        "{version}\nbegun\t{}\ndraws\t{}\n",
        notes.begun, notes.draws
    );
    let opening = notes.opening.iter().map(|key| ("opening", key));
    for (what, key) in opening.chain(notes.left_out.iter().map(|key| ("out", key))) {
        text += &format!("{what}\t{key}\n");
    }
    if let Err(error) = memories_faults::whole::replace(&file, text.as_bytes()) {
        debug!("a failure of the graphics card would not be noticed: {error}");
    }
}

/// What the last start has left, and what follows from it. `key` is what the user has chosen, or
/// empty.
fn decide(mut notes: Notes, key: &str) -> (Notes, Choice) {
    let mut new = false;
    if notes.begun > 0 {
        // What was being opened is more likely than what had worked until then.
        let mut culprits = std::mem::take(&mut notes.opening);
        if culprits.is_empty() {
            culprits.push(notes.draws.clone());
        }
        let chosen = !key.is_empty() && culprits.iter().any(|one| one == key);
        if chosen || notes.begun >= TRIES {
            culprits.retain(|one| !one.is_empty() && !notes.left_out.contains(one));
            new = !culprits.is_empty();
            notes.left_out.append(&mut culprits);
            notes.begun = 0;
        }
    } else {
        // The last start was fine, so the user has chosen it after that.
        notes.left_out.retain(|one| one != key);
    }
    let chosen = key.is_empty() || !notes.left_out.iter().any(|one| one == key);
    notes.begun += 1;
    notes.draws = if chosen { key.into() } else { String::new() };
    let left_out = notes.left_out.clone();
    (
        notes,
        Choice {
            chosen,
            left_out,
            new,
        },
    )
}

/// Before any card is opened.
pub fn begin(library: &Path, key: &str, version: &str) -> Choice {
    let (notes, choice) = decide(read(library, version), key);
    write(library, version, &notes);
    let mut now = NOW.lock().unwrap_or_else(PoisonError::into_inner);
    *now = Some((library.to_owned(), version.to_owned(), notes));
    choice
}

fn change(change: impl FnOnce(&mut Notes)) {
    let mut now = NOW.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((library, version, notes)) = &mut *now {
        let before = notes.clone();
        change(notes);
        if *notes != before {
            write(library, version, notes);
        }
    }
}

/// For [`memories_gpu::Gpu::tell_of_opening`].
pub fn opening(key: &str, begins: bool) {
    change(
        |notes| match notes.opening.iter().position(|one| one == key) {
            Some(at) if !begins => {
                notes.opening.remove(at);
            }
            _ if begins => notes.opening.push(key.into()),
            _ => {}
        },
    );
}

/// This one draws the window.
pub fn draws(key: &str) {
    change(|notes| notes.draws = key.into());
}

/// The library shows, or the program ends in order.
pub fn passed() {
    change(|notes| {
        *notes = Notes {
            left_out: std::mem::take(&mut notes.left_out),
            ..Default::default()
        }
    });
    *NOW.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A start after which the program is gone.
    fn fails(notes: &mut Notes, key: &str, draws: &str) -> Choice {
        let (mut next, choice) = decide(notes.clone(), key);
        next.draws = draws.into();
        *notes = next;
        choice
    }

    fn passes(notes: &mut Notes, key: &str) -> Choice {
        let (next, choice) = decide(notes.clone(), key);
        notes.left_out = next.left_out;
        (notes.begun, notes.draws) = (0, String::new());
        choice
    }

    #[test]
    fn a_chosen_card_that_fails_is_left_out_until_it_is_chosen_again() {
        let mut notes = Notes::default();
        assert!(fails(&mut notes, "slow", "slow").chosen);
        let next = passes(&mut notes, "slow");
        assert!(!next.chosen && next.new && next.left_out == ["slow"]);
        // The choice was taken back, and the user has made it once more.
        let next = passes(&mut notes, "");
        assert!(next.chosen && !next.new && next.left_out == ["slow"]);
        let next = passes(&mut notes, "slow");
        assert!(next.chosen && next.left_out.is_empty());
    }

    #[test]
    fn the_best_card_has_two_tries_and_then_the_next_one_draws() {
        let mut notes = Notes::default();
        fails(&mut notes, "", "best");
        assert!(passes(&mut notes, "").left_out.is_empty(), "a power cut");
        fails(&mut notes, "", "best");
        assert!(fails(&mut notes, "", "best").left_out.is_empty());
        assert_eq!(fails(&mut notes, "", "next").left_out, ["best"]);
        fails(&mut notes, "", "next");
        let last = passes(&mut notes, "");
        assert!(last.new && last.left_out == ["best", "next"]);
        assert!(!passes(&mut notes, "").new, "told once");
    }

    #[test]
    fn the_card_that_was_being_opened_is_the_one() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..TRIES {
            begin(dir.path(), "", "1");
            draws("good");
            opening("second", true);
            opening("third", true);
            opening("third", false);
        }
        let choice = begin(dir.path(), "", "1");
        assert_eq!(choice.left_out, ["second"]);
        passed();
        assert_eq!(begin(dir.path(), "", "1").left_out, ["second"]);
        passed();
        // Its driver may work with this one.
        assert!(begin(dir.path(), "", "2").left_out.is_empty());
        passed();
        assert!(!file(dir.path()).exists());
    }
}
