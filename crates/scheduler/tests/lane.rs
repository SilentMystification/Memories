use memories_core::Priority::{self, Import, Maintenance, NearViewport, Visible};
use memories_scheduler::{
    Fallback, Job, Lane, LaneConfig, Scheduler, SubmitError, Task, Ticket, Trouble,
};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(20);

/// A lane whose handler reports each batch, then waits for permission to go on.
struct Gated {
    lane: Lane<u32>,
    batches: Receiver<Vec<u32>>,
    go: Sender<()>,
    _scheduler: Scheduler,
}

fn gated(config: LaneConfig) -> Gated {
    let mut scheduler = Scheduler::new();
    let (report, batches) = channel();
    let (go, gate) = channel::<()>();
    let gate = Mutex::new(gate);
    let lane = scheduler.add_lane(config, move |batch: Vec<Job<u32>>| {
        let _ = report.send(batch.iter().map(|job| job.item).collect());
        let _ = gate.lock().unwrap().recv();
    });
    Gated {
        lane,
        batches,
        go,
        _scheduler: scheduler,
    }
}

impl Gated {
    fn submit(&self, priority: Priority, item: u32) -> Ticket {
        self.lane.submit(Task::new(priority, item)).ok().unwrap()
    }

    fn next(&self) -> Vec<u32> {
        self.batches.recv_timeout(WAIT).unwrap()
    }

    /// Occupies the only worker, so that later jobs have to queue.
    fn block(&self) {
        self.submit(Visible, 0);
        assert_eq!(self.next(), [0]);
    }

    fn finish_and_next(&self) -> Vec<u32> {
        self.go.send(()).unwrap();
        self.next()
    }
}

fn wait_until(what: &str, condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < WAIT, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn runs_by_priority_then_rank_then_age() {
    let g = gated(LaneConfig::new("t", 1, 100));
    g.block();
    g.submit(Maintenance, 6);
    g.submit(Import, 5);
    g.submit(NearViewport, 4);
    for (rank, item) in [(9, 3), (1, 1), (1, 2)] {
        let task = Task::new(Visible, item).rank(rank);
        assert!(g.lane.submit(task).is_ok());
    }
    for expected in 1..=6 {
        assert_eq!(g.finish_and_next(), [expected]);
    }
}

#[test]
fn a_full_queue_returns_the_task_at_once() {
    let g = gated(LaneConfig::new("t", 1, 2));
    g.block();
    let ticket = g.submit(Import, 1);
    g.submit(Import, 2);
    let rejected = g.lane.submit(Task::new(Import, 3).rank(7));
    assert_eq!(
        rejected.err(),
        Some(SubmitError::Full(Task::new(Import, 3).rank(7)))
    );
    // Other priorities have their own room.
    g.submit(Visible, 10);
    // Cancelling makes room without waiting for the busy worker.
    assert!(ticket.cancel());
    assert!(!ticket.cancel());
    g.submit(Import, 4);
    assert_eq!(g.finish_and_next(), [10]);
    assert_eq!(g.finish_and_next(), [2]);
    assert_eq!(g.finish_and_next(), [4]);
}

#[test]
fn batches_respect_items_weight_and_priority() {
    let g = gated(LaneConfig::new("t", 1, 100).batches(3, 100));
    g.block();
    for item in 1..=4 {
        g.submit(Import, item);
    }
    for (item, weight) in [(11, 60), (12, 40), (13, 1), (14, 500), (15, 1)] {
        assert!(g
            .lane
            .submit(Task::new(Visible, item).weight(weight))
            .is_ok());
    }
    assert_eq!(g.finish_and_next(), [11, 12]);
    assert_eq!(g.finish_and_next(), [13]);
    assert_eq!(
        g.finish_and_next(),
        [14],
        "too heavy for any batch, runs alone"
    );
    assert_eq!(g.finish_and_next(), [15], "not topped up with import work");
    assert_eq!(g.finish_and_next(), [1, 2, 3]);
    assert_eq!(g.finish_and_next(), [4]);
}

#[test]
fn background_work_leaves_a_worker_free() {
    let g = gated(LaneConfig::new("t", 2, 100));
    g.submit(Import, 1);
    g.submit(Import, 2);
    assert_eq!(g.next(), [1]);
    assert!(g.batches.recv_timeout(Duration::from_millis(50)).is_err());
    g.submit(Visible, 3);
    assert_eq!(g.next(), [3], "runs while import work is still busy");
}

#[test]
fn a_running_job_sees_cancellation() {
    let mut scheduler = Scheduler::new();
    let (report, reports) = channel();
    let lane = scheduler.add_lane(LaneConfig::new("t", 1, 1), move |batch: Vec<Job<()>>| {
        report.send("started").unwrap();
        while !batch[0].is_cancelled() {
            std::thread::yield_now();
        }
        report.send("stopped").unwrap();
    });
    let ticket = lane.submit(Task::new(Visible, ())).ok().unwrap();
    assert_eq!(reports.recv_timeout(WAIT), Ok("started"));
    assert!(!ticket.withdraw(), "already running");
    assert!(reports.recv_timeout(Duration::from_millis(50)).is_err());
    assert!(!ticket.cancel(), "already running");
    assert_eq!(reports.recv_timeout(WAIT), Ok("stopped"));
}

#[test]
fn blocking_submit_waits_for_room() {
    let g = gated(LaneConfig::new("t", 1, 1));
    g.block();
    g.submit(Import, 1);
    let submitted = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            assert!(g.lane.submit_blocking(Task::new(Import, 2)).is_ok());
            submitted.store(1, SeqCst);
        });
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(submitted.load(SeqCst), 0);
        // The gate receiver is not Sync, so drive it from this thread.
        g.go.send(()).unwrap();
        wait_until("room", || submitted.load(SeqCst) == 1);
    });
    assert_eq!(g.next(), [1]);
    assert_eq!(g.finish_and_next(), [2]);
}

