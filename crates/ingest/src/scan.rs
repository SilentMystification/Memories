use memories_catalog::{FileRecord, RawFile};
use memories_core::PhotoId;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::time::UNIX_EPOCH;

/// A file for 3D (`mpo`) is a JPEG for one eye with another one behind it for the other eye.
/// The first one is shown.
const PHOTOS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "mpo", "png", "heic", "heif", "hif", "tif", "tiff", "webp",
    "gif", "bmp", "dib", "tga", "ico", "pnm", "ppm", "pgm", "pbm", "qoi", "dds", "hdr", "exr",
    "ff", "avif", "jxl", "jp2", "j2k", "psd", "psb", "svg", "svgz",
];
const RAW: &[&str] = &[
    "3fr", "arw", "cr2", "cr3", "dng", "erf", "nef", "nrw", "orf", "pef", "raf", "raw", "rw2",
    "srw", "rwl", "gpr", "sr2", "srf", "kdc", "dcr", "mef", "fff", "iiq", "mos", "mrw", "crw",
    "x3f",
];

const VIDEOS: &[&str] = &[
    "mp4", "m4v", "mov", "3gp", "3g2", "avi", "mts", "m2ts", "mkv", "webm", "wmv", "asf", "mpg",
    "mpeg", "m2v", "vob", "mod", "tod", "flv", "ogv", "dv", "insv",
];

/// Other names of pictures and videos, which cannot be shown. The user is told about them.
const UNKNOWN: &[&str] = &[
    "pcx", "xcf", "kra", "jxr", "wdp", "hdp", "pct", "pict", "sgi", "cap", "rwz", "bay", "j6i",
    "k25", "rm", "rmvb", "divx", "mxf", "r3d", "braw", "f4v", "ogm",
];

/// A photo file or video on disk, or a RAW file without one. Paths are relative to the folder, with `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundFile {
    pub path: String,
    /// RAW file of the same name next to it, from the same shot.
    pub raw: Option<RawFile>,
    pub file_size: u64,
    /// Nanoseconds since 1970.
    pub modified: i64,
    /// It is a RAW file, shown through its preview.
    pub is_raw: bool,
}

#[derive(Debug, Default)]
pub struct Scan {
    /// Sorted by path.
    pub files: Vec<FoundFile>,
    /// Relative directories that could not be read. Photos in them are not
    /// assumed to be gone. An empty string is the folder itself.
    pub unreadable: Vec<String>,
    /// Something that was just listed could not be found. Its drive may have left for a moment,
    /// so another scan has to tell what is there.
    pub vanished: bool,
    /// How many pictures and videos there are of each type that cannot be shown.
    pub ignored: BTreeMap<String, usize>,
    /// PDF files, which only some people want among their photos.
    pub documents: Vec<FoundFile>,
}

/// Opens a file of the user for reading. Anything else with the name of a photo is refused: a
/// pipe would be waited for forever.
pub fn open(path: &Path) -> std::io::Result<std::fs::File> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::other("this is no file"));
    }
    std::fs::File::open(path)
}

/// Whether the name is that of a video.
pub fn is_video(name: &str) -> bool {
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    extension.is_some_and(|e| VIDEOS.contains(&&*e)) && !is_music(name)
}

/// Camcorders number their files of the type `mod`. Others are music, or for programmers.
fn is_music(name: &str) -> bool {
    let is_mod = name.len() >= 4 && name.as_bytes()[name.len() - 4..].eq_ignore_ascii_case(b".mod");
    let mut end = name.bytes().rev().skip(4).take(3);
    is_mod && !end.any(|b| b.is_ascii_digit())
}

/// Whether the name is that of a photo, RAW file or video.
pub fn is_photo(name: &str) -> bool {
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    let known = |e: &str| PHOTOS.contains(&e) || RAW.contains(&e);
    // Hidden files include the "._" companions macOS writes.
    !name.starts_with('.') && (extension.is_some_and(|e| known(&e)) || is_video(name))
}

/// Lists all photos and videos below `root`. Symbolic links to directories are not
/// followed, because they can form loops. Stops early when `cancelled`.
pub fn scan(root: &Path, cancelled: &dyn Fn() -> bool) -> Scan {
    list(root, true, cancelled, &|_| {})
}

