//! When long work keeps the screen on. Phones stop programs after it goes off.

use memories_engine::Progress;
use std::time::{Duration, Instant};

/// What is done sooner needs no screen.
const BEGIN: Duration = Duration::from_secs(5);
/// One part of the work can end a moment before the next one begins.
const END: Duration = Duration::from_secs(10);
/// Work of which nothing is heard for so long may be stuck, and must not empty a battery.
const STUCK: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct Work {
    on: bool,
    since: Option<Instant>,
    idle_since: Option<Instant>,
    /// What was heard last, and when.
    last: Option<(Progress, Instant)>,
}

impl Work {
    /// Whether the screen has to stay on, and when to ask again if nothing is heard before.
    pub fn look(&mut self, progress: Progress, now: Instant) -> (bool, Option<Instant>) {
        let busy = is_busy(&progress);
        let heard = match &self.last {
            Some((last, at)) if *last == progress => *at,
            _ => {
                self.last = Some((progress, now));
                now
            }
        };
        if busy {
            let paused = self.idle_since.take();
            if paused.is_some_and(|at| now >= at + END) {
                self.since = None;
            }
            let begin = *self.since.get_or_insert(now) + BEGIN;
            let stuck = heard + STUCK;
            self.on = now < stuck && (self.on || now >= begin);
            let next = if self.on { stuck } else { begin };
            return (self.on, Some(next).filter(|at| *at > now));
        }
        let end = *self.idle_since.get_or_insert(now) + END;
        self.on &= now < end;
        (self.on, self.on.then_some(end))
    }
}

/// Also what is done while nothing else is, such as looking for faces: it takes longest.
fn is_busy(progress: &Progress) -> bool {
    !progress.is_idle()
        || progress.planning
        || progress.consolidating
        || progress.backing_up
        || !progress.background.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_engine::{Background, Quiet};

    fn left(thumbs_left: usize) -> Progress {
        Progress {
            thumbs_left,
            ..Default::default()
        }
    }

    #[test]
    fn long_work_keeps_the_screen_on_until_it_is_done() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut work = Work::default();
        assert_eq!(work.look(left(0), at(0)), (false, None));
        assert_eq!(work.look(left(9), at(1)), (false, Some(at(6))));
        assert_eq!(work.look(left(8), at(6)), (true, Some(at(606))));
        // A pause between two parts, and then the end.
        assert_eq!(work.look(left(0), at(100)), (true, Some(at(110))));
        assert!(work.look(left(5), at(105)).0);
        assert_eq!(work.look(left(0), at(200)), (true, Some(at(210))));
        assert_eq!(work.look(left(0), at(210)), (false, None));
        // The next one is a new one.
        assert_eq!(work.look(left(1), at(300)), (false, Some(at(305))));
        assert_eq!(work.look(left(0), at(301)), (false, None));
        assert_eq!(work.look(left(0), at(330)), (false, None));
    }

    #[test]
    fn work_that_is_stuck_lets_the_screen_go() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut work = Work::default();
        work.look(left(9), at(0));
        assert!(work.look(left(9), at(5)).0);
        assert!(work.look(left(9), at(599)).0);
        assert_eq!(work.look(left(9), at(600)), (false, None));
        assert!(work.look(left(8), at(700)).0, "it goes on");
    }

    #[test]
    fn work_that_nobody_waits_for_counts_too() {
        let mut progress = Progress::default();
        assert!(!is_busy(&progress));
        progress.background.push(Quiet {
            what: Background::Faces,
            done: 1,
            all: 9,
        });
        assert!(is_busy(&progress));
    }
}