#[test]
fn a_panic_does_not_stop_the_worker() {
    let mut scheduler = Scheduler::new();
    let (report, reports) = channel();
    let lane = scheduler.add_lane(LaneConfig::new("t", 1, 10), move |batch: Vec<Job<u32>>| {
        assert_ne!(batch[0].item, 1, "expected by this test");
        report.send(batch[0].item).unwrap();
    });
    for item in [1, 2] {
        assert!(lane.submit(Task::new(Import, item)).is_ok());
    }
    assert_eq!(reports.recv_timeout(WAIT), Ok(2));
    assert_eq!(lane.stats().panicked, 1);
}

#[test]
fn shutdown_releases_everyone() {
    let mut scheduler = Scheduler::new();
    let lane = scheduler.add_lane(LaneConfig::new("t", 1, 1), |batch: Vec<Job<u32>>| {
        while !batch[0].is_cancelled() {
            std::thread::yield_now();
        }
    });
    lane.submit(Task::new(Import, 0)).ok().unwrap();
    wait_until("start", || lane.stats().running == 1);
    lane.submit(Task::new(Import, 1)).ok().unwrap();
    let blocked = {
        let lane = lane.clone();
        std::thread::spawn(move || lane.submit_blocking(Task::new(Import, 2)).err())
    };
    std::thread::sleep(Duration::from_millis(20));
    drop(scheduler);
    let closed = |item| Some(SubmitError::Closed(Task::new(Import, item)));
    assert_eq!(blocked.join().unwrap(), closed(2));
    assert_eq!(lane.submit(Task::new(Import, 3)).err(), closed(3));
}

/// Scrolling with every worker stuck: requests come and go, none may block.
#[test]
fn submitting_stays_fast_while_workers_are_stuck() {
    let g = gated(LaneConfig::new("t", 1, 100));
    g.block();
    let start = Instant::now();
    for item in 0..50_000 {
        let ticket = g.submit(Visible, item);
        assert!(ticket.cancel());
    }
    // Generous for slow CI machines. The worker never finishes, so any waiting
    // at all would hang here.
    assert!(start.elapsed() < WAIT);
    assert_eq!(g.lane.stats().queued, [0; 4]);
    g.submit(Visible, 7);
    assert_eq!(g.finish_and_next(), [7]);
}

