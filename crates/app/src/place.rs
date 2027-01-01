//! Where the library is: the catalog with groups, stars and keywords, and the
//! thumbnails. Usually in the folder that the system has for data of applications. If
//! it is somewhere else, a file in that folder says where.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

const NOTE: &str = "library.txt";
/// The libraries that were opened, the latest first, one in each line.
const RECENT: &str = "recent-libraries.txt";
const RECENT_KEPT: usize = 6;
/// A folder with this file holds a library.
const CATALOG: &str = "catalog.db";
const THUMBS: &str = "thumbs";
/// The name of a folder that is made for it among other things.
const NAME: &str = "Memories Library";

#[derive(Debug, PartialEq, Eq)]
pub enum Place {
    /// Opens it, or begins a new one.
    Open(PathBuf),
    /// There was one, and it is gone. Its disk may not be connected.
    Missing(PathBuf),
}

pub fn has_library(folder: &Path) -> bool {
    folder.join(CATALOG).is_file()
}

/// Held for as long as this program has the library open.
const IN_USE: &str = "in-use.lock";
/// Says which computer has it open.
pub const HOLDER: &str = "in-use.txt";
/// How often that is written again, and after which time without it the computer is
/// taken to be gone, such as after a crash.
const REFRESH: Duration = Duration::from_secs(30);
const STALE: Duration = Duration::from_secs(180);

/// Takes the library for this program, so that no second one writes to it. Two things
/// keep it: a lock of the system on a file, which ends with the program however it ends,
/// and a note with the name of the computer, for folders that several computers share and
/// where such locks cannot be relied on.
pub fn claim(folder: &Path) -> Result<Held, InUse> {
    claim_as(folder, &this_computer())
}

fn claim_as(folder: &Path, computer: &str) -> Result<Held, InUse> {
    let _ = fs::create_dir_all(folder);
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join(IN_USE));
    // A folder that cannot be written to fails in a clearer way later.
    let file = file.ok();
    let locked = match file.as_ref().map(File::try_lock) {
        Some(Err(TryLockError::WouldBlock)) => return Err(InUse),
        Some(Ok(())) => true,
        // Some network drives cannot lock.
        Some(Err(TryLockError::Error(_))) | None => false,
    };
    let note = folder.join(HOLDER);
    let holder = match locked {
        // On this computer the lock says it all.
        true => computer.to_owned(),
        false => format!("{computer} {}", std::process::id()),
    };
    if let Ok(other) = fs::read_to_string(&note) {
        let theirs = other.trim();
        let ours = theirs == computer || theirs.starts_with(&format!("{computer} "));
        let same = theirs == holder || locked && ours;
        let age = fs::metadata(&note).and_then(|m| m.modified());
        // A time ahead of ours is as fresh as can be: clocks of computers differ.
        let fresh = age.is_ok_and(|at| at.elapsed().map_or(true, |age| age < STALE));
        if !same && fresh {
            return Err(InUse);
        }
    }
    Ok(Held::new(file, note, holder))
}

fn this_computer() -> String {
    let name = ["COMPUTERNAME", "HOSTNAME"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok());
    // Without a name, only the lock can tell.
    name.unwrap_or_else(|| "this computer".into())
}

