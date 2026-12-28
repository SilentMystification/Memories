//! A network on several graphics cards, with the processor as judge.
//!
//! Each card is tried first: it has to find the same as the processor, in less time than one
//! of its threads needs. So a fault in a driver cannot spoil what is remembered.
//!
//! From then on, all work waits for a card, for the one that is expected to have time first. It
//! does not go to the processor meanwhile, which has other things to do. That only computes for
//! a trial, and if there is no card that can be used.
//!
//! Whoever waits is woken by all that changes, and looks by itself from time to time, so a card
//! that fails or is stuck holds up nobody. No more can wait than the scheduler has workers for
//! such work, and it keeps one for what the user waits for.

use crate::Net;
use memories_gpu::Gpu;
use memories_log::{info, warn};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How much of the time a graphics card may work, from 1 to 100.
static CARD_SHARE: AtomicU32 = AtomicU32::new(100);
const LONGEST_REST: std::time::Duration = std::time::Duration::from_secs(1);

/// Limits the share of the time in which a graphics card works for these networks.
pub fn limit_cards(percent: u8) {
    CARD_SHARE.store(percent.into(), Ordering::Relaxed);
}

/// How much a card may differ, in parts of the largest number of a result.
const NEAR: f32 = 0.01;

/// The cards that may compute.
#[derive(Clone, Default)]
pub struct Cards {
    /// The fastest kind first.
    pub gpus: Vec<Gpu>,
    /// Used even if they are slower than the processor. For tests.
    pub slow_too: bool,
}

type Found = Vec<Vec<f32>>;

/// Something that computes the network: a card, or what stands for one in tests.
trait Computes: Send + Sync {
    fn name(&self) -> &str;
    fn compute(&self, shape: [usize; 3], values: &[f32]) -> Result<Found, String>;
}

impl Computes for Net {
    fn name(&self) -> &str {
        &self.gpu().info.name
    }

    fn compute(&self, shape: [usize; 3], values: &[f32]) -> Result<Found, String> {
        self.run(shape, values).map_err(|error| error.to_string())
    }
}

pub struct Team {
    /// For messages.
    name: &'static str,
    members: Vec<Box<dyn Computes>>,
    slow_too: bool,
    /// One for each member.
    lines: Mutex<Vec<Line>>,
    /// Any of them has changed.
    changed: Condvar,
    patience: Patience,
}

/// After which time a card counts as stuck.
#[derive(Clone, Copy)]
struct Patience {
    /// The first run makes the shaders, which takes seconds with some drivers.
    trial: Duration,
    /// Another size of picture needs new ones.
    run: Duration,
    /// Between two looks of those who wait.
    look: Duration,
}

const PATIENCE: Patience = Patience {
    trial: Duration::from_secs(60),
    run: Duration::from_secs(20),
    look: Duration::from_millis(250),
};

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    New,
    /// Somebody tries it.
    Tried,
    Good,
    /// It is not used any more.
    Out,
}

struct Line {
    state: State,
    /// What it needs for one.
    time: Duration,
    /// Who uses it or waits for it.
    count: usize,
    /// Since when it is used or tried.
    since: Option<Instant>,
}

impl Line {
    fn wait(&self) -> Duration {
        self.time * (self.count as u32 + 1)
    }
}

/// Puts a line in order again, whatever happens to whoever is in it.
struct Turn<'a> {
    team: &'a Team,
    at: usize,
    /// What the card is afterwards, if that changes.
    then: Option<State>,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut lines = self.team.lines();
        let line = &mut lines[self.at];
        line.since = None;
        match (line.state, self.then) {
            // It took too long, and somebody else has decided meanwhile.
            (State::Out, _) => {}
            (_, Some(state)) => line.state = state,
            _ => {}
        }
        drop(lines);
        self.team.changed.notify_all();
    }
}

impl Team {
    /// Cards that cannot be used are left out. `model` and `outputs` are as for [`Net::new`].
    pub fn new(cards: &Cards, name: &'static str, model: &[u8], outputs: &[&str]) -> Self {
        let member = |gpu: &Gpu| match Net::new(gpu.clone(), model, outputs) {
            Ok(net) => Some(Box::new(net) as Box<dyn Computes>),
            Err(error) => {
                warn!("{name} on {}: {error}", gpu.info.name);
                None
            }
        };
        let members = cards.gpus.iter().filter_map(member).collect();
        Self::of(name, members, cards.slow_too, PATIENCE)
    }

