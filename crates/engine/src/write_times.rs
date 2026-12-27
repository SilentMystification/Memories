//! Writes the date of photos into their files. Only after the user has confirmed it, and said
//! how many files change; see `CLAUDE.md`.

use memories_ingest::{retimed, time_beside};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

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

pub(crate) fn write_all(files: &[(PathBuf, i64)]) -> TimesWritten {
    let mut out = TimesWritten::default();
    for (path, taken) in files {
        memories_scheduler::alive();
        match write(path, *taken) {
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

fn write(path: &Path, taken: i64) -> io::Result<Done> {
    let jpeg = path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg")
    });
    let info = fs::symlink_metadata(path)?;
    if !info.is_file() {
        return Err(io::Error::other("it is no usual file"));
    }
    if jpeg && info.len() <= MOST && !info.permissions().readonly() {
        let mut bytes = Vec::new();
        File::open(path)?.take(MOST).read_to_end(&mut bytes)?;
        if let Some(new) = retimed(&bytes, taken) {
            replace(path, &new, info.permissions())?;
            return Ok(Done::Changed);
        }
    }
    let text = time_beside(taken).ok_or_else(|| io::Error::other("the year does not fit"))?;
    // Never over one that is there: another program may have put much into it.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path.with_extension("xmp"))?;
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
        assert_eq!(write_all(&files).beside, 1);
        let beside = dir.path().join("a.xmp");
        assert!(fs::read_to_string(&beside).unwrap().contains("2001-09-09"));
        fs::write(&beside, "mine").unwrap();
        assert_eq!(write_all(&files).kept, 1);
        assert_eq!(fs::read_to_string(&beside).unwrap(), "mine");
        assert_eq!(fs::read_to_string(&raw).unwrap(), "raw");
    }
}
