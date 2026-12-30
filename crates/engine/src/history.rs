//! What the user did, to undo it and to do it again.
//!
//! Every state of the groups, stars and keywords is an [`Arc`] that shares all lists of
//! photos that did not change, so keeping the state before and after costs little.
//! Lasts until the program ends.

use crate::edits::Changes;
use crate::overview::Told;
use crate::Preferences;
use memories_catalog::{Clock, FaceTold, Fields, Union, Value};
use memories_core::{FolderId, PhotoId};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Older actions are forgotten, also if all of them together hold too much memory.
const MOST: usize = 200;
/// A slider changes the settings at each step. That is one action.
const SAME: Duration = Duration::from_millis(1200);

/// All groups, and what was said about some faces, before and after.
pub(crate) type FacesTold = [(Arc<Fields>, Vec<(u32, FaceTold)>); 2];

/// Notes before and after.
pub(crate) type Noted = [Vec<(PhotoId, Option<Arc<str>>)>; 2];

/// State before and after.
#[derive(Clone, Debug)]
pub(crate) enum Change {
    Fields(Arc<Fields>, Arc<Fields>),
    Preferences(Box<[Preferences; 2]>),
    Clocks(Arc<Vec<Clock>>, Arc<Vec<Clock>>),
    Edits(Arc<Changes>),
    Facts(Arc<Told>),
    Notes(Arc<Noted>),
    Faces(Arc<FacesTold>),
    /// Whether it is shown.
    Folder(FolderId, [bool; 2]),
}

#[derive(Clone, Debug)]
pub(crate) struct Action {
    pub name: String,
    pub change: Change,
    bytes: usize,
    at: Instant,
}

impl Change {
    /// The photos that are not as before.
    pub fn photos(&self) -> Vec<PhotoId> {
        fn first<T>(side: &[(PhotoId, T)]) -> Vec<PhotoId> {
            side.iter().map(|(photo, _)| *photo).collect()
        }
        let (before, after) = match self {
            Self::Fields(before, after) => (before, after),
            Self::Faces(told) => (&told[0].0, &told[1].0),
            Self::Facts(told) => return first(&told[0]),
            Self::Notes(noted) => return first(&noted[0]),
            Self::Edits(changes) => return first(&changes[0]),
            _ => return Vec::new(),
        };
        let mut out = HashSet::new();
        for (some, other) in [(before, after), (after, before)] {
            for value in &some.values {
                let other = other.value(value.id).map(|other| &other.photos);
                if other.is_some_and(|other| Arc::ptr_eq(other, &value.photos)) {
                    continue;
                }
                let had: HashSet<PhotoId> = other.iter().flat_map(|o| o.iter().copied()).collect();
                out.extend(value.photos.iter().copied().filter(|p| !had.contains(p)));
            }
        }
        let mut out: Vec<PhotoId> = out.into_iter().collect();
        out.sort_unstable();
        out
    }

    /// Bytes that are only kept for this: lists of photos that are others before and
    /// after. All others are shared.
    fn bytes(&self) -> usize {
        let (before, after) = match self {
            Self::Fields(before, after) => (before, after),
            Self::Faces(told) => (&told[0].0, &told[1].0),
            Self::Facts(told) => return told.iter().map(|side| size_of_val(&side[..])).sum(),
            Self::Notes(noted) => return noted.iter().map(|side| size_of_val(&side[..])).sum(),
            Self::Edits(changes) => return changes.iter().map(|side| size_of_val(&side[..])).sum(),
            _ => return 0,
        };
        let only = |some: &Fields, other: &Fields| -> usize {
            let kept = |value: &&Value| {
                let other = other.value(value.id);
                other.is_none_or(|other| !Arc::ptr_eq(&other.photos, &value.photos))
            };
            let lists = some.values.iter().filter(kept);
            let lists: usize = lists.map(|value| size_of_val(&value.photos[..])).sum();
            let merged = some.values.iter().filter(|value| {
                let other = other.value(value.id);
                other.is_none_or(|other| !Arc::ptr_eq(&other.unions, &value.unions))
            });
            let unions = merged.flat_map(|value| value.unions.iter());
            lists + unions.map(Union::size).sum::<usize>() * size_of::<PhotoId>()
        };
        only(before, after) + only(after, before)
    }
}

pub(crate) struct History {
    done: Vec<Action>,
    undone: Vec<Action>,
    /// Bytes that all actions may hold.
    limit: usize,
}

impl Default for History {
    fn default() -> Self {
        Self {
            done: Vec::new(),
            undone: Vec::new(),
            limit: usize::MAX,
        }
    }
}

impl History {
    pub fn with_limit(limit: usize) -> Self {
        Self {
            limit,
            ..Default::default()
        }
    }

    /// Forgets the oldest actions if all of them hold more. The last one always stays.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
        self.forget();
    }

    fn forget(&mut self) {
        let mut held: usize = self.undone.iter().map(|action| action.bytes).sum();
        let mut kept = 0;
        for action in self.done.iter().rev() {
            held += action.bytes;
            if kept == MOST || kept > 0 && held > self.limit {
                break;
            }
            kept += 1;
        }
        self.done.drain(..self.done.len() - kept);
    }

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
        self.done.push(Action {
            name,
            bytes: change.bytes(),
            change,
            at: now,
        });
        self.forget();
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
    use memories_core::PhotoId;

    /// Changing a group of a million photos again and again must not fill the memory.
    #[test]
    fn large_actions_are_forgotten_sooner() {
        let with = |photos: std::ops::Range<u64>| {
            let value = |id, photos: Vec<PhotoId>| Value {
                id,
                field: 1,
                name: String::new(),
                photos: Arc::new(photos),
                things: Default::default(),
                color: 0,
                number: 0,
                emblem: 0,
                trip: None,
                unions: Default::default(),
            };
            Fields {
                fields: Vec::new(),
                values: vec![value(1, photos.map(PhotoId).collect())],
            }
        };
        let mut history = History::default();
        history.set_limit(100_000);
        let mut before = Arc::new(with(0..1000));
        for i in 0..50 {
            let after = Arc::new(with(i..1000 + i));
            history.add(format!("{i}"), Change::Fields(before, after.clone()));
            before = after;
        }
        // Each holds two lists of 8000 bytes.
        assert_eq!(history.done.len(), 6);
        // What is shared costs nothing.
        for _ in 0..50 {
            history.add(
                "small".into(),
                Change::Fields(before.clone(), before.clone()),
            );
        }
        assert_eq!(history.done.len(), 56);
        history.set_limit(0);
        assert_eq!(history.names()[0].as_deref(), Some("small"));
        history.add("large".into(), Change::Fields(with(0..9000).into(), before));
        assert_eq!(
            history.names()[0].as_deref(),
            Some("large"),
            "the last one stays"
        );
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
