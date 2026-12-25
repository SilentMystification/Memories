//! Adds files and folders that the user has dropped onto the app or chosen.
//!
//! This is the only part of Memories that writes outside its own data directory,
//! and the only one that can remove a photo from where it was. It does so only if
//! the user has just asked for exactly that, and by these rules:
//!
//! - Nothing is ever replaced. A name that is taken gets a number.
//! - An original is removed only after its copy was read back and is the same, or
//!   if both names lead to the same file on the disk.
//! - Files that are not photos stay where they are, except the settings that other
//!   programs keep beside a photo under the same name.

use memories_ingest::is_photo;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// What to do with photos that the user adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bring {
    /// Show them where they are.
    Reference,
    /// Into the folder of the library.
    Copy,
    /// The same, and remove the originals.
    Move,
}

/// How copying or moving went.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Brought {
    /// Photos that are new in the folder.
    pub photos: usize,
    /// Photos that were there already.
    pub known: usize,
    /// Photos that could not be copied. Their originals are untouched.
    pub failed: usize,
    /// Files that are not photos, and stay where they are.
    pub others: usize,
    /// Why the first photo failed.
    pub error: Option<String>,
}

impl Brought {
    pub(crate) fn add(&mut self, other: Self) {
        self.photos += other.photos;
        self.known += other.known;
        self.failed += other.failed;
        self.others += other.others;
        self.error = self.error.take().or(other.error);
    }
}

/// Files of one shot, which keep a common name: a photo, its RAW file, and
/// settings of other programs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shot {
    files: Vec<PathBuf>,
    /// Where they go.
    directory: PathBuf,
    /// Common beginning of the names.
    stem: String,
}

impl Shot {
    pub fn photos(&self) -> usize {
        let names = self.files.iter().filter_map(|file| name(file));
        names.filter(|name| is_photo(name)).count()
    }
}

/// Settings that other programs keep beside a photo.
const COMPANIONS: [&str; 3] = ["xmp", "aae", "thm"];

