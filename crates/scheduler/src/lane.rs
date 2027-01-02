use crate::urgency::Urgency;
use crate::watch::{Fallback, Trouble, Watched};
use memories_core::Priority;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const PRIORITIES: usize = 4;
/// Workers that replace stuck ones, for each worker of a lane. If that is not enough, more
/// would not help either.
const SPARE: usize = 2;
/// A worker without work for so long ends. Most of the time a library is only looked at, and
/// then a lane has none at all.
const REST: Duration = Duration::from_secs(10);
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
    /// At most. Each begins when there is work that no other one is free for.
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
    /// A worker whose job has not shown for so long that it goes on is replaced. That costs
    /// little, so it does not matter if the job was only slow. The same for how long the end
    /// of the lane waits for it.
    pub patience: Duration,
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
            patience: Duration::from_secs(20),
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
    /// While it runs.
    watched: Option<Arc<Watched>>,
}

impl<T> Job<T> {
    /// Check between stages and stop early when true. This also shows that the job goes on.
    pub fn is_cancelled(&self) -> bool {
        if let Some(watched) = &self.watched {
            watched.alive();
            // Whatever it still did, nobody would know of it.
            if watched.is_over() {
                return true;
            }
        }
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
    /// A worker finished. Holds its number.
    Idle(usize),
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
    workers: AtomicUsize,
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
    /// Threads there are now, without those that are stuck.
    pub workers: usize,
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
            // Waiting for those after this one is no fault of a job that asks.
            crate::alive();
            lock = shared
                .room
                .wait_timeout(lock, Duration::from_millis(500))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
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
                watched: None,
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

    /// Nothing waits or runs.
    pub fn is_idle(&self) -> bool {
        // In this order, because jobs go from the one to the other.
        let waiting = self.shared.queued.iter().any(|n| n.load(SeqCst) > 0);
        !waiting && self.shared.running.load(SeqCst) == 0
    }

    pub fn stats(&self) -> LaneStats {
        LaneStats {
            queued: std::array::from_fn(|i| self.shared.queued[i].load(SeqCst)),
            running: self.shared.running.load(SeqCst),
            workers: self.shared.workers.load(SeqCst),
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

type FallbackOf<T> = Box<dyn Fn(&T) -> Fallback + Send>;

pub(crate) fn start<T, F>(
    config: LaneConfig,
    handler: F,
    fallback: FallbackOf<T>,
) -> (Lane<T>, Running)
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
        workers: AtomicUsize::new(0),
        panicked: AtomicUsize::new(0),
        sequence: AtomicU64::new(0),
        closed: Arc::new(AtomicBool::new(false)),
        room: Condvar::new(),
        room_lock: Mutex::new(()),
    });
    let (events, inbox) = channel();
    let handler = Arc::new(handler);
    let hire = {
        let (events, shared, name) = (events.clone(), shared.clone(), config.name);
        move |number: usize| {
            let (batches, work) = channel();
            let (events, handler, shared) = (events.clone(), handler.clone(), shared.clone());
            let thread = std::thread::Builder::new()
                .name(format!("{name}-{number}"))
                .spawn(move || run_worker(number, work, &events, &*handler, &shared));
            thread.map(|thread| Worker {
                batches,
                thread,
                running: None,
            })
        }
    };
    let dispatcher = Dispatcher {
        idle: Vec::new(),
        workers: HashMap::new(),
        next: 0,
        hire: Box::new(hire),
        fallback,
        stuck: Vec::new(),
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
    number: usize,
    work: Receiver<Batch<T>>,
    events: &Sender<Event<T>>,
    handler: &dyn Fn(Vec<Job<T>>),
    shared: &Shared,
) {
    let mut urgency = Urgency::default();
    for (batch, watched) in work {
        urgency.set(!watched.background);
        watched.begin();
        // One bad photo must not take a worker down with it.
        if memories_faults::catch("a job", || handler(batch)).is_err() {
            shared.panicked.fetch_add(1, SeqCst);
            watched.answer(Trouble::Panicked);
        }
        watched.finish();
        shared.running.fetch_sub(1, SeqCst);
        if events.send(Event::Idle(number)).is_err() {
            break;
        }
    }
}

type Batch<T> = (Vec<Job<T>>, Arc<Watched>);

struct Worker<T> {
    batches: Sender<Batch<T>>,
    thread: JoinHandle<()>,
    running: Option<Arc<Watched>>,
}

/// A thread that was replaced, and what it is at.
struct Stuck {
    thread: JoinHandle<()>,
    running: Arc<Watched>,
}

struct Dispatcher<T> {
    config: LaneConfig,
    shared: Arc<Shared>,
    queues: [BinaryHeap<Queued<T>>; PRIORITIES],
    /// By number. That of a stuck one is not given again.
    workers: HashMap<usize, Worker<T>>,
    next: usize,
    hire: Box<dyn Fn(usize) -> std::io::Result<Worker<T>> + Send>,
    fallback: FallbackOf<T>,
    stuck: Vec<Stuck>,
    /// And since when. The last one is used first, so that those that are too many get to rest.
    idle: Vec<(usize, Instant)>,
    background_running: usize,
}

impl<T> Dispatcher<T> {
    fn run(mut self, inbox: Receiver<Event<T>>) {
        let look = (self.config.patience / 4).min(Duration::from_secs(1));
        loop {
            let running = self.workers.values().any(|worker| worker.running.is_some());
            // The last is for work that no thread could be started for.
            let event = if running || !self.stuck.is_empty() || self.has_work() {
                inbox.recv_timeout(look)
            } else if !self.workers.is_empty() {
                inbox.recv_timeout(REST)
            } else {
                inbox.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match event {
                Ok(event) => self.handle(event),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            // Take everything that has arrived before choosing what runs next.
            while let Ok(event) = inbox.try_recv() {
                self.handle(event);
            }
            if self.shared.closed.load(SeqCst) {
                break;
            }
            self.replace_stuck();
            self.discard_dead();
            self.dispatch();
            self.send_to_rest();
            self.shared.workers.store(self.workers.len(), SeqCst);
            self.shared.announce_room();
        }
        self.end();
    }

    /// Waits for the workers, but not for those that are stuck.
    fn end(self) {
        let patience = self.config.patience;
        // Those that wait for work end by this.
        let ending = self.workers.into_values().map(|worker| Stuck {
            running: worker
                .running
                .unwrap_or_else(|| Arc::new(Watched::new(Vec::new(), false))),
            thread: worker.thread,
        });
        let ending: Vec<Stuck> = ending.collect();
        for worker in ending.into_iter().chain(self.stuck) {
            while !worker.thread.is_finished() && worker.running.silent() < patience {
                std::thread::sleep(Duration::from_millis(1));
            }
            if worker.thread.is_finished() {
                let _ = worker.thread.join();
            }
        }
    }

    /// Goes on without workers that have not shown for a while that they work.
    fn replace_stuck(&mut self) {
        self.stuck.retain(|stuck| !stuck.thread.is_finished());
        for stuck in &self.stuck {
            stuck.running.give_up();
        }
        let silent = self.workers.iter().filter(|(_, worker)| {
            let running = worker.running.as_ref();
            running.is_some_and(|running| running.silent() >= self.config.patience)
        });
        let silent: Vec<usize> = silent.map(|(number, _)| *number).collect();
        for number in silent {
            if self.stuck.len() >= SPARE * self.config.workers {
                // Nobody waits for it for ever, though.
                if let Some(running) = &self.workers[&number].running {
                    running.give_up();
                }
                continue;
            }
            let old = self.workers.remove(&number).expect("found above");
            let running = old.running.expect("found above");
            self.background_running -= running.background as usize;
            self.stuck.push(Stuck {
                thread: old.thread,
                running,
            });
            // Another one begins as soon as there is work for it.
        }
    }

    fn handle(&mut self, event: Event<T>) {
        match event {
            Event::Submit(queued) => self.queues[queued.job.priority as usize].push(queued),
            Event::Idle(number) => {
                // One that was replaced is not needed any more, and ends.
                if let Some(worker) = self.workers.get_mut(&number) {
                    let running = worker.running.take();
                    let background = running.is_some_and(|running| running.background);
                    self.background_running -= background as usize;
                    self.idle.push((number, Instant::now()));
                }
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

    /// Ends the workers that have had nothing to do for a while.
    fn send_to_rest(&mut self) {
        let over = |(_, since): &(usize, Instant)| since.elapsed() >= REST;
        for (number, _) in self.idle.extract_if(.., |idle| over(idle)) {
            let Some(worker) = self.workers.remove(&number) else {
                continue;
            };
            // Without this it ends, and it is waiting for nothing else.
            drop(worker.batches);
            let _ = worker.thread.join();
        }
    }

    /// Whether something waits that may run now. It may also be cancelled.
    fn has_work(&self) -> bool {
        HIGHEST_FIRST.into_iter().any(|priority| {
            let held = is_background(priority)
                && self.background_running >= self.config.background_workers;
            !held && !self.queues[priority as usize].is_empty()
        })
    }

    /// One that has nothing to do, or a new one. `None` if there are enough.
    fn free_worker(&mut self) -> Option<usize> {
        if let Some((number, _)) = self.idle.pop() {
            return Some(number);
        }
        if self.workers.len() >= self.config.workers {
            return None;
        }
        // If the system has no more threads, those that are there do it.
        let new = (self.hire)(self.next).ok()?;
        self.next += 1;
        self.workers.insert(self.next - 1, new);
        Some(self.next - 1)
    }

    fn dispatch(&mut self) {
        while self.has_work() {
            let Some(worker) = self.free_worker() else {
                return;
            };
            let Some(mut batch) = self.next_batch() else {
                self.idle.push((worker, Instant::now()));
                return;
            };
            let background = is_background(batch[0].priority);
            self.background_running += background as usize;
            let fallbacks = batch.iter().map(|job| (self.fallback)(&job.item));
            let watched = Arc::new(Watched::new(fallbacks.collect(), background));
            for job in &mut batch {
                job.watched = Some(watched.clone());
            }
            let worker = self.workers.get_mut(&worker).expect("idle ones are there");
            worker.running = Some(watched.clone());
            worker
                .batches
                .send((batch, watched))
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
                    // Counted before it is none that waits, so that it always counts as one.
                    if batch.is_empty() {
                        self.shared.running.fetch_add(1, SeqCst);
                    }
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
