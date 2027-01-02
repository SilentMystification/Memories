//! Work that may never end, such as asking a graphics driver for a picture. It gets a thread
//! of its own, and whoever wants the result waits only so long. A thread that is stuck cannot
//! be ended, so it is left alone, and its place stays taken: if all are, nothing more is begun.

use memories_faults::Kind;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How often to look whether the result is still wanted.
const LOOK: Duration = Duration::from_millis(50);

/// How much can go on at a time, for each of `N` kinds of hardware.
pub struct Places<const N: usize> {
    all: [usize; N],
    counts: Mutex<[Count; N]>,
    changed: Condvar,
}

#[derive(Clone, Copy)]
struct Count {
    free: usize,
    /// Taken by something that nobody waits for any more.
    lost: usize,
}

/// Why there is no result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GaveUp {
    /// It took too long.
    Stuck,
    /// All places are taken by something that is stuck.
    NoPlace,
    /// It is not wanted any more.
    Stopped,
    /// It ended without a result.
    Broken,
    /// The driver or a decoder of the system has crashed.
    Crashed,
}

struct Place<const N: usize> {
    places: &'static Places<N>,
    kind: usize,
    lost: Arc<AtomicBool>,
}

impl<const N: usize> Drop for Place<N> {
    fn drop(&mut self) {
        let mut counts = self.places.lock();
        counts[self.kind].free += 1;
        // Changed only while the counts are locked.
        counts[self.kind].lost -= self.lost.load(Relaxed) as usize;
        drop(counts);
        self.places.changed.notify_all();
    }
}

