//! Writes small files beside the photos of the user. Only after the user has confirmed it; see
//! `CLAUDE.md`.

pub(crate) use memories_faults::whole::{alone, name_copy, write};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// One at a time writes such files and the lists of what they were.
pub(crate) fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}