/// The same, and tells how many photos each directory has as soon as it was read.
pub fn scan_counting(root: &Path, cancelled: &dyn Fn() -> bool, found: &dyn Fn(usize)) -> Scan {
    list(root, true, cancelled, found)
}

/// Finds some files directly in `root`, by their names.
pub fn scan_files(root: &Path, names: &[String], cancelled: &dyn Fn() -> bool) -> Scan {
    let mut out = list(root, false, cancelled, &|_| {});
    // The others in the folder do not belong to the library.
    out.ignored.clear();
    out.documents.clear();
    let names: HashSet<&String> = names.iter().collect();
    out.files.retain(|file| {
        let raw = file.raw.as_ref().map(|raw| &raw.path);
        names.contains(&file.path) || raw.is_some_and(|raw| names.contains(raw))
    });
    out
}

fn list(root: &Path, deep: bool, cancelled: &dyn Fn() -> bool, counted: &dyn Fn(usize)) -> Scan {
    let mut out = Scan::default();
    let mut pending = vec![String::new()];
    while let Some(directory) = pending.pop() {
        if cancelled() {
            break;
        }
        let entries = std::fs::read_dir(root.join(&directory));
        let entries = match entries {
            Ok(entries) => entries,
            Err(error) => {
                out.vanished |= error.kind() == std::io::ErrorKind::NotFound;
                out.unreadable.push(directory);
                continue;
            }
        };
        let mut photos = Vec::new();
        let mut raw: HashMap<String, Vec<RawFile>> = HashMap::new();
        let (mut videos, mut documents) = (Vec::new(), Vec::new());
        for entry in entries {
            let Ok(entry) = entry else {
                out.unreadable.push(directory);
                break;
            };
            // Names that are not Unicode cannot be stored in the catalog.
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            // Hidden files include the "._" companions macOS writes.
            if name.starts_with('.') || is_bin(&name) {
                continue;
            }
            let path = if directory.is_empty() {
                name
            } else {
                format!("{directory}/{name}")
            };
            let Ok(kind) = entry.file_type() else {
                out.unreadable.push(path);
                continue;
            };
            if kind.is_dir() {
                if deep {
                    pending.push(path);
                }
                continue;
            }
            let Some((stem, extension)) = path.rsplit_once('.') else {
                continue;
            };
            let extension = extension.to_ascii_lowercase();
            let is_raw = RAW.contains(&extension.as_str());
            let is_video = VIDEOS.contains(&extension.as_str());
            if is_music(&path) {
                continue;
            }
            let is_document = extension == "pdf";
            if !is_raw && !is_video && !is_document && !PHOTOS.contains(&extension.as_str()) {
                if UNKNOWN.contains(&extension.as_str()) {
                    *out.ignored.entry(extension.to_uppercase()).or_default() += 1;
                }
                continue;
            }
            // Windows has told size and time together with the name. To ask for each file again
            // opens it, and moves the head of a hard disk. Only a link has to be followed.
            let info = match kind.is_symlink() {
                true => std::fs::metadata(entry.path()),
                false => entry.metadata(),
            };
            let info = match info {
                Ok(info) => info,
                Err(error) => {
                    // A link that leads nowhere is there itself, but is no photo.
                    let gone = error.kind() == std::io::ErrorKind::NotFound;
                    if gone && std::fs::symlink_metadata(entry.path()).is_ok() {
                        continue;
                    }
                    // This says nothing about whether the file is deleted.
                    out.vanished |= gone;
                    out.unreadable.push(path);
                    continue;
                }
            };
            // Reading a pipe or a device could wait forever.
            if !info.is_file() {
                continue;
            }
            let stem = stem.to_lowercase();
            let file = RawFile {
                path,
                file_size: info.len(),
                modified: modified(&info),
            };
            if is_document {
                documents.push(file);
            } else if is_video {
                // Never belongs to a photo or RAW file of the same name.
                videos.push(file);
            } else if is_raw {
                raw.entry(stem).or_default().push(file);
            } else {
                photos.push((stem, file));
            }
        }
        let found = |file: RawFile, raw, is_raw| FoundFile {
            path: file.path,
            raw,
            file_size: file.file_size,
            modified: file.modified,
            is_raw,
        };
        let before = out.files.len();
        // The disk lists files in any order, but a RAW file always gets the same photo: the
        // usual picture before the one for 3D. Of two RAW files, the other is on its own.
        photos.sort_unstable_by(|(_, a), (_, b)| {
            let deep = |file: &RawFile| file.path.to_ascii_lowercase().ends_with(".mpo");
            (deep(a), &a.path).cmp(&(deep(b), &b.path))
        });
        for all in raw.values_mut() {
            all.sort_unstable_by(|a, b| b.path.cmp(&a.path));
        }
        let mut served = HashSet::new();
        for (stem, file) in photos {
            let own = raw.get_mut(&stem).filter(|_| !served.contains(&stem));
            let own = own.and_then(Vec::pop);
            served.insert(stem);
            out.files.push(found(file, own, false));
        }
        out.files
            .extend(videos.into_iter().map(|file| found(file, None, false)));
        out.documents
            .extend(documents.into_iter().map(|file| found(file, None, false)));
        let alone = raw
            .into_values()
            .flatten()
            .map(|file| found(file, None, true));
        out.files.extend(alone);
        counted(out.files.len() - before);
    }
    out.files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    out
}

