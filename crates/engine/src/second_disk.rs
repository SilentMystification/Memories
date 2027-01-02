//! Which photos have no copy on a second disk, and copying those.
//!
//! Nothing is ever changed or replaced on either disk. A file counts as a copy if it has the
//! same size, and either the same name and date, or the same contents at five places. That
//! finds renamed and sorted copies, and reads little. It does not find one that is damaged
//! in the middle.

use crate::bring::{companions, copy_new};
use crate::reach::Reach;
use memories_catalog::{FileRecord, Folder};
use memories_core::PhotoId;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// What a check of a second disk found, or how it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecondDisk {
    /// Photos that were looked at, and all. Both are 0 while the disk is being listed.
    Checking([usize; 2]),
    Checked(Checked),
    /// Files that were copied, and all.
    Copying([usize; 2]),
    Copied(Copied),
    /// The user has stopped it.
    Stopped,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Checked {
    pub folder: PathBuf,
    /// Photos that were looked for.
    pub photos: usize,
    /// Those without a copy.
    pub alone: Vec<PhotoId>,
    /// Their files that have none.
    pub files: Arc<Vec<Alone>>,
    pub bytes: u64,
    /// Photos without a copy whose own disk is not connected, or whose file is gone.
    pub away: usize,
    /// Photos of the library that are on the second disk themselves. They were not looked for.
    pub there: usize,
    /// Photos of the library are on the same disk, so one that breaks takes both.
    pub same_disk: bool,
    /// Why the disk could not be read.
    pub error: Option<String>,
}

/// A file without a copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alone {
    pub file: PathBuf,
    /// Its place on the second disk, below the folder that the user chose.
    pub to: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Copied {
    pub files: usize,
    pub failed: usize,
    /// Why the first one failed.
    pub error: Option<String>,
}

/// Memory cards keep dates in steps of two seconds.
const NEAR: u64 = 2_000_000_000;
/// How often it is told how far it is.
const OFTEN: Duration = Duration::from_millis(300);

struct Candidate {
    path: PathBuf,
    modified: i64,
}

fn lower(path: &Path) -> Option<String> {
    Some(path.file_name()?.to_string_lossy().to_lowercase())
}

