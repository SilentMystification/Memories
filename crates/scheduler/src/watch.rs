//! Notices jobs that hang or fail, so that nobody waits for them for ever.
//!
//! Nothing can end a thread that waits for a driver or a drive. So a lane does without it: it
//! gets a new worker, and whoever waits for the job is told that nothing comes. A job shows
//! that it goes on whenever it asks [`crate::Job::is_cancelled`] or calls [`alive`].

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// What went wrong with a job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// It ended in the middle of something.
    Panicked,
    /// It has not shown for a long time that it goes on.
    Stuck,
}

/// What to do about a job that fails. For [`crate::Scheduler::add_watched_lane`].
pub struct Fallback {
    /// After so long without a sign, the job counts as stuck.
    pub give_up: Duration,
    /// Answers in its place. Called at most once, on a thread of the lane, so it must not wait.
    pub answer: Box<dyn FnOnce(Trouble) + Send>,
}

/// What a lane knows about a batch that runs.
pub(crate) struct Watched {
    /// Milliseconds on [`clock`].
    sign: AtomicU64,
    /// Someone else has answered for it.
    over: AtomicBool,
    /// Taken by whoever is first: the worker when it is done, or the watcher.
    fallbacks: Mutex<Option<Vec<Fallback>>>,
    pub background: bool,
}

fn clock() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    let now = START.get_or_init(Instant::now).elapsed().as_millis() as u64;
    #[cfg(test)]
    let now = tests::NOW.get().unwrap_or(now);
    now
}

impl Watched {
    pub fn new(fallbacks: Vec<Fallback>, background: bool) -> Self {
        Self {
            sign: AtomicU64::new(clock()),
            over: AtomicBool::new(false),
            fallbacks: Mutex::new(Some(fallbacks)),
            background,
        }
    }

    pub fn alive(&self) {
        self.sign.store(clock(), SeqCst);
    }

    pub fn is_over(&self) -> bool {
        self.over.load(SeqCst)
    }

    /// Since the last sign.
    pub fn silent(&self) -> Duration {
        Duration::from_millis(clock().saturating_sub(self.sign.load(SeqCst)))
    }

    fn take(&self) -> Option<Vec<Fallback>> {
        let fallbacks = self.fallbacks.lock();
        fallbacks.unwrap_or_else(PoisonError::into_inner).take()
    }

    /// The job has answered itself.
    pub fn finish(&self) {
        self.take();
    }

    pub fn answer(&self, trouble: Trouble) {
        let Some(fallbacks) = self.take() else { return };
        self.over.store(true, SeqCst);
        for fallback in fallbacks {
            // One that fails must not take the lane down.
            let _ = memories_faults::catch("an answer", || (fallback.answer)(trouble));
        }
    }

    /// Answers for a job that is stuck, if it is time. Returns whether nothing is left to do.
    pub fn give_up(&self) -> bool {
        let silent = self.silent();
        let due = {
            let all = self.fallbacks.lock();
            let all = all.unwrap_or_else(PoisonError::into_inner);
            match &*all {
                None => return true,
                Some(all) => all.iter().all(|one| silent >= one.give_up),
            }
        };
        if due {
            self.answer(Trouble::Stuck);
        }
        due
    }

    /// Makes this the job of the present thread.
    pub fn begin(self: &Arc<Self>) {
        CURRENT.with(|current| *current.borrow_mut() = Some(self.clone()));
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<Watched>>> = const { RefCell::new(None) };
}

fn current<T>(ask: impl FnOnce(&Watched) -> T) -> Option<T> {
    CURRENT.with(|current| current.borrow().as_deref().map(ask))
}

pub(crate) fn of_this_thread() -> Option<Arc<Watched>> {
    CURRENT.with(|current| current.borrow().clone())
}

/// Runs something for the job of another thread, which waits for it.
pub(crate) fn on_behalf(job: Option<Arc<Watched>>, run: impl FnOnce()) {
    CURRENT.with(|current| *current.borrow_mut() = job);
    run();
    CURRENT.with(|current| *current.borrow_mut() = None);
}

/// The job on this thread goes on. To be called within long work, such as after each part of a
/// large file. Does nothing elsewhere.
pub fn alive() {
    current(Watched::alive);
}

/// Somebody has answered for the job on this thread already, because it was taken for stuck.
/// What it finds now would be a second answer.
pub fn is_given_up() -> bool {
    current(Watched::is_over).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::mpsc::channel;

    thread_local! {
        /// The time, in place of the real one.
        pub static NOW: Cell<Option<u64>> = const { Cell::new(None) };
    }

    #[test]
    fn a_job_is_given_up_once_it_shows_no_sign_for_long_enough() {
        NOW.set(Some(1_000));
        let (answer, answers) = channel();
        let fallback = Fallback {
            give_up: Duration::from_millis(150),
            answer: Box::new(move |trouble| answer.send(trouble).unwrap()),
        };
        let job = Arc::new(Watched::new(vec![fallback], false));
        job.begin();
        // Far longer than the limit, but it shows that it goes on.
        for now in [1_100, 1_200, 1_300, 1_400] {
            NOW.set(Some(now));
            assert!(!job.give_up());
            alive();
        }
        NOW.set(Some(1_549));
        assert!(!job.give_up() && !is_given_up());
        NOW.set(Some(1_550));
        assert!(job.give_up() && is_given_up());
        assert!(job.give_up(), "nothing is left to do");
        assert_eq!(answers.try_iter().collect::<Vec<_>>(), [Trouble::Stuck]);
    }
}