#[test]
fn every_job_runs_once_or_is_cancelled() {
    const THREADS: usize = 4;
    const JOBS: usize = 5_000;
    let mut scheduler = Scheduler::new();
    let runs: Arc<Vec<AtomicUsize>> =
        Arc::new((0..THREADS * JOBS).map(|_| AtomicUsize::new(0)).collect());
    let seen = runs.clone();
    let config = LaneConfig::new("t", 4, 64).batches(8, u64::MAX);
    let lane = scheduler.add_lane(config, move |batch: Vec<Job<usize>>| {
        for job in batch {
            seen[job.item].fetch_add(1, SeqCst);
        }
    });
    let cancelled: Vec<usize> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS)
            .map(|t| {
                let lane = &lane;
                scope.spawn(move || {
                    let mut cancelled = Vec::new();
                    for item in t * JOBS..(t + 1) * JOBS {
                        let priority = [Maintenance, Import, NearViewport, Visible][item % 4];
                        let ticket = lane.submit_blocking(Task::new(priority, item));
                        if item % 3 == 0 && ticket.ok().unwrap().cancel() {
                            cancelled.push(item);
                        }
                    }
                    cancelled
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap())
            .collect()
    });
    wait_until("all jobs", || {
        runs.iter().map(|n| n.load(SeqCst)).sum::<usize>() + cancelled.len() == THREADS * JOBS
    });
    let mut expected = vec![1; THREADS * JOBS];
    for item in cancelled {
        expected[item] = 0;
    }
    let actual: Vec<usize> = runs.iter().map(|n| n.load(SeqCst)).collect();
    assert!(actual == expected);
    assert_eq!(lane.stats().queued, [0; 4]);
}

/// A lane with these workers that notices stuck jobs quickly. Jobs up to 9 hang until the
/// sender is dropped, 10 panics, and others are done at once. Returns what was answered for
/// which job, and what was done.
struct Fragile {
    scheduler: Scheduler,
    lane: Lane<u32>,
    answers: Receiver<(u32, Trouble)>,
    done: Receiver<(u32, bool)>,
    release: Vec<Sender<()>>,
}

fn fragile(workers: usize) -> Fragile {
    let mut scheduler = Scheduler::new();
    let (answer, answers) = channel();
    let (report, done) = channel();
    let (release, gates): (Vec<_>, Vec<_>) = (0..10).map(|_| channel::<()>()).unzip();
    let gates: Vec<_> = gates.into_iter().map(Mutex::new).collect();
    let mut config = LaneConfig::new("fragile", workers, 100);
    config.patience = Duration::from_millis(60);
    let handler = move |batch: Vec<Job<u32>>| {
        for job in batch {
            match job.item {
                hanging @ 0..10 => {
                    let _ = gates[hanging as usize].lock().unwrap().recv();
                }
                10 => panic!("on purpose"),
                // Slow, but it shows that it goes on.
                11 => (0..60).for_each(|_| {
                    std::thread::sleep(Duration::from_millis(5));
                    memories_scheduler::alive();
                }),
                _ => {}
            }
            let _ = report.send((job.item, memories_scheduler::is_given_up()));
        }
    };
    let lane = scheduler.add_watched_lane(config, handler, move |item| {
        let (item, answer) = (*item, answer.clone());
        Fallback {
            give_up: Duration::from_millis(150),
            answer: Box::new(move |trouble| {
                let _ = answer.send((item, trouble));
            }),
        }
    });
    Fragile {
        scheduler,
        lane,
        answers,
        done,
        release,
    }
}

impl Fragile {
    fn submit(&self, priority: Priority, items: &[u32]) {
        for item in items {
            assert!(self.lane.submit(Task::new(priority, *item)).is_ok());
        }
    }
}