fn name(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// Splits what was added into folders and the single photos of others.
pub(crate) fn sort(paths: &[PathBuf]) -> (Vec<PathBuf>, BTreeMap<PathBuf, Vec<String>>) {
    let mut folders = Vec::new();
    let mut files: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    for path in paths {
        if path.is_dir() {
            folders.push(path.clone());
        } else if let (Some(parent), Some(name)) = (path.parent(), name(path)) {
            if is_photo(name) && path.is_file() {
                files.entry(parent.into()).or_default().push(name.into());
            }
        }
    }
    (folders, files)
}

/// Lists what has to be copied into `into`. Folders keep their names and
/// everything inside them its place.
pub(crate) fn plan(
    paths: &[PathBuf],
    into: &Path,
    cancelled: &dyn Fn() -> bool,
) -> (Vec<Shot>, Brought) {
    let mut out = Vec::new();
    let mut result = Brought::default();
    let target = into.canonicalize().ok();
    let mut pending: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut single: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for path in paths {
        if path.is_dir() {
            let below = path.file_name().map_or(into.into(), |name| into.join(name));
            pending.push((path.clone(), below));
        } else if let Some(parent) = path.parent() {
            single.entry(parent.into()).or_default().push(path.clone());
        }
    }
    let mut take = |files: Vec<PathBuf>, directory: &Path, result: &mut Brought| {
        let mut shots: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
        let mut companions = Vec::new();
        for file in files {
            let Some(name) = name(&file) else {
                result.others += 1;
                continue;
            };
            let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
            // What a link leads to is not in this folder.
            let link = file.symlink_metadata().is_ok_and(|info| info.is_symlink());
            if is_photo(name) && !link {
                let files = shots.entry(stem(name).to_lowercase()).or_default();
                files.push(file);
            } else if extension.is_some_and(|e| COMPANIONS.contains(&&*e)) && !link {
                companions.push(file);
            } else if !name.starts_with('.') {
                result.others += 1;
            }
        }
        for file in companions {
            // "a.xmp" or "a.jpg.xmp"
            let own = stem(name(&file).unwrap_or_default()).to_lowercase();
            let key = [own.as_str(), stem(&own)].map(str::to_owned);
            match key.iter().find(|key| shots.contains_key(*key)) {
                Some(key) => shots.entry(key.clone()).or_default().push(file),
                None => result.others += 1,
            }
        }
        for files in shots.into_values() {
            let first = files.first().and_then(|file| name(file));
            out.push(Shot {
                stem: stem(first.unwrap_or_default()).to_owned(),
                directory: directory.to_owned(),
                files,
            });
        }
    };
    for (_, files) in single {
        let inside = files[0].parent().and_then(|p| p.canonicalize().ok());
        if target.is_some() && inside.is_some_and(|p| p.starts_with(target.as_ref().unwrap())) {
            result.known += files.len();
            continue;
        }
        take(files, into, &mut result);
    }
    while let Some((from, to)) = pending.pop() {
        if cancelled() {
            break;
        }
        let real = from.canonicalize().ok();
        // Already in the library, also if a folder around it was dropped.
        if target.is_some() && real.is_some_and(|p| p.starts_with(target.as_ref().unwrap())) {
            let names = fs::read_dir(&from).into_iter().flatten().flatten();
            let names = names.filter_map(|entry| entry.file_name().into_string().ok());
            result.known += names.filter(|name| is_photo(name)).count();
            continue;
        }
        let entries = match fs::read_dir(&from) {
            Ok(entries) => entries,
            Err(error) => {
                result.failed += 1;
                let text = format!("{}: {error}", from.display());
                result.error.get_or_insert(text);
                continue;
            }
        };
        let mut files = Vec::new();
        for entry in entries.flatten() {
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            match entry.file_type() {
                Ok(kind) if kind.is_dir() && !hidden => {
                    pending.push((entry.path(), to.join(entry.file_name())));
                }
                Ok(kind) if !kind.is_dir() => files.push(entry.path()),
                _ => {}
            }
        }
        take(files, &to, &mut result);
    }
    (out, result)
}

/// Copies or moves the files of one shot.
pub(crate) fn bring(shot: &Shot, remove: bool) -> Brought {
    let mut out = Brought::default();
    match bring_files(shot, remove) {
        Ok(true) => out.photos = shot.photos(),
        Ok(false) => out.known = shot.photos(),
        Err(error) => {
            out.failed = shot.photos();
            let file = shot.files.first().map(|file| file.display().to_string());
            out.error = Some(format!("{}: {error}", file.unwrap_or_default()));
        }
    }
    out
}

/// Returns whether anything is new.
fn bring_files(shot: &Shot, remove: bool) -> io::Result<bool> {
    fs::create_dir_all(&shot.directory)?;
    let (mut number, mut new) = (1, false);
    'free: loop {
        let mut targets = Vec::new();
        for file in &shot.files {
            let end = name(file).and_then(|name| name.get(shot.stem.len()..));
            let end = end.ok_or(ErrorKind::InvalidInput)?;
            let name = match number {
                1 => format!("{}{end}", shot.stem),
                n => format!("{} ({n}){end}", shot.stem),
            };
            let target = shot.directory.join(name);
            let there = match target.symlink_metadata() {
                Ok(info) if info.is_file() && same(file, &target)? => true,
                Err(error) if error.kind() == ErrorKind::NotFound => false,
                Err(error) => return Err(error),
                // Something else has this name. Try the next number for all.
                Ok(_) => {
                    number += 1;
                    continue 'free;
                }
            };
            targets.push((file, target, there));
        }
        // Another worker can take a name meanwhile. Then all of them are looked at
        // again. Those that were copied already are recognized.
        let mut lost = false;
        for (file, target, _) in targets.iter().filter(|(_, _, there)| !there) {
            match place(file, target, remove) {
                Ok(()) => new = true,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => lost = true,
                Err(error) => return Err(error),
            }
        }
        if !lost {
            break;
        }
    }
    if remove {
        // So that a power failure cannot take the new names after the old ones
        // are gone. Not every system can do that for a directory.
        if let Ok(directory) = File::open(&shot.directory) {
            let _ = directory.sync_all();
        }
        for file in &shot.files {
            fs::remove_file(file)?;
        }
    }
    Ok(new)
}

/// Gives the file a second name, or makes a copy. Never replaces anything.
fn place(file: &Path, target: &Path, linked: bool) -> io::Result<()> {
    // On the same drive, moving is only a change of names.
    if linked {
        match fs::hard_link(file, target) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => return Err(error),
            Err(_) => {}
        }
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Relaxed);
    // Hidden, and without the ending of a photo, so that no scan takes it for one
    // while it is incomplete.
    let part = format!(".memories-{}-{number}.part", std::process::id());
    let part = target.with_file_name(part);
    let result = copy(file, &part, linked).and_then(|()| name_copy(&part, target));
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

