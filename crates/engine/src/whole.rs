//! Writes small files beside the photos of the user, or not at all: never half of one. Only
//! after the user has confirmed it; see `CLAUDE.md`.

use crate::bring::name_copy;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Nobody else uses names with this end.
const NEW: &str = ".memories-new";

/// One at a time writes such files and the lists of what they were.
pub(crate) fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Files that are copied or replaced right now.
static BUSY: (Mutex<Vec<PathBuf>>, Condvar) = (Mutex::new(Vec::new()), Condvar::new());
/// A copy can hang, and only this one file is left out then.
const PATIENCE: Duration = Duration::from_secs(20);

/// Until it is dropped, no other task of ours copies or replaces this file. Otherwise a copy
/// would differ from its original, because a date was written into that meanwhile.
pub(crate) struct Alone(PathBuf);

pub(crate) fn alone(path: &Path) -> io::Result<Alone> {
    let busy = BUSY.0.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut busy, _) = BUSY
        .1
        .wait_timeout_while(busy, PATIENCE, |busy| busy.iter().any(|own| own == path))
        .unwrap_or_else(PoisonError::into_inner);
    if busy.iter().any(|own| own == path) {
        return Err(io::Error::new(ErrorKind::TimedOut, "the file is in use"));
    }
    busy.push(path.to_owned());
    Ok(Alone(path.to_owned()))
}

impl Drop for Alone {
    fn drop(&mut self) {
        let mut busy = BUSY.0.lock().unwrap_or_else(PoisonError::into_inner);
        busy.retain(|own| *own != self.0);
        BUSY.1.notify_all();
    }
}

/// The contents are complete on the disk before they have their name. Takes the place of a file
/// that is there only with `over`.
pub(crate) fn write(
    path: &Path,
    bytes: &[u8],
    permissions: Option<Permissions>,
    over: bool,
) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(NEW);
    let new = path.with_file_name(name);
    // Left when the disk went away, or the program ended, while it was written.
    if new.symlink_metadata().is_ok_and(|info| info.is_file()) {
        fs::remove_file(&new)?;
    }
    let mut file = OpenOptions::new().write(true).create_new(true).open(&new)?;
    let written = file
        .write_all(bytes)
        .and_then(|()| permissions.map_or(Ok(()), |own| file.set_permissions(own)))
        .and_then(|()| file.sync_all());
    drop(file);
    let name = || match over {
        true => fs::rename(&new, path),
        // Somebody may have made it just now.
        false => name_copy(&new, path),
    };
    let done = written.and_then(|()| alone(path)).and_then(|_alone| name());
    if done.is_err() {
        // Made just now, by this.
        let _ = fs::remove_file(&new);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_interruption_left_does_not_stop_the_next_attempt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.xmp");
        let left = dir.path().join("a.xmp.memories-new");
        fs::write(&left, "ha").unwrap();
        write(&path, b"whole", None, false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"whole");
        assert!(write(&path, b"other", None, false).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"whole");
        write(&path, b"other", None, true).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"other");
        assert!(!left.exists());
    }

    #[test]
    fn a_file_is_not_replaced_while_it_is_copied() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jpg");
        fs::write(&path, "old").unwrap();
        let copying = alone(&path).unwrap();
        std::thread::scope(|scope| {
            let writing = scope.spawn(|| write(&path, b"new", None, true));
            // Its contents are ready, so that only the name is left.
            let new = dir.path().join("a.jpg.memories-new");
            for _ in 0..1000 {
                if new.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(fs::read(&path).unwrap(), b"old");
            // Others are not in the way.
            write(&dir.path().join("b.jpg"), b"new", None, true).unwrap();
            drop(copying);
            writing.join().unwrap().unwrap();
        });
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }
}