impl<const N: usize> Places<N> {
    pub fn new(all: [usize; N]) -> Self {
        Self {
            all,
            counts: Mutex::new(all.map(|free| Count { free, lost: 0 })),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, [Count; N]> {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The first of these kinds that has a free place. Waits until there is one.
    fn take(&'static self, kinds: &[usize], stop: &dyn Fn() -> bool) -> Result<Place<N>, GaveUp> {
        let mut counts = self.lock();
        loop {
            if stop() {
                return Err(GaveUp::Stopped);
            }
            if let Some(&kind) = kinds.iter().find(|kind| counts[**kind].free > 0) {
                counts[kind].free -= 1;
                let lost = Arc::default();
                return Ok(Place {
                    places: self,
                    kind,
                    lost,
                });
            }
            if kinds
                .iter()
                .all(|&kind| counts[kind].lost >= self.all[kind])
            {
                return Err(GaveUp::NoPlace);
            }
            let next = self.changed.wait_timeout(counts, LOOK);
            counts = next.unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// Does this work, which is told the kind of its place, and returns that with the result.
    /// Waits for a place as long as it takes, and from then on for the result no longer than
    /// `most`.
    pub fn run<T: Send + 'static>(
        &'static self,
        kinds: &[usize],
        most: Duration,
        stop: &dyn Fn() -> bool,
        work: impl FnOnce(usize) -> T + Send + 'static,
    ) -> Result<(usize, T), (Option<usize>, GaveUp)> {
        let place = self.take(kinds, stop).map_err(|why| (None, why))?;
        let (kind, lost) = (place.kind, place.lost.clone());
        let (send, result) = sync_channel(1);
        let thread = std::thread::Builder::new().name("video picture".into());
        let started = thread.spawn(move || {
            // Given back last, after the result was sent.
            let place = place;
            let send = send;
            let kind = place.kind;
            let made = memories_scheduler::isolate("a picture of a video", move || {
                let _others = memories_faults::fall::others();
                work(kind)
            });
            let _ = send.send(made.map_err(|fault| match fault.kind {
                Kind::Crash => GaveUp::Crashed,
                _ => GaveUp::Broken,
            }));
        });
        started.map_err(|_| (Some(kind), GaveUp::Broken))?;
        let with_kind = |made: Result<T, GaveUp>| match made {
            Ok(made) => Ok((kind, made)),
            Err(why) => Err((Some(kind), why)),
        };
        let begun = Instant::now();
        let why = loop {
            match result.recv_timeout(LOOK) {
                Ok(made) => return with_kind(made),
                Err(RecvTimeoutError::Disconnected) => return Err((Some(kind), GaveUp::Broken)),
                Err(RecvTimeoutError::Timeout) if stop() => break GaveUp::Stopped,
                Err(RecvTimeoutError::Timeout) if begun.elapsed() >= most => break GaveUp::Stuck,
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        let mut counts = self.lock();
        // It can have ended in the last moment. If not, it cannot give its place back before
        // this is noted.
        match result.try_recv() {
            Ok(made) => return with_kind(made),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                return Err((Some(kind), GaveUp::Broken))
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
        lost.store(true, Relaxed);
        counts[kind].lost += 1;
        drop(counts);
        // Others may wait for a place that does not come back.
        self.changed.notify_all();
        Err((Some(kind), why))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::channel;

    const SOON: Duration = Duration::from_millis(60);
    const LONG: Duration = Duration::from_secs(60);

    fn places<const N: usize>(all: [usize; N]) -> &'static Places<N> {
        Box::leak(Box::new(Places::new(all)))
    }

    #[test]
    fn something_stuck_blocks_nobody() {
        let places = places([1, 2]);
        let never = || false;
        assert_eq!(places.run(&[0, 1], LONG, &never, |kind| kind), Ok((0, 0)));
        // It is given back a little after the result.
        let begun = Instant::now();
        while places.lock()[0].free == 0 {
            assert!(begun.elapsed() < LONG);
            std::thread::yield_now();
        }
        let mut ends = Vec::new();
        let mut stick = |kinds: &[usize]| {
            let (end, wait) = channel::<()>();
            ends.push(end);
            places.run(kinds, SOON, &never, move |_| wait.recv().is_ok())
        };
        assert_eq!(stick(&[0, 1]), Err((Some(0), GaveUp::Stuck)));
        // The other kind goes on.
        assert_eq!(places.run(&[0, 1], LONG, &never, |kind| kind), Ok((1, 1)));
        assert_eq!(
            places.run(&[0], LONG, &never, |_| ()),
            Err((None, GaveUp::NoPlace))
        );
        for _ in 0..2 {
            assert_eq!(stick(&[1]), Err((Some(1), GaveUp::Stuck)));
        }
        assert_eq!(
            places.run(&[0, 1], LONG, &never, |_| ()),
            Err((None, GaveUp::NoPlace))
        );
        // If they end after all, everything is as before.
        ends.clear();
        let begun = Instant::now();
        while places.lock().iter().any(|count| count.lost > 0) {
            assert!(begun.elapsed() < LONG);
            std::thread::sleep(Duration::from_millis(1));
        }
        let free = places.lock().map(|count| count.free);
        assert_eq!(free, [1, 2]);
    }

    #[test]
    fn nobody_waits_for_what_is_not_wanted_any_more() {
        let places = places([1]);
        let (_end, wait) = channel::<()>();
        // Once it has begun, which is the second time that this is asked.
        let asked = AtomicUsize::new(0);
        let stop = || asked.fetch_add(1, Relaxed) > 0;
        let stopped = places.run(&[0], LONG, &stop, move |_| wait.recv().is_ok());
        assert_eq!(stopped, Err((Some(0), GaveUp::Stopped)));
        assert_eq!(
            places.run(&[0], LONG, &|| true, |_| ()),
            Err((None, GaveUp::Stopped))
        );
    }

    #[test]
    fn a_panic_gives_the_place_back() {
        let places = places([1]);
        for _ in 0..3 {
            let broken = places.run(&[0], LONG, &|| false, |_| -> u8 { panic!("on purpose") });
            assert_eq!(broken, Err((Some(0), GaveUp::Broken)));
        }
        assert_eq!(places.run(&[0], LONG, &|| false, |_| 7), Ok((0, 7)));
    }
}
