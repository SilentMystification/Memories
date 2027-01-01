//! Finds folders again whose drive was away, or that were moved: by looking whether they are
//! back, and by searching where else their files are. Only looks at names and sizes, and never
//! changes a file.

use crate::volumes::Volume;
use memories_catalog::{FileRecord, Folder};
use memories_core::FolderId;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// What was seen of the folders that are away.
pub(crate) type Seen = HashMap<FolderId, Place>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    /// Its path leads somewhere.
    exists: bool,
    /// Where its drive is.
    drive: Option<PathBuf>,
    /// Files of it can be seen. Systems show the place of a drive before that.
    pub ready: bool,
}

impl Place {
    pub fn is_reachable(&self) -> bool {
        self.exists || self.drive.is_some()
    }
}

/// How the search for a missing original went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Search {
    /// The folder is where it was.
    Back,
    /// So many folders were found at other places.
    Moved(usize),
    /// The folder, and where it was.
    Nowhere(FolderId, PathBuf),
}

/// Folders and files that are looked at to find a moved folder.
const MOST_ENTRIES: usize = 20_000;
/// Steps down from a drive, and from the place where the folder was.
const DEEPEST: usize = 3;
/// Files that are compared.
const SAMPLE: usize = 24;

/// `files` are those that are known of a folder.
pub(crate) fn look(
    volumes: &[Volume],
    folders: &[Folder],
    files: impl Fn(FolderId) -> Vec<FileRecord>,
) -> Seen {
    let look = |folder: &Folder| {
        let known = folder.volume.as_ref();
        let same = |volume: &&Volume| volume.id.as_ref() == known.map(|known| &known.id);
        let drive = known.and_then(|_| volumes.iter().find(same));
        let mut place = Place {
            exists: folder.path.is_dir(),
            drive: drive.map(|volume| volume.root.clone()),
            ready: false,
        };
        if place.is_reachable() {
            let files = files(folder.id);
            let there = place.drive.as_ref().zip(known);
            let there = there.map(|(root, known)| root.join(&known.path));
            place.ready =
                has_any(&folder.path, &files) || there.is_some_and(|there| has_any(&there, &files));
        }
        (folder.id, place)
    };
    let away = folders.iter().filter(|folder| folder.offline);
    away.map(look).collect()
}

/// Whether any of the files that were just found is still there.
pub(crate) fn are_there(place: &Path, found: &memories_ingest::Scan) -> bool {
    let step = found.files.len().div_ceil(SAMPLE).max(1);
    let mut some = found.files.iter().step_by(step);
    some.any(|file| place.join(&file.path).exists())
}

/// Whether one of the known files is there, which is all that a scan needs as well. Not all of
/// them are looked at.
pub(crate) fn has_any(place: &Path, files: &[FileRecord]) -> bool {
    let known: Vec<_> = files.iter().filter(|file| !file.missing).collect();
    if known.is_empty() {
        return fs::read_dir(place).is_ok();
    }
    let step = known.len().div_ceil(SAMPLE);
    known.into_iter().step_by(step).any(|file| {
        let info = fs::metadata(place.join(&file.path));
        info.is_ok_and(|info| info.is_file() && info.len() == file.file_size)
    })
}

/// Whether enough of the known files are there, with the same names and sizes.
pub(crate) fn has_files(place: &Path, files: &[FileRecord]) -> bool {
    let step = files.len().div_ceil(SAMPLE).max(1);
    let some = files.iter().step_by(step);
    let (mut all, mut same) = (0, 0);
    for file in some {
        all += 1;
        let info = fs::metadata(place.join(&file.path));
        same += info.is_ok_and(|info| info.is_file() && info.len() == file.file_size) as usize;
        // Most of them are not here, so this is another folder.
        if all >= 8 && same == 0 {
            return false;
        }
    }
    same > 0 && same * 10 >= all * 6
}

