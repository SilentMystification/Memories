//! Writes the date of photos into their files. Only after the user has confirmed it, and said
//! how many files change; see `CLAUDE.md`.

use crate::unfinished;
use memories_ingest::{dates, put_back, retimed, time_beside};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// What the files were before, in the folder of the library: one line for each change.
const OLD: &str = "old-dates.txt";
const LARGEST: u64 = 256 << 20;
/// One at a time writes the files and their list.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What was noted before a file was changed or made.
#[derive(Debug, PartialEq, Eq)]
enum Note {
    /// These bytes were at these places, before this time was written there.
    Jpeg(i64, Vec<(usize, Vec<u8>)>, PathBuf),
    /// This `.xmp` file was made, with this time in it.
    Beside(i64, PathBuf),
}

impl Note {
    fn line(&self) -> Option<String> {
        Some(match self {
            Self::Jpeg(time, old, path) => {
                let hex = |bytes: &[u8]| {
                    let digits = bytes.iter().map(|byte| format!("{byte:02x}"));
                    digits.collect::<String>()
                };
                let old = old.iter().map(|(at, was)| format!("{at}:{}", hex(was)));
                let old = old.collect::<Vec<_>>().join(",");
                format!("jpeg\t{time}\t{old}\t{}\n", unfinished::line(path)?)
            }
            Self::Beside(time, path) => {
                format!("xmp\t{time}\t\t{}\n", unfinished::line(path)?)
            }
        })
    }

    fn parse(line: &str) -> Option<Self> {
        let mut parts = line.splitn(4, '\t');
        let (kind, time) = (parts.next()?, parts.next()?.parse().ok()?);
        let (old, path) = (parts.next()?, unfinished::path(parts.next()?));
        if kind == "xmp" {
            return Some(Self::Beside(time, path));
        }
        let place = |place: &str| {
            let (at, hex) = place.split_once(':')?;
            let byte = |i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
            let was = (0..hex.len()).step_by(2).map(byte);
            Some((at.parse().ok()?, was.collect::<Option<_>>()?))
        };
        let old = old.split(',').map(place).collect::<Option<_>>()?;
        (kind == "jpeg").then_some(Self::Jpeg(time, old, path))
    }
}

fn notes(library: &Path) -> Vec<Note> {
    let mut text = String::new();
    let read =
        File::open(library.join(OLD)).and_then(|file| file.take(LARGEST).read_to_string(&mut text));
    if let Err(error) = read {
        if error.kind() != io::ErrorKind::NotFound {
            memories_log::warn!("the old dates cannot be read: {error}");
        }
    }
    text.lines().filter_map(Note::parse).collect()
}

/// On the disk before the file is changed, or it is not changed.
fn note(library: &Path, note: &Note) -> io::Result<()> {
    let line = note
        .line()
        .ok_or_else(|| io::Error::other("its name cannot be noted"))?;
    let mut list = OpenOptions::new()
        .append(true)
        .create(true)
        .open(library.join(OLD))?;
    list.write_all(line.as_bytes())?;
    list.sync_all()
}

/// How many JPEG files have old dates that can be put back, and how many `.xmp` files that
/// were made can be removed.
pub(crate) fn kept(library: &Path) -> [usize; 2] {
    let (mut jpeg, mut beside) = (std::collections::HashSet::new(), 0);
    for note in notes(library) {
        match note {
            Note::Jpeg(_, _, path) => {
                jpeg.insert(path);
            }
            Note::Beside(..) => beside += 1,
        }
    }
    [jpeg.len(), beside]
}

/// What became of putting back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimesRestored {
    /// JPEG files that have their old date again.
    pub restored: usize,
    /// `.xmp` files that are removed.
    pub removed: usize,
    /// Left as they are: changed since, or not there. They can be tried again.
    pub kept: usize,
}

impl TimesRestored {
    pub fn text(&self) -> String {
        format!(
            "Old dates put back. Files changed: {}. .xmp files removed: {}. Left as they are: {}.",
            self.restored, self.removed, self.kept
        )
    }
}

/// Only after the user has confirmed it. The latest change first.
/// Also gives the files that it was about.
pub(crate) fn restore(library: &Path) -> (TimesRestored, Vec<PathBuf>) {
    let _turn = turn();
    let mut out = TimesRestored::default();
    let mut left = Vec::new();
    let mut files = Vec::new();
    for note in notes(library).into_iter().rev() {
        memories_scheduler::alive();
        let (Note::Jpeg(_, _, path) | Note::Beside(_, path)) = &note;
        files.push(path.clone());
        match undo(&note) {
            Ok(Undone::Restored) => out.restored += 1,
            Ok(Undone::Removed) => out.removed += 1,
            Ok(Undone::Nothing) => {}
            Err(error) => {
                memories_log::warn!("an old date was not put back: {error}");
                out.kept += 1;
                left.push(note);
            }
        }
    }
    left.reverse();
    let text: String = left.iter().filter_map(Note::line).collect();
    let list = library.join(OLD);
    let saved = if text.is_empty() {
        fs::remove_file(&list)
    } else {
        let part = list.with_extension("part");
        fs::write(&part, text).and_then(|()| fs::rename(&part, &list))
    };
    if let Err(error) = saved {
        memories_log::warn!("the list of old dates was not saved: {error}");
    }
    (out, files)
}

enum Undone {
    Restored,
    Removed,
    /// It is as it was before already.
    Nothing,
}