fn copy(file: &Path, part: &Path, check: bool) -> io::Result<()> {
    // The system knows faster ways than reading and writing.
    fs::copy(file, part)?;
    let info = fs::metadata(file)?;
    let copy = File::options().read(true).write(true).open(part);
    // A copy of a protected file is protected, too.
    let copy = copy.or_else(|_| {
        let mut rights = fs::metadata(part)?.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        rights.set_readonly(false);
        fs::set_permissions(part, rights)?;
        File::options().read(true).write(true).open(part)
    })?;
    if let Ok(time) = info.modified() {
        // Photos without a date of their own are sorted by this one.
        copy.set_modified(time)?;
    }
    copy.sync_all()?;
    drop(copy);
    let complete = if check {
        same(file, part)?
    } else {
        fs::metadata(part)?.len() == info.len()
    };
    if !complete {
        return Err(io::Error::other("the copy is not the same as the original"));
    }
    Ok(())
}

fn name_copy(part: &Path, target: &Path) -> io::Result<()> {
    match fs::hard_link(part, target) {
        Ok(()) => fs::remove_file(part),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Err(error),
        // Memory cards cannot give a file two names.
        Err(_) if target.symlink_metadata().is_ok() => Err(ErrorKind::AlreadyExists.into()),
        Err(_) => fs::rename(part, target),
    }
}