/// Where a folder is now. `taken` are the places of all others.
pub(crate) fn find(
    folder: &Folder,
    files: &[FileRecord],
    volumes: &[Volume],
    taken: &HashSet<PathBuf>,
    cancelled: &dyn Fn() -> bool,
) -> Option<PathBuf> {
    let fits = |place: &Path| {
        place != folder.path && !taken.contains(place) && place.is_dir() && has_files(place, files)
    };
    let names: Vec<&OsStr> = folder
        .path
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect();
    let roots = || volumes.iter().map(|volume| volume.root.as_path());
    // The same path on another drive, also if a drive has another name now.
    for first in 0..names.len() {
        let rest: PathBuf = names[first..].iter().collect();
        if let Some(place) = roots().map(|root| root.join(&rest)).find(|p| fits(p)) {
            return Some(place);
        }
    }
    // Another name in the same place.
    let siblings = folder.path.parent().map(fs::read_dir)?;
    for entry in siblings.into_iter().flatten().flatten().take(500) {
        if !cancelled() && fits(&entry.path()) {
            return Some(entry.path());
        }
    }
    // The same name somewhere near, and then on the drives.
    let name = names.last()?.to_string_lossy().to_lowercase();
    let near = folder.path.ancestors().skip(1).find(|path| path.is_dir());
    let near = near.filter(|path| path.parent().is_some()).into_iter();
    let mut looked = HashSet::new();
    let mut entries = 0;
    for start in near.chain(roots()) {
        let mut waiting = VecDeque::from([(start.to_owned(), 0)]);
        while let Some((place, depth)) = waiting.pop_front() {
            if !looked.insert(place.clone()) {
                continue;
            }
            for entry in fs::read_dir(&place).into_iter().flatten().flatten() {
                entries += 1;
                if entries > MOST_ENTRIES || cancelled() {
                    return None;
                }
                let own = entry.file_name().to_string_lossy().to_lowercase();
                // Not through links, which can lead in circles.
                let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
                if !is_folder || own.starts_with(['.', '$']) {
                    continue;
                }
                if own == name && fits(&entry.path()) {
                    return Some(entry.path());
                }
                if depth + 1 < DEEPEST {
                    waiting.push_back((entry.path(), depth + 1));
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_core::PhotoId;

    fn folder(path: &Path) -> Folder {
        Folder {
            id: FolderId(1),
            path: path.into(),
            enabled: true,
            offline: true,
            only: None,
            volume: None,
        }
    }

    fn write(place: &Path) -> Vec<FileRecord> {
        let names = ["a.jpg", "2020/b.jpg", "2020/c.jpg"];
        for (i, name) in names.iter().enumerate() {
            let path = place.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, vec![1; 100 + i]).unwrap();
        }
        let record = |(i, name): (usize, &&str)| FileRecord {
            id: PhotoId(i as u64 + 1),
            path: (*name).into(),
            raw: None,
            file_size: 100 + i as u64,
            modified: 0,
            missing: false,
        };
        names.iter().enumerate().map(record).collect()
    }

    fn drive(root: &Path) -> Volume {
        Volume {
            id: Some("x".into()),
            root: root.into(),
            name: String::new(),
            removable: true,
        }
    }

    #[test]
    fn a_folder_is_found_where_its_files_are() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old drive/Photos/All");
        fs::create_dir_all(dir.path().join("old drive/Photos")).unwrap();
        let find = |files: &[FileRecord], drives: &[Volume], taken: &[PathBuf]| {
            let taken = taken.iter().cloned().collect();
            super::find(&folder(&old), files, drives, &taken, &|| false)
        };
        for (place, on_drive) in [
            // Under another name, deeper, and on a new drive in another folder.
            ("old drive/Photos/All of them", false),
            ("old drive/Photos/Backup/All", false),
            ("new drive/Photos/All", true),
            ("new drive/Archive/2024/All", true),
        ] {
            let place = dir.path().join(place);
            let files = write(&place);
            // The same names with other contents, which are other photos.
            let other = dir.path().join("new drive/All");
            write(&other);
            fs::write(other.join("a.jpg"), "other").unwrap();
            fs::write(other.join("2020/b.jpg"), "other").unwrap();
            let drives = [drive(&dir.path().join("new drive"))];
            let drives = if on_drive { &drives[..] } else { &[] };
            assert_eq!(find(&files, drives, &[]).as_ref(), Some(&place));
            assert_eq!(
                find(&files, drives, std::slice::from_ref(&place)),
                None,
                "it is known"
            );
            fs::remove_dir_all(&place).unwrap();
            assert_eq!(find(&files, drives, &[]), None);
        }
        assert_eq!(find(&[], &[], &[]), None);
    }
}
