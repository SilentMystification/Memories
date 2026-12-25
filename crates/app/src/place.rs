//! Where the library is: the catalog with groups, stars and keywords, and the
//! thumbnails. Usually in the folder that the system has for data of applications. If
//! it is somewhere else, a file in that folder says where.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

const NOTE: &str = "library.txt";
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
}
