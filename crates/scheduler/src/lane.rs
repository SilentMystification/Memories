use memories_core::Priority;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;

const PRIORITIES: usize = 4;
const HIGHEST_FIRST: [Priority; PRIORITIES] = [
    Priority::Visible,
    Priority::NearViewport,
    Priority::Import,
    Priority::Maintenance,
];

fn is_background(priority: Priority) -> bool {
    priority <= Priority::Import
}

#[derive(Clone, Debug)]
pub struct LaneConfig {
    /// Used in thread names.
    pub name: &'static str,
    pub workers: usize,
    /// Most workers that import and maintenance may hold at once. Lower than
    /// `workers` keeps some free for photos the user is looking at.
    pub background_workers: usize,
    /// Jobs that may wait at each priority before submitting fails.
    pub capacity: usize,
    pub batch_items: usize,
    /// Upper limit for the summed [`Task::weight`] of a batch. A single heavier
    /// job still runs, alone.
    pub batch_weight: u64,
}

impl LaneConfig {
    /// One job at a time on each worker, with one worker kept free of
    /// background work when there are several.
    pub fn new(name: &'static str, workers: usize, capacity: usize) -> Self {
        Self {
            name,
            workers,
            background_workers: workers.saturating_sub(1).max(1),
            capacity,
            batch_items: 1,
            batch_weight: u64::MAX,
        }
    }

    pub fn batches(mut self, items: usize, weight: u64) -> Self {
        self.batch_items = items;
        self.batch_weight = weight;
        self
    }
}

/// Work to submit.
#[derive(Debug, PartialEq, Eq)]
pub struct Task<T> {
    pub item: T,
    pub priority: Priority,
    /// Lower runs first within a priority, for example distance to the cursor.
    /// Equal ranks run in submission order.
    pub rank: u32,
    /// Cost in any unit the lane's `batch_weight` uses, for example pixels.
    pub weight: u64,
}

impl<T> Task<T> {
    pub fn new(priority: Priority, item: T) -> Self {
        Self {
            item,
            priority,
            rank: 0,
            weight: 1,
        }
    }

    pub fn rank(mut self, rank: u32) -> Self {
        self.rank = rank;
        self
    }

    pub fn weight(mut self, weight: u64) -> Self {
        self.weight = weight;
        self
    }
}

/// Returns the task so the caller can retry or drop it.
#[derive(Debug, PartialEq, Eq)]
pub enum SubmitError<T> {
    /// Too many jobs of this priority are waiting.
    Full(Task<T>),
    /// The scheduler is shutting down.
    Closed(Task<T>),
}

const QUEUED: u8 = 0;
const TAKEN: u8 = 1;
/// Cancelled while queued. It never runs.
const CANCELLED: u8 = 2;
/// Cancelled while running. The handler may notice and stop early.
const ABORTED: u8 = 3;

/// A job handed to a lane's handler.
pub struct Job<T> {
    pub item: T,
    pub priority: Priority,
    state: Arc<AtomicU8>,
    closed: Arc<AtomicBool>,
}

impl<T> Job<T> {
    /// Check between stages and stop early when true.
    pub fn is_cancelled(&self) -> bool {
        self.state.load(SeqCst) == ABORTED || self.closed.load(SeqCst)
    }
}

struct Queued<T> {
    /// Rank, then submission order. The heap yields the smallest first.
    order: Reverse<(u32, u64)>,
    weight: u64,
    job: Job<T>,
}

impl<T> PartialEq for Queued<T> {
    fn eq(&self, other: &Self) -> bool {
        self.order == other.order
    }
}
impl<T> Eq for Queued<T> {}
impl<T> PartialOrd for Queued<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl<T> Ord for Queued<T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.order.cmp(&other.order)
    }
}

enum Event<T> {
    Submit(Queued<T>),
    /// A worker finished. Holds its index and whether the batch was background.
    Idle(usize, bool),
    /// Capacity was freed, or the lane closed.
    Wake,
}

