//! Prioritized work queues with cancellation, batching and backpressure.
//!
//! A [`Scheduler`] owns one [`Lane`] per hardware resource: CPU workers, disk
//! reads, each GPU. Work on different resources does not compete, so each lane
//! orders only its own queue. A lane is one dispatcher thread, which is the only
//! owner of the queue, plus its workers. Submitting and cancelling only touch
//! atomics and send a message, so they are safe on the UI thread.

mod isolate;
mod lane;
mod split;
mod urgency;
mod watch;

pub use isolate::{crash, isolate, Crash};
pub use lane::{Job, Lane, LaneConfig, LaneStats, SubmitError, Task, Ticket};

pub use split::{each, half, split, Crew};
pub use watch::{alive, is_given_up, Fallback, Trouble};

use std::time::Duration;

/// Owns the threads of every lane.
///
/// Dropping it discards queued work, asks running jobs to stop and waits for
/// them, so do not drop it on the UI thread. Those that are stuck are left alone.
#[derive(Default)]
pub struct Scheduler {
    lanes: Vec<lane::Running>,
}

impl Scheduler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts a lane. `handler` runs on the lane's workers and receives batches
    /// of one to `config.batch_items` jobs, all of the same priority.
    pub fn add_lane<T, F>(&mut self, config: LaneConfig, handler: F) -> Lane<T>
    where
        T: Send + 'static,
        F: Fn(Vec<Job<T>>) + Send + Sync + 'static,
    {
        self.add_watched_lane(config, handler, |_| Fallback {
            give_up: Duration::MAX,
            answer: Box::new(|_| ()),
        })
    }

    /// The same, for jobs that somebody waits for. `fallback` says who is told if one of them
    /// fails or hangs.
    pub fn add_watched_lane<T, F>(
        &mut self,
        config: LaneConfig,
        handler: F,
        fallback: impl Fn(&T) -> Fallback + Send + 'static,
    ) -> Lane<T>
    where
        T: Send + 'static,
        F: Fn(Vec<Job<T>>) + Send + Sync + 'static,
    {
        let (lane, running) = lane::start(config, handler, Box::new(fallback));
        self.lanes.push(running);
        lane
    }
}

impl Drop for Scheduler {
    fn drop(&mut self) {
        // Close all lanes before waiting for any: a job in one lane may be
        // blocked submitting to another.
        for lane in &self.lanes {
            lane.close();
        }
        for lane in &mut self.lanes {
            lane.join();
        }
    }
}