    fn of(
        name: &'static str,
        members: Vec<Box<dyn Computes>>,
        slow_too: bool,
        patience: Patience,
    ) -> Self {
        let line = |_| Line {
            state: State::New,
            time: Duration::ZERO,
            count: 0,
            since: None,
        };
        Self {
            name,
            lines: Mutex::new(members.iter().map(line).collect()),
            members,
            slow_too,
            changed: Condvar::new(),
            patience,
        }
    }

    fn lines(&self) -> MutexGuard<'_, Vec<Line>> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs the network with this input. `processor` does the same without a graphics card, and
    /// is only used for a trial or if there is no card. Waits for a card otherwise.
    pub fn run<E>(
        &self,
        shape: [usize; 3],
        values: &[f32],
        processor: impl Fn() -> Result<Found, E>,
    ) -> Result<Found, E> {
        loop {
            memories_scheduler::alive();
            let mut lines = self.lines();
            self.look_for_stuck(&mut lines);
            if let Some(at) = lines.iter().position(|line| line.state == State::New) {
                (lines[at].state, lines[at].since) = (State::Tried, Some(Instant::now()));
                drop(lines);
                return self.try_out(at, shape, values, &processor);
            }
            let good = lines.iter().enumerate();
            let good = good.filter(|(_, line)| line.state == State::Good);
            let next = good.min_by_key(|(_, line)| line.wait()).map(|(at, _)| at);
            let Some(at) = next else {
                if lines.iter().all(|line| line.state != State::Tried) {
                    drop(lines);
                    return processor();
                }
                // The verdict decides.
                drop(self.rest(lines));
                continue;
            };
            // Tells the reason if it does not work, and then another one is looked for.
            if let Some(found) = self.queue(lines, at, shape, values) {
                return Ok(found);
            }
        }
    }

    /// Until something changes, or it is time to look for what is stuck.
    fn rest<'a>(&'a self, lines: MutexGuard<'a, Vec<Line>>) -> MutexGuard<'a, Vec<Line>> {
        let woken = self.changed.wait_timeout(lines, self.patience.look);
        woken.unwrap_or_else(PoisonError::into_inner).0
    }

    /// Waits for this card and uses it. `None` if it cannot be used any more.
    fn queue<'a>(
        &'a self,
        mut lines: MutexGuard<'a, Vec<Line>>,
        at: usize,
        shape: [usize; 3],
        values: &[f32],
    ) -> Option<Found> {
        lines[at].count += 1;
        while lines[at].state == State::Good && lines[at].since.is_some() {
            // Others can have the card for minutes. That is no fault of this job, and a card
            // that is stuck is noticed below.
            memories_scheduler::alive();
            lines = self.rest(lines);
            self.look_for_stuck(&mut lines);
        }
        if lines[at].state != State::Good {
            lines[at].count -= 1;
            return None;
        }
        lines[at].since = Some(Instant::now());
        drop(lines);
        let mut turn = Turn {
            team: self,
            at,
            then: None,
        };
        let began = Instant::now();
        let found = self.members[at].compute(shape, values);
        // Under a limit the card rests after each piece of work, for as long as the limit says.
        let share = CARD_SHARE.load(Ordering::Relaxed).clamp(1, 100);
        if share < 100 {
            std::thread::sleep((began.elapsed() * (100 - share) / share).min(LONGEST_REST));
        }
        if let Err(error) = &found {
            warn!("{} on {}: {error}", self.name, self.members[at].name());
            turn.then = Some(State::Out);
        }
        self.lines()[at].count -= 1;
        drop(turn);
        found.ok()
    }

    /// A card that does not answer is not used any more, so that nobody waits for it. Whoever
    /// uses it is stuck with it, which the scheduler sees.
    fn look_for_stuck(&self, lines: &mut [Line]) {
        let mut found = false;
        for (at, line) in lines.iter_mut().enumerate() {
            let most = match line.state {
                State::Tried => self.patience.trial,
                State::Good => self.patience.run,
                State::New | State::Out => continue,
            };
            if line.since.is_some_and(|since| since.elapsed() > most) {
                line.state = State::Out;
                found = true;
                let card = self.members[at].name();
                warn!("{} on {card}: no answer, so it is not used", self.name);
            }
        }
        if found {
            self.changed.notify_all();
        }
    }

    fn try_out<E>(
        &self,
        at: usize,
        shape: [usize; 3],
        values: &[f32],
        processor: impl Fn() -> Result<Found, E>,
    ) -> Result<Found, E> {
        let mut turn = Turn {
            team: self,
            at,
            // If the input was no good for a trial, or the processor fails.
            then: Some(State::New),
        };
        let start = Instant::now();
        let found = processor()?;
        let alone = start.elapsed();
        turn.then = Some(match self.judge(at, shape, values, &found, alone) {
            Some(time) => {
                self.lines()[at].time = time;
                State::Good
            }
            None => State::Out,
        });
        Ok(found)
    }

    /// What the card needs, if it can be used.
    fn judge(
        &self,
        at: usize,
        shape: [usize; 3],
        values: &[f32],
        wanted: &Found,
        alone: Duration,
    ) -> Option<Duration> {
        let member = &self.members[at];
        let (what, name) = (self.name, member.name());
        // Once more for the time: the first run makes the shaders.
        let first = member.compute(shape, values);
        let start = Instant::now();
        let found = first.and_then(|_| member.compute(shape, values));
        let time = start.elapsed();
        match found {
            Err(error) => {
                warn!("{what} on {name}: {error}");
                None
            }
            Ok(found) if !alike(wanted, &found) => {
                warn!("{what} on {name}: other results than on the processor, so it is not used");
                None
            }
            Ok(_) if time >= alone && !self.slow_too => {
                info!("{what} on {name}: {time:?}, but {alone:?} on the processor");
                None
            }
            Ok(_) => {
                info!("{what} on {name}: {time:?} instead of {alone:?} on the processor");
                Some(time)
            }
        }
    }

    /// How many cards have passed the trial.
    pub fn trusted(&self) -> usize {
        let lines = self.lines();
        let good = lines.iter().filter(|line| line.state == State::Good);
        good.count()
    }
}

