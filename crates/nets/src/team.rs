//! A network on several graphics cards, with the processor as judge and as helper.
//!
//! Each card is tried first: it has to find the same as the processor, in less time than one
//! of its threads needs. So a fault in a driver cannot spoil what is remembered. While all
//! cards are busy for longer than the processor needs, that does the work.

use crate::Net;
use memories_gpu::Gpu;
use memories_log::{info, warn};
use std::sync::atomic::{AtomicU64, AtomicU8, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// How much a card may differ, in parts of the largest number of a result.
const NEAR: f32 = 0.01;

const NEW: u8 = 0;
const TRIED: u8 = 1;
const GOOD: u8 = 2;
const OUT: u8 = 3;

/// The cards that may compute.
#[derive(Clone, Default)]
pub struct Cards {
    /// The fastest kind first.
    pub gpus: Vec<Gpu>,
    /// Used even if they are slower than the processor. For tests.
    pub slow_too: bool,
}

pub struct Team {
    /// For messages.
    name: &'static str,
    members: Vec<Member>,
    slow_too: bool,
    /// What the processor needs, in nanoseconds.
    alone: AtomicU64,
}

struct Member {
    net: Net,
    state: AtomicU8,
    /// Nanoseconds that it needs.
    time: AtomicU64,
    /// Who uses it or waits for it.
    line: AtomicUsize,
}

type Found = Vec<Vec<f32>>;

impl Team {
    /// Cards that cannot be used are left out. `model` and `outputs` are as for [`Net::new`].
    pub fn new(cards: &Cards, name: &'static str, model: &[u8], outputs: &[&str]) -> Self {
        let member = |gpu: &Gpu| match Net::new(gpu.clone(), model, outputs) {
            Ok(net) => Some(Member {
                net,
                state: AtomicU8::new(NEW),
                time: AtomicU64::new(0),
                line: AtomicUsize::new(0),
            }),
            Err(error) => {
                warn!("{name} on {}: {error}", gpu.info.name);
                None
            }
        };
        Self {
            name,
            members: cards.gpus.iter().filter_map(member).collect(),
            slow_too: cards.slow_too,
            alone: AtomicU64::new(0),
        }
    }

    /// Runs the network with this input. `processor` does the same without a graphics card.
    pub fn run<E>(
        &self,
        shape: [usize; 3],
        values: &[f32],
        processor: impl Fn() -> Result<Found, E>,
    ) -> Result<Found, E> {
        for member in &self.members {
            let state = member.state.load(Relaxed);
            if state == NEW {
                let first = member
                    .state
                    .compare_exchange(NEW, TRIED, Relaxed, Relaxed)
                    .is_ok();
                if first {
                    let start = Instant::now();
                    let found = processor();
                    let state = match &found {
                        Ok(found) => self.judge(member, shape, values, found, start.elapsed()),
                        // The input was no good for a trial.
                        Err(_) => NEW,
                    };
                    member.state.store(state, Relaxed);
                    return found;
                }
            }
            if state != GOOD {
                continue;
            }
            let before = member.line.fetch_add(1, Relaxed) as u64;
            let wait = (before + 1) * member.time.load(Relaxed);
            let found = (self.slow_too || wait < self.alone.load(Relaxed))
                .then(|| member.net.run(shape, values));
            member.line.fetch_sub(1, Relaxed);
            match found {
                Some(Ok(found)) => return Ok(found),
                Some(Err(error)) => {
                    member.state.store(OUT, Relaxed);
                    warn!("{} on {}: {error}", self.name, member.name());
                }
                None => {}
            }
        }
        processor()
    }

    fn judge(
        &self,
        member: &Member,
        shape: [usize; 3],
        values: &[f32],
        wanted: &Found,
        alone: Duration,
    ) -> u8 {
        let (what, name) = (self.name, member.name());
        // Once more for the time: the first run makes the shaders.
        let first = member.net.run(shape, values);
        let start = Instant::now();
        let found = first.and_then(|_| member.net.run(shape, values));
        let time = start.elapsed();
        match found {
            Err(error) => {
                warn!("{what} on {name}: {error}");
                OUT
            }
            Ok(found) if !alike(wanted, &found) => {
                warn!("{what} on {name}: other results than on the processor, so it is not used");
                OUT
            }
            Ok(_) if time >= alone && !self.slow_too => {
                info!("{what} on {name}: {time:?}, but {alone:?} on the processor");
                OUT
            }
            Ok(_) => {
                info!("{what} on {name}: {time:?} instead of {alone:?} on the processor");
                self.alone.store(alone.as_nanos() as u64, Relaxed);
                member.time.store(time.as_nanos() as u64, Relaxed);
                GOOD
            }
        }
    }

    /// How many cards have passed the trial.
    pub fn trusted(&self) -> usize {
        let good = |member: &&Member| member.state.load(Relaxed) == GOOD;
        self.members.iter().filter(good).count()
    }
}

impl Member {
    fn name(&self) -> &str {
        &self.net.gpu().info.name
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
