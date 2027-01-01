//! Finds out what is spread over other folders than that of the library, for moving all of
//! it there. Nothing here changes anything; `bring.rs` moves the files.

use crate::prune::identity;
use memories_catalog::{Folder, Snapshot};
use memories_core::PhotoId;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

/// Room that is left on a disk in any case: thumbnails, the catalog and other programs
/// need some as well.
const SPARE: u64 = 256 << 20;

/// What is outside of the folder of the library.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spread {
    /// The folder of the library that this was about.
    pub into: PathBuf,
    /// Photos in other folders, and the size of their files with RAW files.
    pub photos: usize,
    pub bytes: u64,
    /// Folders that these are in.
    pub folders: usize,
    /// Folders that cannot be reached now. Their photos stay where they are.
    pub offline: usize,
    /// Free space that is needed on the disk of the library. Nothing for photos that are
    /// on the same disk, which only get another place there.
    pub needed: u64,
    /// The same without the duplicates that are known.
    pub needed_unique: u64,
    /// What there is, and the size of the whole disk, if that is known.
    pub free: Option<u64>,
    pub total: Option<u64>,
}

impl Spread {
    /// Whether all of it fits. If the free space is not known, moving tells soon enough:
    /// nothing is removed before its copy is complete.
    pub fn fits(&self, unique: bool) -> bool {
        self.free.is_none_or(|free| self.needed(unique) <= free)
    }

    /// `unique` if duplicates go before.
    pub fn needed(&self, unique: bool) -> u64 {
        if unique {
            self.needed_unique
        } else {
            self.needed
        }
    }

    /// Whether the disk has little space left, now or after everything has moved there.
    pub fn is_tight(&self, unique: bool) -> bool {
        // The spare room is not used.
        let used = self.needed(unique).saturating_sub(SPARE);
        let left = |free: u64| free.saturating_sub(used);
        let known = self.free.zip(self.total);
        known.is_some_and(|(free, total)| is_low(left(free), total))
    }
}

/// Less than a tenth of a disk is free.
pub(crate) fn is_low(free: u64, total: u64) -> bool {
    free < total / 10
}

/// A disk with little space left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LowSpace {
    /// The folder on it that matters to the library.
    pub folder: PathBuf,
    pub free: u64,
    pub total: u64,
}

/// Those of these folders whose disks have little space left, one for each disk.
pub(crate) fn low_space(folders: &[PathBuf]) -> Vec<LowSpace> {
    let mut out: Vec<LowSpace> = Vec::new();
    for folder in folders {
        let Some((free, total)) = existing(folder).and_then(|path| space(path).ok()) else {
            continue;
        };
        // Two disks hardly ever have the same numbers.
        let known = out.iter().any(|other| other.total == total);
        if is_low(free, total) && !known {
            out.push(LowSpace {
                folder: folder.clone(),
                free,
                total,
            });
        }
    }
    out
}

/// So much has to be free before work that waits for space goes on.
const ROOM: u64 = 64 << 20;

/// How full the disk of this folder is. Zero if nobody knows.
pub(crate) fn space_of(folder: &Path) -> LowSpace {
    let space = existing(folder).and_then(|path| space(path).ok());
    let (free, total) = space.unwrap_or_default();
    let folder = folder.to_owned();
    LowSpace {
        folder,
        free,
        total,
    }
}

/// Whether work that fills the disk can go on. Trying it is the way to know if the system does
/// not tell.
pub(crate) fn has_room(folder: &Path) -> bool {
    existing(folder)
        .and_then(|path| space(path).ok())
        // A very small disk never has so much.
        .is_none_or(|(free, total)| free >= ROOM.min(total / 8))
}

/// `real` paths have no links in them, so that they can be compared.
fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

/// The folder itself, or the one around it that exists.
fn existing(path: &Path) -> Option<&Path> {
    path.ancestors().find(|path| path.is_dir())
}

/// Folders of the user with photos that are shown, but are not in that of the library.
fn outside<'a>(snapshot: &'a Snapshot, into: &Path) -> Vec<&'a Folder> {
    let shown = snapshot.folders.iter().filter(|folder| folder.enabled);
    shown
        .filter(|folder| !real(&folder.path).starts_with(into))
        .collect()
}

/// `paths` are those of all photos, relative to their folders, and `copies` those that go if
/// the user wants no duplicates. Looks at the disk.
pub(crate) fn look(
    snapshot: &Snapshot,
    paths: &[(PhotoId, String)],
    copies: &HashSet<PhotoId>,
    into: &Path,
) -> Spread {
    let disk = existing(into).and_then(|path| space(path).ok());
    let real_into = real(into);
    let mut out = Spread {
        into: into.to_owned(),
        free: disk.map(|(free, _)| free),
        total: disk.map(|(_, total)| total),
        ..Default::default()
    };
    let folders = outside(snapshot, &real_into);
    out.offline = folders.iter().filter(|folder| folder.offline).count();
    let there: HashMap<_, _> = folders
        .into_iter()
        .filter(|folder| !folder.offline)
        .map(|folder| (folder.id, real(&folder.path)))
        .collect();
    let photos = &snapshot.photos;
    // Number, size, size without duplicates, and one file of each folder.
    let mut sums: HashMap<_, (usize, u64, u64, PathBuf)> = HashMap::new();
    for (photo, path) in paths {
        let Some(row) = photos.position(*photo).filter(|row| !photos.missing[*row]) else {
            continue;
        };
        let Some(folder) = there.get(&photos.folder[row]) else {
            continue;
        };
        let path = folder.join(path);
        // The folder of the library can be inside another one that was added.
        if path.starts_with(&real_into) {
            continue;
        }
        let sum = sums.entry(photos.folder[row]).or_insert((0, 0, 0, path));
        let bytes = photos.file_size[row] + photos.raw_size[row];
        sum.0 += 1;
        sum.1 += bytes;
        if !copies.contains(photo) {
            sum.2 += bytes;
        }
    }
    for (count, bytes, unique, one) in sums.values() {
        out.photos += count;
        out.bytes += bytes;
        out.folders += 1;
        if !existing(into).is_some_and(|into| on_one_disk(one, into)) {
            out.needed += bytes;
            out.needed_unique += unique;
        }
    }
    for needed in [&mut out.needed, &mut out.needed_unique] {
        if *needed > 0 {
            *needed += SPARE;
        }
    }
    out
}

