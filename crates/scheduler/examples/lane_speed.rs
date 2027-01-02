//! What a lane itself costs, apart from the work: `cargo run --release -p memories-scheduler
//! --example lane_speed`.

use memories_core::Priority;
use memories_scheduler::{Job, LaneConfig, Scheduler, Task};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

fn middle(mut all: Vec<Duration>) -> Duration {
    all.sort_unstable();
    all[all.len() / 2]
}

fn main() {
    const JOBS: usize = 200_000;
    for (workers, spin) in [(4, 0), (16, 0), (4, 50), (16, 50)] {
        let times = (0..5).map(|_| {
            let mut scheduler = Scheduler::new();
            let (done, all) = channel();
            let config = LaneConfig::new("speed", workers, JOBS);
            let lane = scheduler.add_lane(config, move |batch: Vec<Job<()>>| {
                let begun = Instant::now();
                while begun.elapsed() < Duration::from_micros(spin) {
                    std::hint::spin_loop();
                }
                done.send(batch.len()).unwrap();
            });
            let jobs = if spin > 0 { JOBS / 10 } else { JOBS };
            let begun = Instant::now();
            for _ in 0..jobs {
                assert!(lane.submit(Task::new(Priority::Visible, ())).is_ok());
            }
            assert_eq!(all.iter().take(jobs).count(), jobs);
            begun.elapsed() / jobs as u32
        });
        let time = middle(times.collect());
        println!("{workers} workers, jobs of {spin} µs: one each {time:?}");
    }
    // One after the other, as for a photo that is opened.
    let mut scheduler = Scheduler::new();
    let (done, all) = channel();
    let lane = scheduler.add_lane(LaneConfig::new("one", 4, 10), move |_: Vec<Job<()>>| {
        done.send(Instant::now()).unwrap();
    });
    let times = (0..5_000).map(|_| {
        let begun = Instant::now();
        assert!(lane.submit(Task::new(Priority::Visible, ())).is_ok());
        all.recv().unwrap() - begun
    });
    println!("from asking to beginning: {:?}", middle(times.collect()));
    drop(scheduler);
    let times = (0..5_000).map(|_| {
        let begun = Instant::now();
        assert!(memories_scheduler::isolate("nothing", || ()).is_ok());
        begun.elapsed()
    });
    println!("on a thread that may crash: {:?}", middle(times.collect()));
}
