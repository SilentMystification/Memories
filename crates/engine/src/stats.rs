//! What the computer and the app are doing, for the debug overlay.
//!
//! Nothing here runs unless the overlay is shown: a [`Sampler`] is made when it
//! opens, asked once a second on a scheduler worker, and dropped when it closes.

use std::time::Instant;

#[cfg(windows)]
#[path = "stats/windows.rs"]
mod system;
#[cfg(any(target_os = "linux", target_os = "android"))]
#[path = "stats/linux.rs"]
mod system;
#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
#[path = "stats/other.rs"]
mod system;

/// Bytes of the computer's memory.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Memory {
    pub total: u64,
    /// Free or given up at once when asked for.
    pub available: u64,
    /// Held by this program.
    pub app: u64,
}

/// `None` if the system does not tell.
pub(crate) fn memory() -> Option<Memory> {
    system::memory()
}

/// One graphics card. What the system does not tell is `None`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuLoad {
    pub name: String,
    /// 0 to 1, of all programs together.
    pub load: Option<f32>,
    /// Bytes of its own memory in use, and how many it has.
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
}

/// Bytes per second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Transfer {
    pub read: f64,
    pub write: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    /// Threads of this program.
    pub threads: Option<u32>,
    pub memory: Option<Memory>,
    pub gpus: Vec<GpuLoad>,
    /// All drives, all programs.
    pub disk: Option<Transfer>,
    /// What this program reads and writes, also what comes from the file cache.
    pub app_io: Option<Transfer>,
    /// Scheduler jobs, not counting the one that made this.
    pub jobs_running: usize,
    pub jobs_waiting: usize,
    /// Milliseconds it took to read and decode the last original, and its
    /// width and height as decoded.
    pub last_original: Option<(f32, u32, u32)>,
}

/// Totals that only mean something as a change over time.
#[derive(Clone, Copy, Default)]
struct Totals {
    disk: Option<[u64; 2]>,
    app: Option<[u64; 2]>,
}

fn rate(now: Option<[u64; 2]>, before: Option<[u64; 2]>, seconds: f64) -> Option<Transfer> {
    let (now, before) = (now?, before?);
    let per = |i: usize| now[i].saturating_sub(before[i]) as f64 / seconds;
    (seconds > 0.0).then(|| Transfer {
        read: per(0),
        write: per(1),
    })
}

pub(crate) struct Sampler {
    system: system::System,
    before: Option<(Instant, Totals)>,
}

impl Sampler {
    pub fn new() -> Self {
        Self {
            system: system::System::new(),
            before: None,
        }
    }

    /// Reads from the system, so not for the UI thread. Rates are missing the
    /// first time.
    pub fn sample(&mut self) -> Stats {
        let now = Instant::now();
        let mut stats = Stats {
            threads: self.system.threads(),
            memory: self.system.memory(),
            gpus: self.system.gpus(),
            ..Default::default()
        };
        let totals = Totals {
            disk: self.system.disk_bytes(),
            app: self.system.app_bytes(),
        };
        if let Some((then, before)) = self.before {
            let seconds = now.duration_since(then).as_secs_f64();
            stats.disk = rate(totals.disk, before.disk, seconds);
            stats.app_io = rate(totals.app, before.app, seconds);
        }
        // Some systems count rates themselves.
        stats.disk = self.system.disk_rate().or(stats.disk);
        self.before = Some((now, totals));
        stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_this_computer() {
        let mut sampler = Sampler::new();
        sampler.sample();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let stats = sampler.sample();
        if cfg!(any(windows, target_os = "linux")) {
            assert!(stats.threads.unwrap() >= 1);
            let memory = stats.memory.unwrap();
            assert!(memory.app > 1 << 20 && memory.app < memory.total);
            assert!(memory.available <= memory.total);
            assert!(stats.app_io.is_some());
        }
        for gpu in &stats.gpus {
            assert!(gpu.load.is_none_or(|load| (0.0..=1.0).contains(&load)));
        }
    }

    #[test]
    fn rates_are_per_second() {
        let rate = |now, before| rate(now, before, 2.0);
        let both = rate(Some([300, 50]), Some([100, 50])).unwrap();
        assert_eq!((both.read, both.write), (100.0, 0.0));
        // A counter that started over.
        assert_eq!(rate(Some([1, 1]), Some([5, 5])).unwrap().read, 0.0);
        assert_eq!(rate(None, Some([1, 1])), None);
    }
}
