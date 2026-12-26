//! Finds out what is spread over other folders than that of the library, for moving all of
//! it there. Nothing here changes anything; `bring.rs` moves the files.

use crate::prune::identity;
use memories_catalog::{Folder, Snapshot};
use memories_core::PhotoId;
use std::collections::HashMap;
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
    /// What there is, if that is known.
    pub free: Option<u64>,
}

impl Spread {
    /// Whether all of it fits. If the free space is not known, moving tells soon enough:
    /// nothing is removed before its copy is complete.
    pub fn fits(&self) -> bool {
        self.free.is_none_or(|free| self.needed <= free)
    }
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

/// `paths` are those of all photos, relative to their folders. Looks at the disk.
pub(crate) fn look(snapshot: &Snapshot, paths: &[(PhotoId, String)], into: &Path) -> Spread {
    let real_into = real(into);
    let mut out = Spread {
        into: into.to_owned(),
        free: existing(into).and_then(|path| free_space(path).ok()),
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
    // Number, size and one file of each folder.
    let mut sums: HashMap<_, (usize, u64, PathBuf)> = HashMap::new();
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
        let sum = sums.entry(photos.folder[row]).or_insert((0, 0, path));
        sum.0 += 1;
        sum.1 += photos.file_size[row] + photos.raw_size[row];
    }
    for (count, bytes, one) in sums.values() {
        out.photos += count;
        out.bytes += bytes;
        out.folders += 1;
        if !existing(into).is_some_and(|into| on_one_disk(one, into)) {
            out.needed += bytes;
        }
    }
    if out.needed > 0 {
        out.needed += SPARE;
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

/// What the user can still store on the disk of a folder, in bytes.
#[cfg(windows)]
fn free_space(folder: &Path) -> io::Result<u64> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut free = 0;
    // SAFETY: the text ends with a zero, and the pointer is to a local.
    unsafe {
        let name = HSTRING::from(folder.as_os_str());
        GetDiskFreeSpaceExW(&name, Some(&mut free), None, None)
    }?;
    Ok(free)
}

#[cfg(unix)]
fn free_space(folder: &Path) -> io::Result<u64> {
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
    Ok(info.f_bavail as u64 * info.f_frsize as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_how_much_is_free() {
        let dir = tempfile::tempdir().unwrap();
        assert!(free_space(dir.path()).unwrap() > 0);
        assert!(free_space(&dir.path().join("not there")).is_err());
        let spread = |needed, free| Spread {
            needed,
            free,
            ..Default::default()
        };
        assert!(spread(5, Some(5)).fits() && spread(5, None).fits());
        assert!(!spread(6, Some(5)).fits());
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
