//! What the user did, to undo it and to do it again.
//!
//! Every state of the groups, stars and keywords is an [`Arc`] that shares all lists of
//! photos that did not change, so keeping the state before and after costs little.
//! Lasts until the program ends.

use crate::Preferences;
use memories_catalog::Fields;
use memories_core::FolderId;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Older actions are forgotten.
const MOST: usize = 200;
/// A slider changes the settings at each step. That is one action.
const SAME: Duration = Duration::from_millis(1200);

/// State before and after.
#[derive(Clone, Debug)]
pub(crate) enum Change {
    Fields(Arc<Fields>, Arc<Fields>),
    Preferences(Box<[Preferences; 2]>),
    /// Whether it is shown.
    Folder(FolderId, [bool; 2]),
}

#[derive(Clone, Debug)]
pub(crate) struct Action {
    pub name: String,
    pub change: Change,
    at: Instant,
}

#[derive(Default)]
pub(crate) struct History {
    done: Vec<Action>,
    undone: Vec<Action>,
}

impl History {
    pub fn add(&mut self, name: String, change: Change) {
        self.undone.clear();
        let now = Instant::now();
        if let (Change::Preferences(new), Some(last)) = (&change, self.done.last_mut()) {
            let recent = now.duration_since(last.at) < SAME && last.name == name;
            if let (true, Change::Preferences(old)) = (recent, &mut last.change) {
                old[1] = new[1].clone();
                last.at = now;
                return;
            }
        }
        if self.done.len() == MOST {
            self.done.remove(0);
        }
        self.done.push(Action {
            name,
            change,
            at: now,
        });
    }

    /// The action to take back, or to do again. Call [`History::moved`] afterwards.
    pub fn next(&self, undo: bool) -> Option<&Action> {
        if undo { &self.done } else { &self.undone }.last()
    }

    pub fn moved(&mut self, undo: bool) {
        let (from, to) = if undo {
            (&mut self.done, &mut self.undone)
        } else {
            (&mut self.undone, &mut self.done)
        };
        to.extend(from.pop());
    }

    /// Names of what can be undone and done again.
    pub fn names(&self) -> [Option<String>; 2] {
        [true, false].map(|undo| self.next(undo).map(|action| action.name.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spacing(from: u8, to: u8) -> Change {
        let with = |spacing| Preferences {
            spacing,
            ..Default::default()
        };
        Change::Preferences(Box::new([with(from), with(to)]))
    }

    #[test]
    fn steps_of_a_slider_are_one_action() {
        let mut history = History::default();
        history.add("Density".into(), spacing(100, 90));
        history.add("Density".into(), spacing(90, 80));
        assert_eq!(history.done.len(), 1);
        let Change::Preferences(both) = &history.next(true).unwrap().change else {
            panic!("not the settings")
        };
        assert_eq!([both[0].spacing, both[1].spacing], [100, 80]);
        history.add("Font".into(), spacing(80, 80));
        assert_eq!(history.done.len(), 2);
    }

    #[test]
    fn a_new_action_replaces_those_that_were_undone() {
        let mut history = History::default();
        let folder = |id| Change::Folder(FolderId(id), [true, false]);
        history.add("A".into(), folder(1));
        history.add("B".into(), folder(2));
        let name = |text: &str| Some(text.to_owned());
        assert_eq!(history.names(), [name("B"), None]);
        history.moved(true);
        assert_eq!(history.names(), [name("A"), name("B")]);
        history.moved(false);
        assert_eq!(history.names(), [name("B"), None]);
        history.moved(true);
        history.add("C".into(), folder(3));
        assert_eq!(history.names(), [name("C"), None]);
        (0..2 * MOST).for_each(|i| history.add(format!("{i}"), folder(4)));
        assert_eq!(history.done.len(), MOST);
    }
}