/// All files below a folder whose size is one of these.
fn list(
    folder: &Path,
    sizes: &HashSet<u64>,
    stop: &dyn Fn() -> bool,
) -> io::Result<HashMap<u64, Vec<Candidate>>> {
    let mut out: HashMap<u64, Vec<Candidate>> = HashMap::new();
    // The first one has to be readable. Of the others, some belong to the system.
    let mut entries = Some(fs::read_dir(folder)?);
    let mut pending = Vec::new();
    loop {
        for entry in entries.into_iter().flatten().flatten() {
            memories_scheduler::alive();
            if stop() {
                return Ok(out);
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // What was thrown away is no copy, and neither is one that is not finished.
            let gone = memories_ingest::is_bin(&name) || name.starts_with(".Trash");
            match entry.file_type() {
                Ok(kind) if kind.is_dir() && !gone => pending.push(entry.path()),
                Ok(kind) if kind.is_file() && !name.ends_with(".part") => {
                    let Ok(info) = entry.metadata() else { continue };
                    if sizes.contains(&info.len()) {
                        out.entry(info.len()).or_default().push(Candidate {
                            path: entry.path(),
                            modified: memories_ingest::modified(&info),
                        });
                    }
                }
                _ => {}
            }
        }
        let Some(next) = pending.pop() else {
            return Ok(out);
        };
        entries = fs::read_dir(next).ok();
    }
}

/// Of five places in a file, or all of a small one.
fn sample(path: &Path) -> Option<[u8; 32]> {
    const PART: u64 = 1 << 16;
    memories_scheduler::alive();
    let mut file = memories_ingest::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let mut data = Vec::new();
    if length <= 5 * PART {
        file.read_to_end(&mut data).ok()?;
    } else {
        for i in 0..5 {
            let at = (length - PART) / 4 * i;
            // The very end counts, so that one that was cut and filled is not the same.
            let at = if i == 4 { length - PART } else { at };
            file.seek(SeekFrom::Start(at)).ok()?;
            (&mut file).take(PART).read_to_end(&mut data).ok()?;
        }
    }
    Some(*blake3::hash(&data).as_bytes())
}

struct Disk {
    by_size: HashMap<u64, Vec<Candidate>>,
    samples: RefCell<HashMap<PathBuf, Option<[u8; 32]>>>,
}

impl Copied {
    pub(crate) fn add(&mut self, other: Self) {
        self.files += other.files;
        self.failed += other.failed;
        self.error = self.error.take().or(other.error);
    }
}

impl Disk {
    fn has(&self, file: &Path, size: u64, modified: i64) -> bool {
        let Some(all) = self.by_size.get(&size) else {
            return false;
        };
        let name = lower(file);
        let same = |own: &&Candidate| own.modified.abs_diff(modified) <= NEAR;
        if all.iter().filter(same).any(|own| lower(&own.path) == name) {
            return true;
        }
        let Some(wanted) = sample(file) else {
            return false;
        };
        let mut samples = self.samples.borrow_mut();
        all.iter().any(|own| {
            let known = samples.entry(own.path.clone());
            *known.or_insert_with(|| sample(&own.path)) == Some(wanted)
        })
    }
}

/// `library` are its folders with what is in them.
pub(crate) fn check(
    folder: &Path,
    library: &[(Folder, Vec<FileRecord>)],
    stop: &dyn Fn() -> bool,
    tell: &dyn Fn([usize; 2]),
) -> Checked {
    let mut out = Checked {
        folder: folder.to_owned(),
        ..Default::default()
    };
    tell([0, 0]);
    // The same place can have several names.
    let real = folder.canonicalize().unwrap_or_else(|_| folder.to_owned());
    let places = library.iter().map(|(own, files)| {
        let path = own.path.canonicalize().unwrap_or_else(|_| own.path.clone());
        (own, path, files)
    });
    let places: Vec<_> = places.collect();
    let files = library.iter().flat_map(|(_, files)| files);
    let sizes = files.flat_map(|file| {
        let raw = file.raw.as_ref().map(|raw| raw.file_size);
        [Some(file.file_size), raw]
    });
    let by_size = match list(folder, &sizes.flatten().collect(), stop) {
        Ok(by_size) => by_size,
        Err(error) => {
            out.error = Some(error.to_string());
            return out;
        }
    };
    let disk = Disk {
        by_size,
        samples: RefCell::default(),
    };
    let all = library.iter().map(|(_, files)| files.len()).sum();
    let mut alone = Vec::new();
    let (mut done, mut told) = (0, Instant::now());
    for (own, place, files) in places {
        let name = own.path.file_name().unwrap_or("Photos".as_ref());
        for record in files {
            if stop() {
                return out;
            }
            done += 1;
            if told.elapsed() >= OFTEN {
                told = Instant::now();
                tell([done, all]);
            }
            if place.join(&record.path).starts_with(&real) {
                out.there += 1;
                continue;
            }
            out.photos += 1;
            let raw = record.raw.as_ref();
            let raw = raw.map(|raw| (&raw.path, raw.file_size, raw.modified));
            let photo = (&record.path, record.file_size, record.modified);
            let mut missing = [Some(photo), raw]
                .into_iter()
                .flatten()
                .filter(|(path, size, modified)| !disk.has(&own.path.join(path), *size, *modified))
                .peekable();
            if missing.peek().is_none() {
                continue;
            }
            if record.missing || own.offline {
                out.away += 1;
                continue;
            }
            out.alone.push(record.id);
            for (path, size, _) in missing {
                out.bytes += size;
                alone.push(Alone {
                    file: own.path.join(path),
                    to: Path::new(name).join(path),
                });
            }
        }
    }
    out.files = alone.into();
    out
}

/// Copies files to where they belong below `folder`, with what other programs keep beside
/// them, several at the same time. Each copy is compared with its original. Also gives what is
/// left because a disk is away.
pub(crate) fn copy(
    folder: &Path,
    files: &[Alone],
    reach: &Reach,
    stop: &(dyn Fn() -> bool + Sync),
    tell: &(dyn Fn([usize; 2]) + Sync),
) -> (Copied, Vec<Alone>) {
    tell([0, files.len()]);
    let (begun, told) = (AtomicUsize::new(0), Mutex::new(Instant::now()));
    let copy = |own: &Alone| {
        let count = begun.fetch_add(1, Relaxed);
        if let Ok(mut told) = told.try_lock() {
            if told.elapsed() >= OFTEN {
                *told = Instant::now();
                tell([count, files.len()]);
            }
        }
        let to = folder.join(&own.to);
        copy_new(&own.file, folder, &to)?;
        for beside in companions(&own.file) {
            let name = beside.file_name().unwrap_or_default();
            copy_new(&beside, folder, &to.with_file_name(name))?;
        }
        Ok(())
    };
    // None of the others would fit.
    let full = AtomicBool::new(false);
    let out = Mutex::new(Copied::default());
    let failed = |own: &Alone, error: io::Error| {
        full.fetch_or(error.kind() == ErrorKind::StorageFull, Relaxed);
        let mut out = out.lock().unwrap_or_else(PoisonError::into_inner);
        out.failed += 1;
        let text = format!("{}: {error}", own.file.display());
        out.error.get_or_insert(text);
    };
    let stop = || stop() || full.load(Relaxed);
    let mut rest = reach.each_at_once(files, |own| &own.file, &stop, copy, failed);
    let mut out = out.into_inner().unwrap_or_else(PoisonError::into_inner);
    out.files = files.len() - out.failed - rest.len();
    if full.into_inner() {
        out.failed += std::mem::take(&mut rest).len();
    }
    (out, rest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::volumes::ListVolumes;

    fn copy_all(disk: &Path, files: &[Alone]) -> Copied {
        let volumes: ListVolumes = Arc::new(Vec::new);
        let reach = Reach::new(&volumes, Vec::new());
        copy(disk, files, &reach, &|| false, &|_| {}).0
    }
    use memories_catalog::RawFile;
    use memories_core::FolderId;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn record(folder: &Path, id: u64, path: &str, raw: Option<&str>) -> FileRecord {
        let about = |path: &str| {
            let info = folder.join(path).metadata().ok();
            info.map_or((7, 7), |info| {
                (info.len(), memories_ingest::modified(&info))
            })
        };
        let (file_size, modified) = about(path);
        FileRecord {
            id: PhotoId(id),
            path: path.into(),
            raw: raw.map(|raw| RawFile {
                path: raw.into(),
                file_size: about(raw).0,
                modified: about(raw).1,
            }),
            file_size,
            modified,
            missing: !folder.join(path).exists(),
        }
    }

    fn folder(path: &Path) -> Folder {
        Folder {
            id: FolderId(1),
            path: path.into(),
            enabled: true,
            offline: false,
            only: None,
            volume: None,
        }
    }

    #[test]
    fn only_what_has_no_copy_is_copied() {
        let dir = tempfile::tempdir().unwrap();
        let (own, disk) = (dir.path().join("Photos"), dir.path().join("disk"));
        write(&own.join("a.jpg"), "one");
        write(&own.join("2026/b.jpg"), "second");
        write(&own.join("2026/b.arw"), "second raw");
        write(&own.join("2026/b.xmp"), "stars");
        write(&own.join("c.jpg"), "three");
        // Renamed, of the same size but another one, and thrown away.
        write(&disk.join("old/x.jpg"), "one");
        write(&disk.join("b.jpg"), "second");
        write(&disk.join("c.jpg"), "THREE");
        let other = fs::File::options().write(true).open(disk.join("c.jpg"));
        other.unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
        write(&disk.join("$RECYCLE.BIN/c.jpg"), "three");
        // Something else has the place of a copy.
        write(&disk.join("Photos/c.jpg"), "another");
        let files = vec![
            record(&own, 1, "a.jpg", None),
            record(&own, 2, "2026/b.jpg", Some("2026/b.arw")),
            record(&own, 3, "c.jpg", None),
            record(&own, 4, "gone.jpg", None),
        ];
        let library = [(folder(&own), files)];
        let look = || check(&disk, &library, &|| false, &|_| {});
        let found = look();
        assert_eq!(found.alone, [PhotoId(2), PhotoId(3)]);
        assert_eq!((found.photos, found.away, found.there), (4, 1, 0));
        assert_eq!(found.bytes, 15);
        let to: Vec<_> = found.files.iter().map(|own| own.to.clone()).collect();
        let wanted = ["Photos/2026/b.arw", "Photos/c.jpg"].map(PathBuf::from);
        assert_eq!(to, wanted);

        let copied = copy_all(&disk, &found.files);
        assert_eq!((copied.files, copied.failed), (2, 0), "{copied:?}");
        let text = |path: &str| fs::read_to_string(disk.join(path)).unwrap();
        assert_eq!(text("Photos/2026/b.arw"), "second raw");
        // It belongs to both files, which are copied at the same time.
        assert_eq!(text("Photos/2026/b.xmp"), "stars");
        assert!(!disk.join("Photos/2026/b_2.xmp").exists());
        assert_eq!(text("Photos/c.jpg"), "another");
        assert_eq!(text("Photos/c_2.jpg"), "three");
        assert!(look().alone.is_empty());
        // What is there already is not copied once more.
        copy_all(&disk, &found.files);
        assert!(!disk.join("Photos/c_3.jpg").exists());
    }

    #[test]
    fn photos_on_the_second_disk_are_no_copies_of_themselves() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("Photos");
        write(&own.join("a.jpg"), "one");
        let library = [(folder(&own), vec![record(&own, 1, "a.jpg", None)])];
        let found = check(dir.path(), &library, &|| false, &|_| {});
        assert_eq!((found.photos, found.there, found.alone.len()), (0, 1, 0));
        let found = check(&own.join("none"), &library, &|| false, &|_| {});
        assert!(found.error.is_some());
    }
}