/// Keeps a library for this program until it is dropped.
pub struct Held {
    /// Closed last, which ends the lock.
    _file: Option<File>,
    note: PathBuf,
    /// Ends the thread that keeps the note fresh.
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Held {
    fn new(file: Option<File>, note: PathBuf, holder: String) -> Self {
        let _ = fs::write(&note, &holder);
        let (stop, stopped) = channel::<()>();
        let written = note.clone();
        // It sleeps nearly all the time, and writes from here so that the window never
        // waits for a slow drive.
        let thread = std::thread::Builder::new().name("library note".into());
        let thread = thread.spawn(move || {
            while stopped.recv_timeout(REFRESH) == Err(RecvTimeoutError::Timeout) {
                let _ = fs::write(&written, &holder);
            }
        });
        Self {
            _file: file,
            note,
            stop: Some(stop),
            thread: thread.ok(),
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = fs::remove_file(&self.note);
    }
}

/// Another program has the library open.
#[derive(Debug, PartialEq, Eq)]
pub struct InUse;

/// `usual` is the folder of the system.
pub fn find(usual: &Path) -> Place {
    let note = fs::read_to_string(usual.join(NOTE)).unwrap_or_default();
    let noted = PathBuf::from(note.trim());
    match () {
        _ if noted.as_os_str().is_empty() => Place::Open(usual.to_owned()),
        _ if has_library(&noted) => Place::Open(noted),
        _ => Place::Missing(noted),
    }
}

/// Finds it there the next time. Written beside and renamed, so that it is never half
/// written.
pub fn remember(usual: &Path, folder: &Path) -> io::Result<()> {
    let text = folder.to_str().ok_or(io::ErrorKind::InvalidFilename)?;
    fs::create_dir_all(usual)?;
    let new = usual.join("library.new");
    fs::write(&new, text)?;
    fs::rename(new, usual.join(NOTE))
}

/// The libraries that were opened lately and are still there.
pub fn recent(usual: &Path) -> Vec<PathBuf> {
    let all = fs::read_to_string(usual.join(RECENT)).unwrap_or_default();
    let all = all.lines().take(RECENT_KEPT).map(PathBuf::from);
    all.filter(|folder| has_library(folder)).collect()
}

/// Puts a library first among the recent ones.
pub fn note_recent(usual: &Path, folder: &Path) -> io::Result<()> {
    let text = folder.to_str().ok_or(io::ErrorKind::InvalidFilename)?;
    let old = fs::read_to_string(usual.join(RECENT)).unwrap_or_default();
    let others = old.lines().filter(|line| *line != text);
    let all: Vec<&str> = std::iter::once(text).chain(others).collect();
    let all = all[..all.len().min(RECENT_KEPT)].join("\n");
    fs::create_dir_all(usual)?;
    let new = usual.join("recent-libraries.new");
    fs::write(&new, all)?;
    fs::rename(new, usual.join(RECENT))
}

/// The folder for the library after the user has picked one: the same if it holds one
/// or is empty, and otherwise one of its own inside. Never among the user's photos.
pub fn choose(picked: &Path, photos: &[PathBuf]) -> Result<PathBuf, String> {
    let own = picked.join(NAME);
    if let Some(found) = [picked, &own]
        .into_iter()
        .find(|folder| has_library(folder))
    {
        return Ok(found.to_owned());
    }
    if photos.iter().any(|folder| picked.starts_with(folder)) {
        return Err("This folder belongs to your photos. Please choose another one".into());
    }
    let empty = fs::read_dir(picked).map_err(|error| format!("Cannot open it: {error}"))?;
    let mut empty = empty.peekable();
    Ok(if empty.peek().is_none() {
        picked.to_owned()
    } else {
        own
    })
}

/// Copies a library that is not open. `progress` gets the share that is done. The
/// catalog comes last, so a copy that was interrupted is never taken for a library. The
/// old one stays as it is.
pub fn copy(from: &Path, to: &Path, progress: &mut dyn FnMut(f64)) -> io::Result<()> {
    let mut files = Vec::new();
    list(from, Path::new(THUMBS), &mut files)?;
    for name in ["catalog.db-wal", CATALOG] {
        if from.join(name).is_file() {
            files.push(name.into());
        }
    }
    let size = |file: &PathBuf| Ok::<_, io::Error>(from.join(file).metadata()?.len());
    let all = files.iter().map(size).sum::<io::Result<u64>>()?;
    let mut done = 0;
    for file in &files {
        let (old, new) = (from.join(file), to.join(file));
        if let Some(folder) = new.parent() {
            fs::create_dir_all(folder)?;
        }
        let part = new.with_extension("part");
        let copied = fs::copy(&old, &part)?;
        File::options().write(true).open(&part)?.sync_all()?;
        if copied != old.metadata()?.len() {
            return Err(io::Error::other("a file changed while it was copied"));
        }
        fs::rename(part, new)?;
        done += copied;
        progress(done as f64 / all.max(1) as f64);
    }
    Ok(())
}

/// Files below a folder, relative to `root`.
fn list(root: &Path, folder: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    let entries = match fs::read_dir(root.join(folder)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        let path = folder.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            list(root, &path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(folder: &Path) {
        fs::create_dir_all(folder.join("thumbs/large")).unwrap();
        fs::write(folder.join(CATALOG), b"catalog").unwrap();
        fs::write(folder.join("thumbs/index"), b"index").unwrap();
        fs::write(folder.join("thumbs/large/1"), vec![7; 100_000]).unwrap();
        fs::write(folder.join("log.txt"), b"not copied").unwrap();
    }

    #[test]
    fn libraries_that_were_opened_are_remembered_the_latest_first() {
        let dir = tempfile::tempdir().unwrap();
        let usual = dir.path().join("usual");
        let folders = ["a", "b", "c"].map(|name| dir.path().join(name));
        for folder in &folders {
            std::fs::create_dir(folder).unwrap();
            std::fs::write(folder.join(CATALOG), "").unwrap();
            note_recent(&usual, folder).unwrap();
        }
        note_recent(&usual, &folders[0]).unwrap();
        let expected = [&folders[0], &folders[2], &folders[1]].map(Clone::clone);
        assert_eq!(recent(&usual), expected);
        // One that is gone is not offered.
        std::fs::remove_file(folders[2].join(CATALOG)).unwrap();
        assert_eq!(recent(&usual).len(), 2);
    }

    #[test]
    fn a_library_is_found_again_or_missed() {
        let dir = tempfile::tempdir().unwrap();
        let (usual, other) = (dir.path().join("usual"), dir.path().join("Größe 1"));
        assert_eq!(find(&usual), Place::Open(usual.clone()), "a new user");
        library(&other);
        remember(&usual, &other).unwrap();
        assert_eq!(find(&usual), Place::Open(other.clone()));
        fs::rename(&other, dir.path().join("moved")).unwrap();
        assert_eq!(find(&usual), Place::Missing(other));
        assert!(!usual.join(CATALOG).exists(), "nothing is made meanwhile");
    }

    #[test]
    fn the_chosen_folder_is_kept_clean() {
        let dir = tempfile::tempdir().unwrap();
        let make = |name: &str| {
            let path = dir.path().join(name);
            fs::create_dir_all(&path).unwrap();
            path
        };
        let (empty, full, photos) = (make("empty"), make("full"), make("photos/2024"));
        fs::write(full.join("letter.txt"), b"").unwrap();
        let mine = [dir.path().join("photos")];
        assert_eq!(choose(&empty, &mine), Ok(empty.clone()));
        assert_eq!(choose(&full, &mine), Ok(full.join(NAME)));
        assert!(choose(&photos, &mine).is_err());
        assert!(choose(&dir.path().join("none"), &mine).is_err());
        // One that is there already is used, also in the folder around it.
        library(&full.join(NAME));
        assert_eq!(choose(&full, &mine), Ok(full.join(NAME)));
        assert_eq!(choose(&full.join(NAME), &mine), Ok(full.join(NAME)));
    }

    #[test]
    fn copies_are_complete_and_leave_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        library(&from);
        let mut shares = Vec::new();
        copy(&from, &to, &mut |share| shares.push(share)).unwrap();
        assert!(shares.is_sorted() && shares.last() == Some(&1.0));
        for file in [CATALOG, "thumbs/index", "thumbs/large/1"] {
            let read = |root: &Path| fs::read(root.join(file)).unwrap();
            assert_eq!(read(&from), read(&to));
        }
        assert!(!to.join("log.txt").exists());
        // Without a readable part of it, there is no library in the end.
        let broken = dir.path().join("broken");
        fs::create_dir_all(&broken).unwrap();
        fs::write(broken.join("thumbs"), b"a file where a folder should be").unwrap();
        assert!(copy(&from, &broken, &mut |_| ()).is_err());
        assert!(!has_library(&broken));
    }

    #[test]
    fn a_library_is_taken_by_one_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("library");
        let first = claim(&folder).unwrap();
        assert!(claim(&folder).is_err());
        drop(first);
        assert!(!folder.join(HOLDER).exists());
        assert!(claim(&folder).is_ok());
    }

    #[test]
    fn another_computer_keeps_a_shared_library_while_its_note_is_fresh() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_owned();
        // As if the lock of the other computer could not be seen from here.
        fs::write(folder.join(HOLDER), "Elsewhere").unwrap();
        assert!(claim_as(&folder, "Here").is_err());
        // Long ago: it has crashed, or the note was copied along.
        let note = File::options()
            .write(true)
            .open(folder.join(HOLDER))
            .unwrap();
        note.set_modified(std::time::SystemTime::now() - 2 * STALE)
            .unwrap();
        drop(note);
        assert!(claim_as(&folder, "Here").is_ok());
        // Left by this computer, the lock decides.
        fs::write(folder.join(HOLDER), "Here").unwrap();
        assert!(claim_as(&folder, "Here").is_ok());
    }
}
