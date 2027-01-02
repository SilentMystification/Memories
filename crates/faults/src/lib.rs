//! What the whole program does with failures, in one place.
//!
//! - [`catch`] is the only place that stops a panic. Everything that may fail without an end to
//!   the program runs in it: jobs, decoders, drivers, the windows.
//! - [`Kind`] says what a failure is about, whatever library reported it. What is done about it
//!   depends on nothing else. Full disks are waited for and damaged libraries are repaired, for
//!   example. See `coordinator/trouble.rs` in `memories-engine`.
//! - [`fall`] stops a thread that crashes while it decodes, and the program goes on.
//! - [`Journal`] is for what nothing inside of a process can catch, such as a decoder of the
//!   system or a driver that takes the program down. It knows at the next start which files were
//!   open then.
//! - [`whole`] writes small files so that no crash and no power failure leaves half of one.
//! - [`Patience`] says when to stop going on.

#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod fall;
mod journal;
pub mod whole;

pub use journal::{Inside, Journal, Past};

use memories_log::warn;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::{Duration, Instant};

/// What a failure is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// An error in the program itself, or in a library that it uses.
    Panic,
    /// A decoder has crashed. Only its thread has ended.
    Crash,
    /// There is no space on the disk.
    Full,
    /// The contents of a file are not what they have to be.
    Damaged,
    /// The file, or its drive, is not there.
    Away,
    /// The system does not allow it.
    Denied,
    Other,
}

/// A failure, with a text for people.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub kind: Kind,
    pub text: String,
}

impl Fault {
    pub fn new(kind: Kind, text: impl std::fmt::Display) -> Self {
        let text = text.to_string();
        Self { kind, text }
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Fault {}

impl From<std::io::Error> for Fault {
    fn from(error: std::io::Error) -> Self {
        Self::new(Kind::of(&error), error)
    }
}

impl Kind {
    pub fn of(error: &std::io::Error) -> Self {
        use std::io::ErrorKind as E;
        match error.kind() {
            E::StorageFull | E::QuotaExceeded => Self::Full,
            E::InvalidData | E::UnexpectedEof => Self::Damaged,
            E::NotFound | E::NotConnected | E::StaleNetworkFileHandle | E::HostUnreachable => {
                Self::Away
            }
            E::PermissionDenied | E::ReadOnlyFilesystem => Self::Denied,
            _ => Self::Other,
        }
    }
}

/// Runs this. A panic in it ends there, and `what` says in the log where that was. What `run`
/// has changed halfway must not matter to anybody, or be put right by the caller.
#[allow(clippy::disallowed_methods)]
pub fn catch<T>(what: &str, run: impl FnOnce() -> T) -> Result<T, Fault> {
    catch_unwind(AssertUnwindSafe(run)).map_err(|why| {
        let why = why
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| why.downcast_ref::<&str>().copied())
            .unwrap_or("no reason is known");
        // Where it was in the source is in the log already.
        warn!("stopped: {what}: {why}");
        Fault::new(Kind::Panic, why)
    })
}

/// As [`catch`], for what may find nothing. A panic counts as that.
pub fn attempt<T>(what: &str, run: impl FnOnce() -> Option<T>) -> Option<T> {
    catch(what, run).ok().flatten()
}

/// How many failures in a row are borne.
#[derive(Debug)]
pub struct Patience {
    most: usize,
    within: Duration,
    at: Vec<Instant>,
}

impl Patience {
    /// Up to `most` of them within this time.
    pub const fn new(most: usize, within: Duration) -> Self {
        Self {
            most,
            within,
            at: Vec::new(),
        }
    }

    /// One more, now. Returns whether to go on.
    pub fn bear(&mut self, now: Instant) -> bool {
        let within = self.within;
        self.at.retain(|at| now.duration_since(*at) < within);
        self.at.push(now);
        self.at.len() <= self.most
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};

    #[test]
    fn a_panic_becomes_a_fault() {
        assert_eq!(catch("a test", || 5), Ok(5));
        let number = 3;
        let fault = catch("a test", || panic!("no {number}")).map(|()| 0);
        assert_eq!(fault, Err(Fault::new(Kind::Panic, "no 3")));
        assert_eq!(
            attempt("a test", || -> Option<u8> { panic!("fixed") }),
            None
        );
        assert_eq!(attempt("a test", || Some(1)), Some(1));
    }

    #[test]
    fn errors_of_files_are_told_apart() {
        for (error, kind) in [
            (ErrorKind::StorageFull, Kind::Full),
            (ErrorKind::QuotaExceeded, Kind::Full),
            (ErrorKind::UnexpectedEof, Kind::Damaged),
            (ErrorKind::NotFound, Kind::Away),
            (ErrorKind::PermissionDenied, Kind::Denied),
            (ErrorKind::Interrupted, Kind::Other),
        ] {
            assert_eq!(Fault::from(Error::from(error)).kind, kind, "{error:?}");
        }
    }

    #[test]
    fn patience_ends_and_returns() {
        let mut patience = Patience::new(2, Duration::from_secs(10));
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        assert!(patience.bear(at(0)) && patience.bear(at(1)));
        assert!(!patience.bear(at(2)));
        assert!(patience.bear(at(30)), "those are long ago");
    }
}