#[test]
fn a_stuck_job_is_replaced_and_answered_for() {
    let mut own = fragile(2);
    // Both workers hang, and all others have to wait for them.
    own.submit(Visible, &[1, 2, 20, 21]);
    let mut done: Vec<_> = (0..2)
        .map(|_| own.done.recv_timeout(WAIT).unwrap())
        .collect();
    done.sort_unstable();
    assert_eq!(done, [(20, false), (21, false)]);
    let mut answers: Vec<_> = (0..2)
        .map(|_| own.answers.recv_timeout(WAIT).unwrap())
        .collect();
    answers.sort_unstable_by_key(|(item, _)| *item);
    assert_eq!(answers, [(1, Trouble::Stuck), (2, Trouble::Stuck)]);
    // If one goes on after all, it knows that nobody waits for it.
    own.release.remove(1);
    assert_eq!(own.done.recv_timeout(WAIT).unwrap(), (1, true));
    // Its worker is not needed any more, and the others go on.
    own.submit(Import, &[22, 23]);
    for item in [22, 23] {
        assert_eq!(own.done.recv_timeout(WAIT).unwrap(), (item, false));
    }
    // The end does not wait for the one that still hangs.
    let started = Instant::now();
    drop(own.scheduler);
    assert!(started.elapsed() < WAIT);
}

#[test]
fn a_job_that_panics_is_answered_for_once() {
    let own = fragile(1);
    own.submit(Visible, &[10, 20]);
    assert_eq!(own.done.recv_timeout(WAIT).unwrap(), (20, false));
    assert_eq!(
        own.answers.recv_timeout(WAIT).unwrap(),
        (10, Trouble::Panicked)
    );
    assert!(own
        .answers
        .recv_timeout(Duration::from_millis(300))
        .is_err());
}

#[test]
fn a_slow_job_that_goes_on_is_left_alone() {
    let own = fragile(1);
    own.submit(Visible, &[11]);
    assert_eq!(own.done.recv_timeout(WAIT).unwrap(), (11, false));
    assert!(own.answers.try_recv().is_err());
}

#[test]
fn a_lane_does_not_get_workers_without_end() {
    let own = fragile(1);
    own.submit(Visible, &[0, 1, 2, 3]);
    // The first and two in its place hang. All have an answer, except the one that waits.
    let mut answers: Vec<u32> = (0..3)
        .map(|_| own.answers.recv_timeout(WAIT).unwrap().0)
        .collect();
    answers.sort_unstable();
    assert_eq!(answers, [0, 1, 2]);
    assert!(own
        .answers
        .recv_timeout(Duration::from_millis(300))
        .is_err());
}

#[test]
fn a_job_that_waits_for_room_is_not_taken_for_stuck() {
    let mut scheduler = Scheduler::new();
    let (go, gate) = channel::<()>();
    let gate = Mutex::new(gate);
    // The one after, which is slow for as long as the test wants.
    let after = scheduler.add_lane(LaneConfig::new("after", 1, 1), move |_: Vec<Job<u32>>| {
        let _ = gate.lock().unwrap().recv();
    });
    let (answer, answers) = channel();
    let (report, done) = channel();
    let mut config = LaneConfig::new("before", 1, 10);
    config.patience = Duration::from_millis(600);
    let next = after.clone();
    let handler = move |_: Vec<Job<u32>>| {
        for item in 0..3 {
            assert!(next.submit_blocking(Task::new(Import, item)).is_ok());
        }
        let _ = report.send(memories_scheduler::is_given_up());
    };
    let before = scheduler.add_watched_lane(config, handler, move |_: &u32| {
        let answer = answer.clone();
        Fallback {
            give_up: Duration::from_millis(600),
            answer: Box::new(move |_| {
                let _ = answer.send(());
            }),
        }
    });
    assert!(before.submit(Task::new(Visible, 0)).is_ok());
    // Longer than the patience.
    std::thread::sleep(Duration::from_millis(1500));
    for _ in 0..3 {
        go.send(()).unwrap();
    }
    assert!(!done.recv_timeout(WAIT).unwrap(), "nobody gave up on it");
    assert!(answers.try_recv().is_err());
}
