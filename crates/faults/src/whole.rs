//! Small files are written whole or not at all, also if the power fails meanwhile. Everything
//! that writes one uses this, and not `fs::write`: that one leaves half a file, or an empty one.

use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

/// Nobody else uses names with this end.
const NEW: &str = ".memories-new";

/// Files that are copied or replaced right now.
static BUSY: (Mutex<Vec<PathBuf>>, Condvar) = (Mutex::new(Vec::new()), Condvar::new());
/// A copy can hang, and only this one file is left out then.
const PATIENCE: Duration = Duration::from_secs(20);

/// Until it is dropped, no other task of ours copies or replaces this file. Otherwise a copy
/// would differ from its original, because a date was written into that meanwhile.
pub struct Alone(PathBuf);

pub fn alone(path: &Path) -> io::Result<Alone> {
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

/// Gives a file these contents, whatever it had before.
pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write(path, bytes, None, true)
}

/// The contents are complete on the disk before they have their name. Takes the place of a file
/// that is there only with `over`.
pub fn write(
    path: &Path,
    bytes: &[u8],
    permissions: Option<Permissions>,
    over: bool,
) -> io::Result<()> {
    let _alone = alone(path)?;
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(NEW);
    let new = path.with_file_name(name);
    // Left when the disk went away, or the program ended, while it was written.
    if new.symlink_metadata().is_ok_and(|info| info.is_file()) {
        patiently(|| fs::remove_file(&new))?;
    }
    let mut file = patiently(|| OpenOptions::new().write(true).create_new(true).open(&new))?;
    let written = file
        .write_all(bytes)
        .and_then(|()| permissions.map_or(Ok(()), |own| file.set_permissions(own)))
        .and_then(|()| file.sync_all());
    drop(file);
    let done = written.and_then(|()| match over {
        true => rename(&new, path),
        // Somebody may have made it just now.
        false => name_copy(&new, path),
    });
    if done.is_err() {
        // Made just now, by this.
        let _ = fs::remove_file(&new);
    }
    done
}

/// Gives a file that is complete on the disk its name, and replaces what has it. Afterwards
/// that is on the disk, too.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    patiently(|| fs::rename(from, to)).map(|()| sync_folder(to))
}

/// Windows refuses while somebody else has the file open, such as a virus scanner that looks at
/// each new one.
fn patiently<T>(run: impl Fn() -> io::Result<T>) -> io::Result<T> {
    for wait in [5, 20, 50, 100, 200] {
        match run() {
            Err(error) if is_held(&error) => std::thread::sleep(Duration::from_millis(wait)),
            result => return result,
        }
    }
    run()
}

fn is_held(error: &io::Error) -> bool {
    // The last two: it is used by another program, as a whole or in part.
    cfg!(windows)
        && (error.kind() == ErrorKind::PermissionDenied
            || matches!(error.raw_os_error(), Some(32 | 33)))
}

/// So that the name of this file survives a power failure. Not every system can do that, and
/// on Windows the disk keeps the order by itself.
pub fn sync_folder(file: &Path) {
    if let Some(Ok(folder)) = file.parent().map(File::open) {
        let _ = folder.sync_all();
    }
}

/// Gives a finished file its name. Never replaces another.
pub fn name_copy(part: &Path, target: &Path) -> io::Result<()> {
    match fs::hard_link(part, target) {
        Ok(()) => patiently(|| fs::remove_file(part)),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Err(error),
        // Memory cards cannot give a file two names.
        Err(_) if target.symlink_metadata().is_ok() => Err(ErrorKind::AlreadyExists.into()),
        Err(_) => patiently(|| fs::rename(part, target)),
    }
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
            assert_eq!(fs::read(&path).unwrap(), b"old");
            // Others are not in the way.
            write(&dir.path().join("b.jpg"), b"new", None, true).unwrap();
            drop(copying);
            writing.join().unwrap().unwrap();
        });
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }
}