/// State shared by submitters, tickets and the dispatcher.
struct Shared {
    capacity: usize,
    /// Jobs waiting at each priority, excluding cancelled ones.
    queued: [AtomicUsize; PRIORITIES],
    /// Cancelled jobs still held by the dispatcher.
    dead: AtomicUsize,
    running: AtomicUsize,
    panicked: AtomicUsize,
    sequence: AtomicU64,
    closed: Arc<AtomicBool>,
    /// Only blocking submitters and the dispatcher use this pair.
    room: Condvar,
    room_lock: Mutex<()>,
}

impl Shared {
    fn try_reserve(&self, priority: Priority) -> bool {
        self.queued[priority as usize]
            .try_update(SeqCst, SeqCst, |n| (n < self.capacity).then_some(n + 1))
            .is_ok()
    }

    fn release(&self, priority: Priority) {
        self.queued[priority as usize].fetch_sub(1, SeqCst);
    }

    fn announce_room(&self) {
        // Taking the lock orders this after a waiter's check, so none miss it.
        drop(
            self.room_lock
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        self.room.notify_all();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaneStats {
    /// Jobs waiting, indexed by `Priority as usize`.
    pub queued: [usize; PRIORITIES],
    /// Batches running now.
    pub running: usize,
    /// Batches whose handler panicked.
    pub panicked: usize,
}

/// Submits work to one lane. Cheap to clone and share between threads.
pub struct Lane<T> {
    events: Sender<Event<T>>,
    shared: Arc<Shared>,
}

impl<T> Clone for Lane<T> {
    fn clone(&self) -> Self {
        Self {
            events: self.events.clone(),
            shared: self.shared.clone(),
        }
    }
}

impl<T: Send + 'static> Lane<T> {
    /// Queues a task, or fails at once. Never waits for work to finish, so it is
    /// safe on the UI thread.
    pub fn submit(&self, task: Task<T>) -> Result<Ticket, SubmitError<T>> {
        if self.shared.closed.load(SeqCst) {
            return Err(SubmitError::Closed(task));
        }
        if !self.shared.try_reserve(task.priority) {
            return Err(SubmitError::Full(task));
        }
        self.send(task)
    }

    /// Queues a task, waiting while the queue is full. This is what slows a
    /// folder scan down to the speed of decoding.
    ///
    /// Not for the UI thread, and not from a handler of the same lane, which
    /// could wait for itself.
    pub fn submit_blocking(&self, task: Task<T>) -> Result<Ticket, SubmitError<T>> {
        let shared = &self.shared;
        let mut lock = shared
            .room_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        loop {
            if shared.closed.load(SeqCst) {
                return Err(SubmitError::Closed(task));
            }
            if shared.try_reserve(task.priority) {
                break;
            }
            lock = shared
                .room
                .wait(lock)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(lock);
        self.send(task)
    }

    fn send(&self, task: Task<T>) -> Result<Ticket, SubmitError<T>> {
        let shared = &self.shared;
        let state = Arc::new(AtomicU8::new(QUEUED));
        let priority = task.priority;
        let queued = Queued {
            order: Reverse((task.rank, shared.sequence.fetch_add(1, SeqCst))),
            weight: task.weight,
            job: Job {
                item: task.item,
                priority,
                state: state.clone(),
                closed: shared.closed.clone(),
            },
        };
        if let Err(error) = self.events.send(Event::Submit(queued)) {
            shared.release(priority);
            let Event::Submit(queued) = error.0 else {
                unreachable!("the event sent above")
            };
            return Err(SubmitError::Closed(Task {
                item: queued.job.item,
                priority,
                rank: queued.order.0 .0,
                weight: queued.weight,
            }));
        }
        let events = self.events.clone();
        Ok(Ticket {
            state,
            priority,
            shared: shared.clone(),
            wake: Arc::new(move || drop(events.send(Event::Wake))),
        })
    }

    pub fn stats(&self) -> LaneStats {
        LaneStats {
            queued: std::array::from_fn(|i| self.shared.queued[i].load(SeqCst)),
            running: self.shared.running.load(SeqCst),
            panicked: self.shared.panicked.load(SeqCst),
        }
    }
}

/// Cancels a submitted job. Dropping a ticket does not cancel anything.
#[derive(Clone)]
pub struct Ticket {
    state: Arc<AtomicU8>,
    priority: Priority,
    shared: Arc<Shared>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Ticket {
    /// Returns true if the job was still queued and will therefore never run.
    /// A running job is asked to stop. Never waits.
    pub fn cancel(&self) -> bool {
        let cancelled = self.withdraw();
        if !cancelled {
            let _ = self.state.compare_exchange(TAKEN, ABORTED, SeqCst, SeqCst);
        }
        cancelled
    }

    /// The same, but one that is running goes on undisturbed.
    pub fn withdraw(&self) -> bool {
        let cancelled = self
            .state
            .compare_exchange(QUEUED, CANCELLED, SeqCst, SeqCst)
            .is_ok();
        if cancelled {
            // Free the slot now rather than when the job would have run.
            self.shared.dead.fetch_add(1, SeqCst);
            self.shared.release(self.priority);
            (self.wake)();
        }
        cancelled
    }
}

/// The threads of a lane, without its item type.
pub(crate) struct Running {
    shared: Arc<Shared>,
    wake: Box<dyn Fn() + Send + Sync>,
    dispatcher: Option<JoinHandle<()>>,
}

impl Running {
    pub(crate) fn close(&self) {
        self.shared.closed.store(true, SeqCst);
        self.shared.announce_room();
        (self.wake)();
    }

    pub(crate) fn join(&mut self) {
        if let Some(dispatcher) = self.dispatcher.take() {
            let _ = dispatcher.join();
        }
    }
}

pub(crate) fn start<T, F>(config: LaneConfig, handler: F) -> (Lane<T>, Running)
where
    T: Send + 'static,
    F: Fn(Vec<Job<T>>) + Send + Sync + 'static,
{
    assert!(config.workers > 0 && config.background_workers > 0);
    assert!(config.capacity > 0 && config.batch_items > 0);
    let shared = Arc::new(Shared {
        capacity: config.capacity,
        queued: Default::default(),
        dead: AtomicUsize::new(0),
        running: AtomicUsize::new(0),
        panicked: AtomicUsize::new(0),
        sequence: AtomicU64::new(0),
        closed: Arc::new(AtomicBool::new(false)),
        room: Condvar::new(),
        room_lock: Mutex::new(()),
    });
    let (events, inbox) = channel();
    let handler = Arc::new(handler);
    let workers = (0..config.workers)
        .map(|index| {
            let (batches, work) = channel();
            let (events, handler, shared) = (events.clone(), handler.clone(), shared.clone());
            let thread = std::thread::Builder::new()
                .name(format!("{}-{index}", config.name))
                .spawn(move || run_worker(index, work, &events, &*handler, &shared))
                .expect("the OS can start a thread");
            Worker { batches, thread }
        })
        .collect();
    let dispatcher = Dispatcher {
        idle: (0..config.workers).collect(),
        workers,
        background_running: 0,
        queues: std::array::from_fn(|_| BinaryHeap::new()),
        shared: shared.clone(),
        config,
    };
    let dispatcher = std::thread::Builder::new()
        .name(format!("{}-queue", dispatcher.config.name))
        .spawn(move || dispatcher.run(inbox))
        .expect("the OS can start a thread");
    let wake = {
        let events = events.clone();
        Box::new(move || drop(events.send(Event::Wake)))
    };
    let lane = Lane {
        events,
        shared: shared.clone(),
    };
    let running = Running {
        shared,
        wake,
        dispatcher: Some(dispatcher),
    };
    (lane, running)
}

fn run_worker<T>(
    index: usize,
    work: Receiver<Vec<Job<T>>>,
    events: &Sender<Event<T>>,
    handler: &dyn Fn(Vec<Job<T>>),
    shared: &Shared,
) {
    for batch in work {
        let background = batch.first().is_some_and(|job| is_background(job.priority));
        // One bad photo must not take a worker down with it.
        if catch_unwind(AssertUnwindSafe(|| handler(batch))).is_err() {
            shared.panicked.fetch_add(1, SeqCst);
        }
        shared.running.fetch_sub(1, SeqCst);
        if events.send(Event::Idle(index, background)).is_err() {
            break;
        }
    }
}

struct Worker<T> {
    batches: Sender<Vec<Job<T>>>,
    thread: JoinHandle<()>,
}

struct Dispatcher<T> {
    config: LaneConfig,
    shared: Arc<Shared>,
    queues: [BinaryHeap<Queued<T>>; PRIORITIES],
    workers: Vec<Worker<T>>,
    idle: Vec<usize>,
    background_running: usize,
}

impl<T> Dispatcher<T> {
    fn run(mut self, inbox: Receiver<Event<T>>) {
        while let Ok(event) = inbox.recv() {
            self.handle(event);
            // Take everything that has arrived before choosing what runs next.
            while let Ok(event) = inbox.try_recv() {
                self.handle(event);
            }
            if self.shared.closed.load(SeqCst) {
                break;
            }
            self.discard_dead();
            self.dispatch();
            self.shared.announce_room();
        }
        for worker in self.workers {
            drop(worker.batches);
            let _ = worker.thread.join();
        }
    }

    fn handle(&mut self, event: Event<T>) {
        match event {
            Event::Submit(queued) => self.queues[queued.job.priority as usize].push(queued),
            Event::Idle(worker, background) => {
                self.idle.push(worker);
                self.background_running -= background as usize;
            }
            Event::Wake => {}
        }
    }

    /// Without this, scrolling while every worker is busy would pile up
    /// cancelled jobs without limit.
    fn discard_dead(&mut self) {
        let held: usize = self.queues.iter().map(BinaryHeap::len).sum();
        let dead = self.shared.dead.load(SeqCst);
        if dead < 64 || dead < held / 2 {
            return;
        }
        for queue in &mut self.queues {
            queue.retain(|queued| queued.job.state.load(SeqCst) != CANCELLED);
        }
        let kept: usize = self.queues.iter().map(BinaryHeap::len).sum();
        self.shared.dead.fetch_sub(held - kept, SeqCst);
    }

    fn dispatch(&mut self) {
        while let Some(&worker) = self.idle.last() {
            let Some(batch) = self.next_batch() else {
                return;
            };
            self.idle.pop();
            self.background_running += is_background(batch[0].priority) as usize;
            self.shared.running.fetch_add(1, SeqCst);
            self.workers[worker]
                .batches
                .send(batch)
                .expect("workers outlive the dispatcher");
        }
    }

    /// Jobs of one priority only, so visible photos never wait for the import
    /// half of their batch.
    fn next_batch(&mut self) -> Option<Vec<Job<T>>> {
        for priority in HIGHEST_FIRST {
            if is_background(priority) && self.background_running >= self.config.background_workers
            {
                return None;
            }
            let queue = &mut self.queues[priority as usize];
            let mut batch = Vec::new();
            let mut weight = 0u64;
            while let Some(next) = queue.peek() {
                let heavier = weight.saturating_add(next.weight);
                let full = batch.len() == self.config.batch_items
                    || (!batch.is_empty() && heavier > self.config.batch_weight);
                if full && next.job.state.load(SeqCst) != CANCELLED {
                    break;
                }
                let queued = queue.pop().expect("peeked above");
                let state = &queued.job.state;
                if state
                    .compare_exchange(QUEUED, TAKEN, SeqCst, SeqCst)
                    .is_ok()
                {
                    self.shared.release(priority);
                    weight = heavier;
                    batch.push(queued.job);
                } else {
                    self.shared.dead.fetch_sub(1, SeqCst);
                }
            }
            if !batch.is_empty() {
                return Some(batch);
            }
        }
        None
    }
}
