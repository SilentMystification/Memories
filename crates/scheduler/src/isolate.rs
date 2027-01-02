//! Work that may crash, on a thread that is not missed. See `fall.rs` in `memories-faults`.

use crate::watch;
use memories_faults::{catch, fall, fall::Fall, Fault, Kind};
use std::cell::RefCell;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// How often to look whether it has crashed. Work that ends is noticed at once.
const LOOK: Duration = Duration::from_millis(50);
/// After a thread of a library has crashed, the others of it are done with their parts by then.
const OTHERS: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 10_000 });

type Task = Box<dyn FnOnce() + Send>;

/// The thread that does it for another one. Most threads that work on photos do it again and
/// again, so it is kept.
struct Companion {
    tasks: Sender<Task>,
    done: Receiver<()>,
}

thread_local! {
    static COMPANION: RefCell<Option<Companion>> = const { RefCell::new(None) };
}

impl Companion {
    fn start() -> Option<Self> {
        let (tasks, inbox) = channel::<Task>();
        let (report, done) = channel();
        let thread = std::thread::Builder::new().name("decoder".into());
        let started = thread.spawn(move || {
            for task in inbox {
                task();
                if report.send(()).is_err() {
                    break;
                }
            }
        });
        started.ok().map(|_| Self { tasks, done })
    }
}

/// Runs this, and returns also if it crashes: with an error. Then the file is left out that the
/// thread which calls this has open, see [`memories_faults::Inside`]. For everything that
/// decodes files of the user, and it costs a few µs.
///
/// What `run` holds when it crashes stays held for ever, such as a lock.
pub fn isolate<T: Send>(what: &str, run: impl FnOnce() -> T + Send) -> Result<T, Fault> {
    if fall::current().is_some() {
        // It is on such a thread already.
        return catch(what, run);
    }
    let kept = COMPANION.take().or_else(Companion::start);
    let Some(companion) = kept else {
        // The system has no more threads.
        return catch(what, run);
    };
    let fall = Fall::new();
    let watched = watch::of_this_thread();
    let urgency = crate::urgency::now();
    let mut result = None;
    {
        let (fall, place) = (fall.clone(), &mut result);
        let task = move || {
            crate::urgency::become_like(urgency);
            watch::on_behalf(watched, || {
                *place = Some(fall.within(|| catch(what, run)));
            });
        };
        let task: Box<dyn FnOnce() + Send + '_> = Box::new(task);
        // SAFETY: only the time that it lives is different. This function does not return before
        // the task has ended, or has crashed: then its thread never goes on, and all that help
        // it have ended.
        let task = unsafe { std::mem::transmute::<Box<dyn FnOnce() + Send + '_>, Task>(task) };
        // It waits for nothing else.
        companion.tasks.send(task).expect("a companion waits");
    }
    let mut since: Option<Instant> = None;
    loop {
        match companion.done.recv_timeout(LOOK) {
            Ok(()) => break,
            Err(RecvTimeoutError::Disconnected) => unreachable!("a companion catches all panics"),
            Err(RecvTimeoutError::Timeout) if fall.has_crashed() => {
                let since = *since.get_or_insert_with(Instant::now);
                if fall.is_still() || since.elapsed() >= OTHERS {
                    return Err(fall.fault(what));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
    COMPANION.set(Some(companion));
    result.unwrap_or_else(|| Err(Fault::new(Kind::Panic, "no result")))
}

/// For tests: the ways in which a decoder can end a program.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub enum Crash {
    Memory,
    Stack,
}

#[doc(hidden)]
pub fn crash(how: Crash) {
    use std::hint::black_box;
    #[allow(unconditional_recursion)]
    fn deeper(depth: u64) -> u64 {
        let own = black_box([depth; 64]);
        deeper(depth + 1) + black_box(own)[3]
    }
    match how {
        Crash::Stack => drop(black_box(deeper(0)).to_string()),
        // SAFETY: none. Nothing is there, which is the purpose.
        Crash::Memory => unsafe { black_box(64 as *mut u64).write_volatile(1) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{split, Crew};
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    #[global_allocator]
    static MEMORY: fall::Memory = fall::Memory;

    #[test]
    fn a_crash_ends_only_its_own_work() {
        let borrowed = [1, 2, 3];
        for how in [Crash::Memory, Crash::Stack] {
            let ended = isolate("a test", || {
                crash(how);
                borrowed.len()
            });
            assert_eq!(ended.unwrap_err().kind, Kind::Crash, "{how:?}");
            // The next one works as before, and a panic is only a panic.
            assert_eq!(isolate("a test", || borrowed.iter().sum()), Ok(6));
            let ended: Result<(), _> = isolate("a test", || panic!("on purpose"));
            assert_eq!(ended.unwrap_err().kind, Kind::Panic);
        }
    }

    #[test]
    fn too_little_memory_ends_only_what_needs_it() {
        let ended = isolate("a test", || {
            let size = std::hint::black_box(isize::MAX as usize / 2);
            vec![1u8; size].len()
        });
        let fault = ended.unwrap_err();
        assert_eq!(fault.kind, Kind::Crash);
        assert!(fault.text.contains("memory"), "{fault}");
    }

    #[test]
    fn helpers_crash_with_what_they_help() {
        // A thread of ours: the others finish before what they read is given back.
        let done = AtomicUsize::new(0);
        let ended = isolate("a test", || {
            split(4, 40, &|i| {
                if i == 7 {
                    crash(Crash::Memory);
                }
                done.fetch_add(1, SeqCst);
            });
        });
        assert_eq!(ended.unwrap_err().kind, Kind::Crash);
        assert_eq!(done.load(SeqCst), 39);
        // One that a library has started.
        let ended = isolate("a test", || {
            let _others = fall::others();
            let thread = std::thread::spawn(|| crash(Crash::Memory));
            let _ = thread.join();
        });
        assert_eq!(ended.unwrap_err().kind, Kind::Crash);
    }

    #[test]
    fn what_crashed_does_not_keep_the_processors() {
        // Another test may have them for a moment.
        let take = || {
            (0..30_000).find_map(|_| {
                std::thread::sleep(Duration::from_millis(1));
                Crew::take(1)
            })
        };
        let ended = isolate("a test", || {
            let _crew = take().expect("the others give it back");
            crash(Crash::Memory);
        });
        assert!(ended.is_err());
        assert!(take().is_some());
    }
}