/// The recycle bin of a Windows drive, also if the drive is used with another system.
/// What was thrown away is not part of a library. Other systems hide theirs.
pub fn is_bin(name: &str) -> bool {
    name.eq_ignore_ascii_case("$RECYCLE.BIN")
}

/// When a file was changed, as the catalog knows it: nanoseconds since 1970.
pub fn modified(info: &std::fs::Metadata) -> i64 {
    info.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_nanos() as i64)
}

/// What a scan means for the catalog.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// New or modified. Their metadata must be read.
    pub updated: Vec<FoundFile>,
    pub gone: Vec<FileRecord>,
    /// Listed as missing, but back again unchanged.
    pub returned: Vec<FileRecord>,
    /// The drive seems to be disconnected. Nothing else is reported then.
    pub offline: bool,
}

/// `attached` are RAW files in this folder that belong to photos, wherever
/// those are.
pub fn compare(scan: Scan, known: &[FileRecord], attached: &[(PhotoId, RawFile)]) -> Changes {
    // A disconnected drive often leaves an empty directory at its mount point.
    let nothing_left = scan.files.is_empty() && known.iter().any(|file| !file.missing);
    if scan.unreadable.iter().any(String::is_empty) || nothing_left {
        return Changes {
            offline: true,
            ..Default::default()
        };
    }
    let mut known: HashMap<&str, &FileRecord> = known
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect();
    // A RAW file is shown by itself only if there is no photo of it.
    let present: HashSet<&str> = scan.files.iter().map(|file| file.path.as_str()).collect();
    let gone: HashSet<PhotoId> = known
        .values()
        .filter(|file| !present.contains(file.path.as_str()))
        .map(|file| file.id)
        .collect();
    let attached: HashMap<&str, &RawFile> = attached
        .iter()
        .filter(|(photo, _)| !gone.contains(photo))
        .map(|(_, raw)| (raw.path.as_str(), raw))
        .collect();
    let belongs = |file: &FoundFile| {
        let raw = attached.get(file.path.as_str()).filter(|_| file.is_raw);
        raw.is_some_and(|raw| (raw.file_size, raw.modified) == (file.file_size, file.modified))
    };
    let belongs: Vec<bool> = scan.files.iter().map(belongs).collect();
    drop(present);
    let mut out = Changes::default();
    for (file, belongs) in scan.files.into_iter().zip(belongs) {
        if belongs {
            continue;
        }
        match known.remove(file.path.as_str()) {
            Some(old)
                if (old.file_size, old.modified) == (file.file_size, file.modified)
                    // One that is not here any more may only have moved.
                    && (file.raw.is_none() || old.raw == file.raw) =>
            {
                if old.missing {
                    out.returned.push(old.clone());
                }
            }
            _ => out.updated.push(file),
        }
    }
    let unknown = |path: &str| {
        scan.unreadable.iter().any(|directory| {
            path.strip_prefix(directory.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    };
    out.gone = known
        .into_values()
        .filter(|file| !file.missing && !unknown(&file.path))
        .cloned()
        .collect();
    out.gone.sort_unstable_by_key(|file| file.id);
    out
}
