//! Whether the library is still there. Its disk can leave while the program runs, and it can be
//! back before anybody looks. Then it is there, but files that were opened before lead nowhere,
//! and nothing could be saved. So one of its files is kept open, only to see whether it still
//! works.

use std::fs::File;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;

use crate::place;

/// Between two looks.
pub const INTERVAL: Duration = Duration::from_secs(3);

/// The disk of this folder, as the system numbers them. Such a number is not used again while
/// somebody has a file of the old one open.
#[cfg(unix)]
fn disk(about: &std::fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::dev(about)
}

/// There, an open file of a disk that has left cannot be read.
#[cfg(not(unix))]
fn disk(_: &std::fs::Metadata) -> u64 {
    0
}

/// Whether a file that was opened before is still on the disk that the folder is on now.
fn works(mut file: &File, folder: &Path) -> bool {
    let read = file.rewind().and_then(|()| file.read(&mut [0]));
    let disks = (file.metadata(), folder.metadata());
    match (read, disks) {
        (Ok(_), (Ok(file), Ok(folder))) => disk(&file) == disk(&folder),
        _ => false,
    }
}

/// Looks until it is dropped.
pub struct Watch {
    _stop: Sender<()>,
}

impl Watch {
    /// `there` is how it is now. `tell` hears of each change. That it is gone counts only if
    /// two looks say so, because a network can stop for a moment. One that left and came back in
    /// between is told as gone, and then as there.
    pub fn new(
        folder: PathBuf,
        mut there: bool,
        interval: Duration,
        tell: impl Fn(bool) + Send + 'static,
    ) -> Self {
        let (stop, stopped) = channel::<()>();
        let look = move || {
            let mut gone = 0;
            let open = |there: bool| {
                let file = there.then(|| File::open(folder.join(place::HOLDER)).ok());
                file.flatten()
            };
            let mut kept = open(there);
            while stopped.recv_timeout(interval) == Err(RecvTimeoutError::Timeout) {
                let broken = kept.as_ref().is_some_and(|file| !works(file, &folder));
                let seen = place::has_library(&folder) && !broken;
                gone = if seen { 0 } else { gone + 1 };
                let now = seen || there && gone < 2;
                if now != there {
                    there = now;
                    kept = open(there);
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
    fn a_file_of_another_disk_does_not_work() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, "text").unwrap();
        let open = File::open(&file).unwrap();
        assert!(works(&open, dir.path()) && works(&open, dir.path()));
        // Programs may replace it.
        fs::remove_file(&file).unwrap();
        #[cfg(unix)]
        assert!(works(&open, dir.path()));
        #[cfg(target_os = "linux")]
        assert!(!works(&open, Path::new("/proc")), "another disk");
        assert!(!works(&open, &dir.path().join("none")));
    }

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