fn undo(note: &Note) -> io::Result<Undone> {
    let changed = || io::Error::other("the file was changed since");
    match note {
        Note::Jpeg(time, old, path) => {
            let info = fs::symlink_metadata(path)?;
            if !info.is_file() || info.len() > MOST || info.permissions().readonly() {
                return Err(changed());
            }
            let mut bytes = Vec::new();
            File::open(path)?.take(MOST).read_to_end(&mut bytes)?;
            if dates(&bytes).as_ref() == Some(old) {
                return Ok(Undone::Nothing);
            }
            let new = put_back(&bytes, old, *time).ok_or_else(changed)?;
            replace(path, &new, info.permissions())?;
            Ok(Undone::Restored)
        }
        Note::Beside(time, path) => {
            let info = match fs::symlink_metadata(path) {
                // Its folder is there, so it was removed by somebody.
                Err(error)
                    if error.kind() == io::ErrorKind::NotFound
                        && path.parent().is_some_and(Path::is_dir) =>
                {
                    return Ok(Undone::Nothing)
                }
                info => info?,
            };
            // Only as long as nobody else has put something into it.
            let made = time_beside(*time).ok_or_else(changed)?;
            if !info.is_file()
                || info.len() != made.len() as u64
                || fs::read(path)? != made.as_bytes()
            {
                return Err(changed());
            }
            fs::remove_file(path)?;
            Ok(Undone::Removed)
        }
    }
}

/// No photo is larger. What is larger is not read into memory, and gets a file beside it.
const MOST: u64 = 512 << 20;

/// What became of the files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimesWritten {
    /// The date is in the file now.
    pub changed: usize,
    /// It is in a new `.xmp` file beside it.
    pub beside: usize,
    /// Neither: there was an `.xmp` file already, or writing failed.
    pub kept: usize,
}

impl TimesWritten {
    pub fn text(&self) -> String {
        format!(
            "Dates written. Files changed: {}. New .xmp files: {}. Not written: {}.",
            self.changed, self.beside, self.kept
        )
    }
}

enum Done {
    Changed,
    Beside,
}

pub(crate) fn write_all(library: &Path, files: &[(PathBuf, i64)]) -> TimesWritten {
    let _turn = turn();
    let mut out = TimesWritten::default();
    for (path, taken) in files {
        memories_scheduler::alive();
        match write(library, path, *taken) {
            Ok(Done::Changed) => out.changed += 1,
            Ok(Done::Beside) => out.beside += 1,
            Err(error) => {
                memories_log::warn!("a date was not written: {error}");
                out.kept += 1;
            }
        }
    }
    out
}

fn write(library: &Path, path: &Path, taken: i64) -> io::Result<Done> {
    let jpeg = path.extension().is_some_and(|extension| {
        ["jpg", "jpeg", "jpe", "jfif"]
            .iter()
            .any(|jpeg| extension.eq_ignore_ascii_case(jpeg))
    });
    let info = fs::symlink_metadata(path)?;
    if !info.is_file() {
        return Err(io::Error::other("it is no usual file"));
    }
    if jpeg && info.len() <= MOST && !info.permissions().readonly() {
        let mut bytes = Vec::new();
        File::open(path)?.take(MOST).read_to_end(&mut bytes)?;
        if let Some((new, old)) = retimed(&bytes, taken).zip(dates(&bytes)) {
            note(library, &Note::Jpeg(taken, old, path.to_owned()))?;
            replace(path, &new, info.permissions())?;
            return Ok(Done::Changed);
        }
    }
    let text = time_beside(taken).ok_or_else(|| io::Error::other("the year does not fit"))?;
    let beside = path.with_extension("xmp");
    if beside.symlink_metadata().is_ok() {
        return Err(io::Error::other("there is an .xmp file already"));
    }
    note(library, &Note::Beside(taken, beside.clone()))?;
    // Never over one that is there: another program may have put much into it.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(beside)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    Ok(Done::Beside)
}

/// The new contents are complete on the disk before they take the place of the old ones.
fn replace(path: &Path, bytes: &[u8], permissions: fs::Permissions) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".memories-new");
    let new = path.with_file_name(name);
    let mut file = OpenOptions::new().write(true).create_new(true).open(&new)?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.set_permissions(permissions))
        .and_then(|()| file.sync_all());
    drop(file);
    let done = written.and_then(|()| fs::rename(&new, path));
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
    fn other_files_get_a_new_file_beside_and_nothing_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("a.arw");
        fs::write(&raw, "raw").unwrap();
        let files = [(raw.clone(), 1_000_000_000)];
        let library = dir.path().join("library");
        fs::create_dir(&library).unwrap();
        assert_eq!(write_all(&library, &files).beside, 1);
        assert_eq!(kept(&library), [0, 1]);
        let beside = dir.path().join("a.xmp");
        assert!(fs::read_to_string(&beside).unwrap().contains("2001-09-09"));
        fs::write(&beside, "mine").unwrap();
        assert_eq!(write_all(&library, &files).kept, 1);
        // What somebody else has written is not removed.
        assert_eq!(restore(&library).0.kept, 1);
        assert_eq!(fs::read_to_string(&beside).unwrap(), "mine");
        assert_eq!(fs::read_to_string(&raw).unwrap(), "raw");
        fs::write(&beside, time_beside(1_000_000_000).unwrap()).unwrap();
        assert_eq!(restore(&library).0.removed, 1);
        assert!(!beside.exists() && kept(&library) == [0, 0]);
    }
}
