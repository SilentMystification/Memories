//! Whether the library is still there. Its disk can leave while the program runs.

use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;

use crate::place;

/// Between two looks.
pub const INTERVAL: Duration = Duration::from_secs(3);

/// Looks until it is dropped.
pub struct Watch {
    _stop: Sender<()>,
}

impl Watch {
    /// `there` is how it is now. `tell` hears of each change. That it is gone counts only if
    /// two looks say so, because a network can stop for a moment.
    pub fn new(
        folder: PathBuf,
        mut there: bool,
        interval: Duration,
        tell: impl Fn(bool) + Send + 'static,
    ) -> Self {
        let (stop, stopped) = channel::<()>();
        let look = move || {
            let mut gone = 0;
            while stopped.recv_timeout(interval) == Err(RecvTimeoutError::Timeout) {
                let seen = place::has_library(&folder);
                gone = if seen { 0 } else { gone + 1 };
                let now = seen || there && gone < 2;
                if now != there {
                    there = now;
                    tell(there);
                }
            }
        };
        // Never waited for: a network drive can take minutes to answer.
        let thread = std::thread::Builder::new().name("library watch".into());
        if let Err(error) = thread.spawn(look) {
            memories_log::warn!("nobody looks whether the library is there: {error}");
        }
        Self { _stop: stop }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_library_leaves_and_returns() {
        let folder = std::env::temp_dir().join(format!("memories-watch-{}", std::process::id()));
        let away = folder.with_extension("away");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("catalog.db"), "").unwrap();
        assert!(place::has_library(&folder), "the name of the catalog");
        let (send, told) = channel();
        let tell = move |there| send.send(there).unwrap();
        let watch = Watch::new(folder.clone(), true, Duration::from_millis(5), tell);
        for _ in 0..2 {
            fs::rename(&folder, &away).unwrap();
            assert_eq!(told.recv(), Ok(false));
            fs::rename(&away, &folder).unwrap();
            assert_eq!(told.recv(), Ok(true));
        }
        drop(watch);
        // It ends, and has nothing more to say.
        assert!(told.recv().is_err());
        fs::remove_dir_all(&folder).unwrap();
    }
}
