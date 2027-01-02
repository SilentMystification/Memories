//! One piece of work on all processors, for something that the user is waiting for.

use memories_faults::fall::{self, Fall};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The right to use all processors at once. Only one job at a time has it, or they would
/// only take the processors from each other.
pub struct Crew {
    threads: usize,
    number: usize,
}

/// Who has it. Work that has crashed never gives it back.
struct Holder {
    number: usize,
    fall: Option<Arc<Fall>>,
}

static HOLDER: Mutex<Option<Holder>> = Mutex::new(None);

fn holder() -> MutexGuard<'static, Option<Holder>> {
    HOLDER.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Crew {
    /// `None` if another one has it, or if there are fewer processors than `least`.
    pub fn take(least: usize) -> Option<Self> {
        static NUMBERS: AtomicUsize = AtomicUsize::new(0);
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        if threads < least {
            return None;
        }
        let mut holder = holder();
        let has = |own: &Holder| !own.fall.as_ref().is_some_and(|fall| fall.has_crashed());
        if holder.as_ref().is_some_and(has) {
            return None;
        }
        let number = NUMBERS.fetch_add(1, Relaxed);
        *holder = Some(Holder {
            number,
            fall: fall::current(),
        });
        Some(Self {
            // More hardly help, because all of them read the same memory.
            threads: threads.min(16),
            number,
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

impl Drop for Crew {
    fn drop(&mut self) {
        let mut holder = holder();
        if holder.as_ref().is_some_and(|own| own.number == self.number) {
            *holder = None;
        }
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
    // The helpers are as urgent as this thread, and what they do is a sign of life of its job.
    let (watched, urgency) = (crate::watch::of_this_thread(), crate::urgency::now());
    let _waited = std::thread::scope(|scope| {
        for _ in 1..threads.min(count) {
            let (helper, watched) = (fall::helper(), watched.clone());
            let work = || {
                crate::urgency::become_like(urgency);
                crate::watch::on_behalf(watched, work);
            };
            // Without another thread, the others do its part.
            let _ = std::thread::Builder::new()
                .name("split".into())
                .spawn_scoped(scope, move || helper.run(work));
        }
        work();
        // If one of them crashes, this thread waits for ever, and reads nothing any more.
        fall::waiting()
    });
}

/// Threads for work in the background that takes long: half of the processors, because others
/// need some as well.
pub fn half() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2).min(8))
}

/// What this gives for each of them, in their order. See [`split`].
pub fn each<T: Sync, R: Send>(threads: usize, all: &[T], run: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let out: Vec<Mutex<Option<R>>> = all.iter().map(|_| Mutex::new(None)).collect();
    split(threads, all.len(), &|i| {
        let done = run(&all[i]);
        *out[i].lock().unwrap_or_else(PoisonError::into_inner) = Some(done);
    });
    let out = out.into_iter().map(|one| one.into_inner());
    out.map(|one| {
        one.unwrap_or_else(PoisonError::into_inner)
            .expect("all parts are done")
    })
    .collect()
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
            let numbers: Vec<usize> = (0..count).collect();
            assert_eq!(each(threads, &numbers, |n| *n), numbers);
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