/// Whether both files have the same contents.
fn same(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut left, mut right) = (vec![0; 1 << 18], vec![0; 1 << 18]);
    loop {
        let count = a.read(&mut left)?;
        if count == 0 {
            return Ok(b.read(&mut right)? == 0);
        }
        match b.read_exact(&mut right[..count]) {
            Ok(()) if left[..count] == right[..count] => {}
            Ok(()) => return Ok(false),
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(false),
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// Relative paths and contents of all files.
    fn tree(root: &Path) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut pending = vec![root.to_owned()];
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(directory).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    let name = path.strip_prefix(root).unwrap().to_str().unwrap();
                    let text = fs::read_to_string(&path).unwrap();
                    out.push((name.replace('\\', "/"), text));
                }
            }
        }
        out.sort();
        out
    }

    fn files(list: &[(&str, &str)]) -> Vec<(String, String)> {
        let list = list.iter().map(|(a, b)| (a.to_string(), b.to_string()));
        list.collect()
    }

    fn run(paths: &[PathBuf], into: &Path, remove: bool) -> Brought {
        let (shots, mut result) = plan(paths, into, &|| false);
        shots
            .iter()
            .for_each(|shot| result.add(bring(shot, remove)));
        result
    }

    #[test]
    fn copies_a_folder_and_leaves_it_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (from, into) = (dir.path().join("Trip"), dir.path().join("Library"));
        write(&from.join("a.JPG"), "a");
        write(&from.join("day/b.jpg"), "b");
        write(&from.join("day/b.ARW"), "raw");
        write(&from.join("day/b.xmp"), "stars");
        write(&from.join("notes.txt"), "text");
        write(&from.join("lonely.xmp"), "?");
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let file = File::options().write(true).open(from.join("a.JPG"));
        file.unwrap().set_modified(old).unwrap();
        let before = tree(&from);

        let result = run(std::slice::from_ref(&from), &into, false);
        assert_eq!((result.photos, result.others, result.failed), (3, 2, 0));
        let copied = files(&[
            ("Trip/a.JPG", "a"),
            ("Trip/day/b.ARW", "raw"),
            ("Trip/day/b.jpg", "b"),
            ("Trip/day/b.xmp", "stars"),
        ]);
        assert_eq!(tree(&into), copied);
        assert_eq!(tree(&from), before);
        let copy = fs::metadata(into.join("Trip/a.JPG")).unwrap();
        assert_eq!(copy.modified().unwrap(), old);

        // A second time there is nothing to do.
        let result = run(&[from], &into, false);
        assert_eq!((result.photos, result.known), (0, 3));
        assert_eq!(tree(&into), copied);
    }

    #[test]
    fn moves_only_photos_and_what_belongs_to_them() {
        let dir = tempfile::tempdir().unwrap();
        let (from, into) = (dir.path().join("Trip"), dir.path().join("Library"));
        write(&from.join("a.jpg"), "a");
        write(&from.join("a.jpg.xmp"), "stars");
        write(&from.join("film.mp4"), "film");
        write(&from.join(".hidden"), "x");
        let result = run(std::slice::from_ref(&from), &into, true);
        assert_eq!((result.photos, result.others), (1, 1));
        let moved = [("Trip/a.jpg", "a"), ("Trip/a.jpg.xmp", "stars")];
        assert_eq!(tree(&into), files(&moved));
        assert_eq!(
            tree(&from),
            files(&[(".hidden", "x"), ("film.mp4", "film")])
        );
    }

    #[test]
    fn never_replaces_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let into = dir.path().join("Library");
        write(&into.join("a.jpg"), "old");
        write(&into.join("a (2).jpg"), "older");
        let from = dir.path().join("a.jpg");
        write(&from, "new");
        write(&dir.path().join("a.arw"), "raw");
        let both = [from.clone(), dir.path().join("a.arw")];
        let result = run(&both, &into, true);
        assert_eq!((result.photos, result.failed), (2, 0));
        let all = [
            // The files of one shot keep a common name.
            ("a (2).jpg", "older"),
            ("a (3).arw", "raw"),
            ("a (3).jpg", "new"),
            ("a.jpg", "old"),
        ];
        assert_eq!(tree(&into), files(&all));
        assert!(!from.exists());
        // The same picture under the same name is not kept twice.
        write(&from, "old");
        let result = run(std::slice::from_ref(&from), &into, true);
        assert_eq!((result.photos, result.known), (0, 1));
        assert_eq!(tree(&into), files(&all));
        assert!(!from.exists());
    }

    #[test]
    fn what_is_in_the_library_stays_there() {
        let dir = tempfile::tempdir().unwrap();
        let into = dir.path().join("Library");
        write(&into.join("in/a.jpg"), "a");
        write(&dir.path().join("b.jpg"), "b");
        for path in [into.clone(), into.join("in"), into.join("in/a.jpg")] {
            run(&[path], &into, true);
            assert_eq!(tree(&into), files(&[("in/a.jpg", "a")]));
        }
        // The folder around it contains the library itself.
        let result = run(&[dir.path().to_owned()], &into, true);
        assert_eq!((result.photos, result.failed), (1, 0));
        assert!(into.join("in/a.jpg").exists());
    }

    #[test]
    fn an_original_stays_if_its_copy_fails() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("a.jpg");
        write(&from, "a");
        // A file is where the folder should be.
        let into = dir.path().join("Library");
        write(&into, "in the way");
        let result = run(std::slice::from_ref(&from), &into, true);
        assert_eq!((result.photos, result.failed), (0, 1));
        assert!(result.error.unwrap().contains("a.jpg"));
        assert_eq!(fs::read_to_string(from).unwrap(), "a");
    }

    #[test]
    fn copies_across_drives_are_checked_and_complete() {
        // As if a second name was not possible.
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a.jpg"), dir.path().join("b.jpg"));
        write(&from, &"photo".repeat(200_000));
        let part = dir.path().join("part");
        copy(&from, &part, true).unwrap();
        name_copy(&part, &to).unwrap();
        assert!(same(&from, &to).unwrap() && !part.exists());
        copy(&from, &part, true).unwrap();
        let error = name_copy(&part, &to).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        write(&part, &"phote".repeat(200_000));
        assert!(!same(&from, &part).unwrap());
    }

    #[test]
    #[cfg(unix)]
    fn links_are_not_taken_for_photos() {
        let dir = tempfile::tempdir().unwrap();
        let (from, into) = (dir.path().join("Trip"), dir.path().join("Library"));
        write(&into.join("Trip/a.jpg"), "a");
        fs::create_dir_all(&from).unwrap();
        std::os::unix::fs::symlink(into.join("Trip/a.jpg"), from.join("a.jpg")).unwrap();
        let result = run(std::slice::from_ref(&from), &into, true);
        assert_eq!((result.photos, result.others), (0, 1));
        // The other way around: the original must not be removed because a link
        // to it has the same contents.
        let original = dir.path().join("b.jpg");
        write(&original, "b");
        std::os::unix::fs::symlink(&original, into.join("b.jpg")).unwrap();
        run(std::slice::from_ref(&original), &into, true);
        assert_eq!(fs::read_to_string(into.join("b (2).jpg")).unwrap(), "b");
    }
}
