//! What is done about failures of the library itself. Every one that a job or a change meets
//! comes to [`Coordinator::fault`], and only its [`Kind`] decides:
//!
//! - **Full disk:** work in the background waits, the user is told once, and it goes on by
//!   itself when there is space again.
//! - **Damaged:** work in the background stops, and the best way back is looked for, which the
//!   user can take with one click.
//! - **Anything else:** is told, and the other work goes on.
//!
//! See "Failures" in `docs/architecture.md`.

use super::*;
use memories_faults::{Fault, Kind, Past};

/// Between two looks for space on a full disk.
const ROOM_INTERVAL: Duration = Duration::from_secs(5);
/// The library is checked in the background this long after the start.
const CHECK_DELAY: Duration = Duration::from_secs(60);
/// And this often, in seconds.
const CHECK_INTERVAL: i64 = 7 * 24 * 60 * 60;
/// The setting with the time of the last check.
const CHECKED: &str = "checked";
/// So many ends soon after the start, one after the other, are no accident.
const TOO_MANY_ENDS: u32 = 3;

#[derive(Default)]
pub(super) struct Troubles {
    /// The disk of the library is full. When to look again.
    full: Option<Instant>,
    looking: bool,
    damaged: bool,
    /// The program ended too often soon after its start.
    careful: bool,
    check_at: Option<Instant>,
    /// For tests: how the disk is.
    pretended: Option<bool>,
}

impl Troubles {
    /// Nothing may begin that nobody waits for.
    pub fn hold(&self) -> bool {
        self.full.is_some() || self.damaged || self.careful
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.full.filter(|_| !self.looking)
    }

    pub fn check_at(&self) -> Option<Instant> {
        self.check_at
    }
}

impl Coordinator {
    /// What the last end of the program says about this start.
    pub(super) fn begin_after(&mut self, past: Past) {
        if self.in_memory {
            return;
        }
        if past.died {
            warn!(
                "the last process did not end in order, {} early ends",
                past.early
            );
        }
        if past.early >= TOO_MANY_ENDS {
            self.troubles.careful = true;
            self.events.send(Event::Careful(true));
        }
        if !past.left_out.is_empty() {
            self.events.send(Event::LeftOut(past.left_out));
        }
        self.plan_verifying();
        let last = self.catalog.setting(CHECKED).ok().flatten();
        let last: i64 = last.and_then(|last| last.parse().ok()).unwrap_or(0);
        if past.died || seconds_now() as i64 - last > CHECK_INTERVAL {
            self.troubles.check_at = Some(Instant::now() + soon(CHECK_DELAY));
        }
    }

    /// The user wants everything to be tried once more.
    pub(super) fn forgive(&mut self) {
        self.journal.forgive();
        if std::mem::take(&mut self.troubles.careful) {
            self.events.send(Event::Careful(false));
        }
    }

    pub(super) fn fault(&mut self, fault: impl Into<Fault>) {
        let fault = fault.into();
        match fault.kind {
            Kind::Full => self.disk_is_full(),
            Kind::Damaged => self.library_is_damaged(&fault.text),
            _ => self.problem(fault),
        }
    }

    fn disk_is_full(&mut self) {
        if self.troubles.full.is_none() {
            warn!("the disk of the library is full, so the work in the background waits");
            let disk = crate::gather::space_of(&self.data);
            self.events.send(Event::NoRoom(Some(disk)));
        }
        self.troubles.full = Some(Instant::now() + soon(ROOM_INTERVAL));
    }

    /// Looks for space if it is time.
    pub(super) fn look_for_room(&mut self, now: Instant) {
        if self.troubles.deadline().is_some_and(|at| at <= now) {
            if let Some(full) = self.troubles.pretended {
                return self.room(!full);
            }
            let work = Work::Room(self.data.clone());
            self.troubles.looking = self.submit(work, Priority::Visible, 0).is_some();
        }
    }

    pub(super) fn room(&mut self, found: bool) {
        self.troubles.looking = false;
        if self.troubles.full.is_none() {
            return;
        }
        if !found {
            self.troubles.full = Some(Instant::now() + soon(ROOM_INTERVAL));
            return;
        }
        info!("the disk of the library has space again");
        self.troubles.full = None;
        self.events.send(Event::NoRoom(None));
        // What could not be stored is found by looking at everything.
        self.rescan();
    }

    pub(super) fn pretend_full(&mut self, full: bool) {
        self.troubles.pretended = Some(full);
        self.catalog.pretend_full(full);
    }

    fn library_is_damaged(&mut self, why: &str) {
        if std::mem::replace(&mut self.troubles.damaged, true) {
            return;
        }
        error!("the library is damaged: {why}");
        self.submit(Work::FindWayBack, Priority::Visible, 0);
    }

    /// Reads all of the library, once in a while and after an end without order.
    pub(super) fn check_library(&mut self, now: Instant) {
        if self.troubles.check_at.is_some_and(|at| at <= now) && self.is_settled() {
            self.troubles.check_at = None;
            self.submit(Work::CheckLibrary, Priority::Maintenance, 0);
        }
    }

    pub(super) fn library_is_good(&self) {
        let now = seconds_now().to_string();
        self.catalog.save_setting(CHECKED.into(), now);
    }
}
