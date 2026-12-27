//! One piece of work on all processors, for something that the user is waiting for.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, TryLockError};

/// The right to use all processors at once. Only one job at a time has it, or they would
/// only take the processors from each other.
pub struct Crew {
    threads: usize,
    _alone: MutexGuard<'static, ()>,
}

impl Crew {
    /// `None` if another one has it, or if there are fewer processors than `least`.
    pub fn take(least: usize) -> Option<Self> {
        static ALONE: Mutex<()> = Mutex::new(());
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        if threads < least {
            return None;
        }
        let alone = match ALONE.try_lock() {
            Ok(alone) => alone,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        Some(Self {
            // More hardly help, because all of them read the same memory.
            threads: threads.min(16),
            _alone: alone,
        })
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    /// See [`split`].
    pub fn split(&self, count: usize, run: &(dyn Fn(usize) + Sync)) {
        split(self.threads, count, run);
    }
}

/// Runs a function for each number below `count`, on this thread and up to `threads - 1`
/// more, and returns when all are done. If one panics, so does this.
pub fn split(threads: usize, count: usize, run: &(dyn Fn(usize) + Sync)) {
    let next = AtomicUsize::new(0);
    let work = || {
        while let Some(i) = Some(next.fetch_add(1, Relaxed)).filter(|i| *i < count) {
            run(i);
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..threads.min(count) {
            // Without another thread, the others do its part.
            let _ = std::thread::Builder::new()
                .name("split".into())
                .spawn_scoped(scope, work);
        }
        work();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_is_done_once() {
        for (threads, count) in [(1, 5), (4, 0), (4, 1), (4, 100), (100, 3)] {
            let done: Vec<AtomicUsize> = (0..count).map(|_| AtomicUsize::new(0)).collect();
            split(threads, count, &|i| {
                done[i].fetch_add(1, Relaxed);
            });
            assert!(done.iter().all(|done| done.load(Relaxed) == 1));
        }
    }

    #[test]
    fn only_one_job_has_all_processors() {
        let first = Crew::take(1).expect("nobody else has it");
        assert!(Crew::take(1).is_none());
        drop(first);
        assert!(Crew::take(1).is_some());
        assert!(Crew::take(usize::MAX).is_none());
    }
}