/// What has to be moved: whole folders, or only the files that the user has added.
pub(crate) fn sources(snapshot: &Snapshot, into: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for folder in outside(snapshot, &real(into)) {
        if folder.offline || !folder.path.is_dir() {
            continue;
        }
        match &folder.only {
            None => out.push(folder.path.clone()),
            Some(names) => out.extend(with_belonging(&folder.path, names)),
        }
    }
    out
}

/// Files of a folder, and those beside them with the same name and another ending, such as
/// RAW files and settings.
fn with_belonging(folder: &Path, names: &[String]) -> Vec<PathBuf> {
    let stem = |name: &str| {
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        stem.to_lowercase()
    };
    let known: Vec<String> = names.iter().map(|name| stem(name)).collect();
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let files = entries.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()));
    let belongs = |entry: &std::fs::DirEntry| {
        let name = entry.file_name();
        // "a.jpg.xmp" belongs to "a.jpg".
        let own = name.to_str().map(stem);
        own.is_some_and(|own| known.contains(&own) || known.contains(&stem(&own)))
    };
    files.filter(belongs).map(|entry| entry.path()).collect()
}

/// Whether moving a file there needs no copy. If in doubt, no.
fn on_one_disk(file: &Path, folder: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let device = |path: &Path| path.metadata().map(|info| info.dev());
        matches!((device(file), device(folder)), (Ok(a), Ok(b)) if a == b)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Without this flag, Windows does not open folders.
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        let open = |path: &Path| {
            let mut options = File::options();
            options.read(true).custom_flags(BACKUP_SEMANTICS).open(path)
        };
        let disk = |path: &Path| open(path).and_then(|file| identity(&file));
        matches!((disk(file), disk(folder)), (Ok(a), Ok(b)) if a.0 == b.0)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (file, folder);
        false
    }
}

/// Whether two names lead to the same file on the disk. If that is not known, no.
pub(crate) fn is_one_file(a: &Path, b: &Path) -> bool {
    let of = |path: &Path| File::open(path).and_then(|file| identity(&file));
    matches!((of(a), of(b)), (Ok(a), Ok(b)) if a == b)
}

/// What the user can still store on the disk of a folder, and its size, in bytes.
#[cfg(windows)]
fn space(folder: &Path) -> io::Result<(u64, u64)> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let (mut free, mut total) = (0, 0);
    // SAFETY: the text ends with a zero, and the pointer is to a local.
    unsafe {
        let name = HSTRING::from(folder.as_os_str());
        GetDiskFreeSpaceExW(&name, Some(&mut free), Some(&mut total), None)
    }?;
    Ok((free, total))
}

#[cfg(unix)]
fn space(folder: &Path) -> io::Result<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(folder.as_os_str().as_bytes())?;
    // SAFETY: all of it are numbers.
    let mut info: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: the text ends with a zero, and the pointer is to a local.
    if unsafe { libc::statvfs(name.as_ptr(), &mut info) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // These types differ between systems.
    #[allow(clippy::unnecessary_cast)]
    Ok({
        let block = info.f_frsize as u64;
        (info.f_bavail as u64 * block, info.f_blocks as u64 * block)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_how_much_is_free() {
        let dir = tempfile::tempdir().unwrap();
        let (free, total) = space(dir.path()).unwrap();
        assert!(free > 0 && free <= total);
        assert!(space(&dir.path().join("not there")).is_err());
        let spread = |needed, needed_unique, free| Spread {
            needed,
            needed_unique,
            free,
            total: Some(10_000),
            ..Default::default()
        };
        assert!(spread(5, 5, Some(5)).fits(false) && spread(5, 5, None).fits(false));
        // Without duplicates, there is room.
        let tight = spread(6, 5, Some(5));
        assert!(!tight.fits(false) && tight.fits(true));
        assert!(tight.is_tight(false) && !spread(0, 0, Some(1000)).is_tight(false));
        let after = spread(SPARE + 8000, SPARE + 1000, Some(8500));
        assert!(after.is_tight(false) && !after.is_tight(true));
        assert!(is_low(9, 100) && !is_low(10, 100) && !is_low(0, 0));
    }

    #[test]
    fn files_that_belong_together_are_found() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.jpg", "A.ARW", "a.jpg.xmp", "a.xmp", "ab.jpg", "b.jpg"] {
            std::fs::write(dir.path().join(name), name).unwrap();
        }
        let mut found = with_belonging(dir.path(), &["a.jpg".into()]);
        found.sort();
        let expected = ["A.ARW", "a.jpg", "a.jpg.xmp", "a.xmp"].map(|n| dir.path().join(n));
        assert_eq!(found, expected);
        assert!(on_one_disk(&found[0], dir.path()));
        assert!(is_one_file(&found[0], &found[0]) && !is_one_file(&found[0], &found[1]));
    }
}