fn alike(a: &Found, b: &Found) -> bool {
    let near = |(a, b): (&Vec<f32>, &Vec<f32>)| {
        let most = a.iter().fold(0.01f32, |most, value| most.max(value.abs()));
        // What is no number is not near to anything.
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() <= most * NEAR)
    };
    a.len() == b.len() && a.iter().zip(b).all(near)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
    use std::sync::Arc;

    /// Stands for a card.
    #[derive(Default)]
    struct Pretended {
        time: Duration,
        used: AtomicUsize,
        /// Never two at once.
        busy: AtomicBool,
        /// From this use on, it gives an error, a wrong answer, or none for a long time.
        fails: Option<usize>,
        lies: bool,
        sticks: Option<usize>,
    }

    const STUCK: Duration = Duration::from_millis(1500);

    impl Computes for Arc<Pretended> {
        fn name(&self) -> &str {
            "a card"
        }

        fn compute(&self, _: [usize; 3], values: &[f32]) -> Result<Found, String> {
            assert!(!self.busy.swap(true, SeqCst), "two at once");
            let use_ = self.used.fetch_add(1, SeqCst);
            let sticks = self.sticks.is_some_and(|from| use_ >= from);
            std::thread::sleep(if sticks { STUCK } else { self.time });
            self.busy.store(false, SeqCst);
            match self.fails.is_some_and(|from| use_ >= from) {
                true => Err("it is lost".into()),
                false => Ok(vec![vec![values[0] + self.lies as u8 as f32]]),
            }
        }
    }

    const MS: Duration = Duration::from_millis(1);

    struct Try {
        team: Team,
        cards: Vec<Arc<Pretended>>,
        /// How often the processor was used.
        alone: AtomicUsize,
        /// How long the processor takes.
        processor: Duration,
    }

    impl Try {
        fn new(cards: Vec<Pretended>) -> Self {
            Self::patient(cards, 300 * MS)
        }

        fn patient(cards: Vec<Pretended>, most: Duration) -> Self {
            let cards: Vec<_> = cards.into_iter().map(Arc::new).collect();
            let members = cards.iter().map(|card| Box::new(card.clone()) as Box<_>);
            let patience = Patience {
                trial: most,
                run: most,
                look: 10 * MS,
            };
            Self {
                team: Team::of("a test", members.collect(), false, patience),
                cards,
                alone: AtomicUsize::new(0),
                processor: 40 * MS,
            }
        }

        /// For cards that must pass their trial: a busy machine can make their short times
        /// several times longer, and then they would be slower than this processor, or be taken
        /// for stuck.
        fn slow_processor(cards: Vec<Pretended>) -> Self {
            Self {
                processor: 200 * MS,
                ..Self::patient(cards, 10_000 * MS)
            }
        }

        fn once(&self, value: f32) {
            let found = self.team.run([1, 1, 1], &[value], || {
                self.alone.fetch_add(1, SeqCst);
                std::thread::sleep(self.processor);
                Ok::<_, ()>(vec![vec![value]])
            });
            assert_eq!(found, Ok(vec![vec![value]]));
        }

        /// Many threads at once. Returns how long all of them took.
        fn many(&self, threads: usize, each: usize) -> Duration {
            let start = Instant::now();
            std::thread::scope(|scope| {
                for thread in 0..threads {
                    scope.spawn(move || {
                        (0..each).for_each(|i| self.once((thread * each + i) as f32));
                    });
                }
            });
            assert!(self.team.lines().iter().all(|line| line.count == 0));
            start.elapsed()
        }

        fn used(&self) -> Vec<usize> {
            let used = self.cards.iter().map(|card| card.used.load(SeqCst));
            used.collect()
        }

        fn alone(&self) -> usize {
            self.alone.load(SeqCst)
        }
    }

    fn card(time: Duration) -> Pretended {
        Pretended {
            time,
            ..Default::default()
        }
    }

    #[test]
    fn a_job_that_waits_for_a_busy_card_is_not_taken_for_stuck() {
        use memories_core::Priority;
        use memories_scheduler::{Fallback, Job, LaneConfig, Scheduler, Task};
        let all = Arc::new(Try::new(vec![card(MS)]));
        // The trial, and then somebody else has the card.
        all.once(1.0);
        all.team.lines()[0].since = Some(Instant::now());
        let (stuck, answers) = std::sync::mpsc::channel();
        let (report, done) = std::sync::mpsc::channel();
        let mut scheduler = Scheduler::new();
        let mut config = LaneConfig::new("waiting", 1, 10);
        config.patience = 20 * MS;
        let team = all.clone();
        let handler = move |jobs: Vec<Job<u32>>| {
            for _ in jobs {
                team.once(2.0);
                let _ = report.send(());
            }
        };
        let lane = scheduler.add_watched_lane(config, handler, move |_| {
            let stuck = stuck.clone();
            Fallback {
                give_up: 150 * MS,
                answer: Box::new(move |trouble| {
                    let _ = stuck.send(trouble);
                }),
            }
        });
        assert!(lane.submit(Task::new(Priority::Visible, 0)).is_ok());
        for _ in 0..60 {
            std::thread::sleep(10 * MS);
            all.team.lines()[0].since = Some(Instant::now());
        }
        all.team.lines()[0].since = None;
        all.team.changed.notify_all();
        done.recv_timeout(2000 * MS).expect("it gets its turn");
        assert!(answers.try_recv().is_err(), "it was taken for stuck");
    }

    #[test]
    fn all_wait_for_a_busy_card_and_for_its_trial() {
        let all = Try::new(vec![card(5 * MS)]);
        all.many(8, 5);
        assert_eq!(all.alone(), 1, "only for the trial");
        // Twice for the trial, and for all but the first.
        assert_eq!(all.used(), [2 + 39]);
    }

    #[test]
    fn several_cards_share_the_work_by_their_speed() {
        // Long enough that the jitter of a slow machine changes little, and so many at once
        // that waiting for the fast one is clearly worse than the slow one.
        let all = Try::slow_processor(vec![card(48 * MS), card(8 * MS)]);
        all.many(1, 2);
        assert_eq!((all.team.trusted(), all.alone()), (2, 2));
        let before = all.used();
        all.many(16, 5);
        let used = all.used();
        let [slow, fast] = [0, 1].map(|i| used[i] - before[i]);
        assert_eq!((slow + fast, all.alone()), (80, 2));
        // Six times as fast, but a busy machine sleeps longer than asked. Without regard to the
        // speed it would be 40 each.
        assert!(slow > 0 && fast > 2 * slow, "{slow} and {fast}");
        // One at a time goes to the fast one, although it is not the first.
        let before = all.used();
        all.many(1, 5);
        assert_eq!(all.used(), [before[0], before[1] + 5]);
    }

    #[test]
    fn a_card_that_is_rejected_wakes_those_who_wait_for_the_verdict() {
        let wrong = Pretended {
            lies: true,
            ..card(5 * MS)
        };
        let lost = Pretended {
            fails: Some(0),
            ..card(5 * MS)
        };
        for card in [wrong, lost, card(80 * MS)] {
            let all = Try::new(vec![card]);
            let took = all.many(4, 2);
            assert_eq!((all.team.trusted(), all.alone()), (0, 8));
            assert!(took < 1000 * MS, "{took:?}");
        }
    }

    #[test]
    fn a_trial_without_a_verdict_is_done_again_by_another() {
        let all = Try::new(vec![card(MS)]);
        let shape = [1, 1, 1];
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let found = all.team.run(shape, &[1.0], || {
                    std::thread::sleep(60 * MS);
                    Err::<Found, _>("no picture")
                });
                assert_eq!(found, Err("no picture"));
            });
            std::thread::sleep(20 * MS);
            all.many(4, 1);
        });
        assert_eq!((all.team.trusted(), all.alone()), (1, 1));
        // The same if it panics.
        let all = Try::new(vec![card(MS)]);
        let run = || {
            all.team.run(shape, &[1.0], || -> Result<Found, ()> {
                panic!("on purpose")
            })
        };
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).is_err());
        all.many(4, 1);
        assert_eq!((all.team.trusted(), all.alone()), (1, 1));
    }

    #[test]
    fn a_card_that_fails_hands_its_work_to_the_next() {
        let failing = Pretended {
            fails: Some(6),
            ..card(2 * MS)
        };
        let all = Try::slow_processor(vec![failing, card(8 * MS)]);
        all.many(6, 6);
        assert_eq!(
            (all.team.trusted(), all.alone()),
            (1, 2),
            "the other one goes on"
        );
        assert_eq!(all.used()[0], 7, "not used again");
        // The last one: then the processor does it.
        let failing = Pretended {
            fails: Some(6),
            ..card(2 * MS)
        };
        let all = Try::new(vec![failing]);
        all.many(6, 6);
        assert_eq!(all.team.trusted(), 0);
        assert_eq!(all.alone(), 36 - 4, "all but the four that it did");
    }

    #[test]
    fn nobody_waits_for_a_card_that_is_stuck() {
        // In use, and in its trial.
        for from in [4, 0] {
            let stuck = Pretended {
                sticks: Some(from),
                ..card(2 * MS)
            };
            let all = Try::new(vec![stuck]);
            if from > 0 {
                all.many(1, 3);
            }
            std::thread::scope(|scope| {
                scope.spawn(|| all.once(7.0));
                std::thread::sleep(20 * MS);
                let start = Instant::now();
                std::thread::scope(|scope| {
                    (0..4).for_each(|i| {
                        drop(scope.spawn({
                            let all = &all;
                            move || all.once(i as f32)
                        }))
                    });
                });
                let took = start.elapsed();
                assert!(took < STUCK - 300 * MS, "{from}: {took:?}");
            });
            assert_eq!(all.team.trusted(), 0, "{from}: also after it has answered");
        }
    }

    #[test]
    fn without_cards_the_processor_does_it_at_once() {
        let all = Try::new(Vec::new());
        let took = all.many(4, 2);
        assert!(all.alone() == 8 && took < 400 * MS, "{took:?}");
    }

    #[test]
    fn a_wrong_card_is_not_used() {
        let right = vec![vec![1.0, -20.0]];
        assert!(alike(&right, &vec![vec![1.1, -20.1]]));
        for wrong in [vec![1.0, -21.0], vec![f32::NAN, -20.0], vec![1.0]] {
            assert!(!alike(&right, &vec![wrong]));
        }
        let Some(gpu) = Gpu::for_test() else { return };
        let model = include_bytes!("../../faces/models/yunet.onnx");
        let cards = Cards {
            gpus: vec![gpu],
            slow_too: true,
        };
        let shape = [3, 64, 64];
        let values = vec![100.0; 3 * 64 * 64];
        let truth = Net::new(cards.gpus[0].clone(), model, &[]).unwrap();
        let truth = truth.run(shape, &values).unwrap();
        for (factor, good) in [(1.0, 1), (2.0, 0)] {
            let team = Team::new(&cards, "faces", model, &[]);
            let answer: Found = truth
                .iter()
                .map(|values| values.iter().map(|v| v * factor).collect())
                .collect();
            for _ in 0..2 {
                let found = team.run(shape, &values, || Ok::<_, ()>(answer.clone()));
                assert!(alike(&answer, &found.unwrap()));
                assert_eq!(team.trusted(), good);
            }
        }
        let team = Team::new(&cards, "nothing", b"no model", &[]);
        let found = team.run(shape, &values, || Ok::<_, ()>(vec![vec![5.0]]));
        assert_eq!(found, Ok(vec![vec![5.0]]));
    }
}
