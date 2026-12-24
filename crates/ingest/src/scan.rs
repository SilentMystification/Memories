use memories_catalog::FileRecord;
use std::collections::HashMap;
use std::path::Path;
use std::time::UNIX_EPOCH;

const PHOTOS: [&str; 6] = ["jpg", "jpeg", "png", "heic", "heif", "hif"];
const RAW: [&str; 14] = [
    "3fr", "arw", "cr2", "cr3", "dng", "erf", "nef", "nrw", "orf", "pef", "raf", "raw", "rw2",
    "srw",
];

/// A photo file on disk. Paths are relative to the folder, with `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundFile {
    pub path: String,
    /// RAW file of the same name next to it, from the same shot.
    pub raw_path: Option<String>,
    pub file_size: u64,
    /// Nanoseconds since 1970.
    pub modified: i64,
}

#[derive(Debug, Default)]
pub struct Scan {
    /// Sorted by path.
    pub files: Vec<FoundFile>,
    /// RAW files without a JPEG, which cannot be shown yet.
    pub lone_raw: usize,
    /// Relative directories that could not be read. Photos in them are not
    /// assumed to be gone. An empty string is the folder itself.
    pub unreadable: Vec<String>,
}

/// Lists all photos below `root`. Symbolic links to directories are not
/// followed, because they can form loops. Stops early when `cancelled`.
pub fn scan(root: &Path, cancelled: &dyn Fn() -> bool) -> Scan {
    let mut out = Scan::default();
    let mut pending = vec![String::new()];
    while let Some(directory) = pending.pop() {
        if cancelled() {
            break;
        }
        let entries = std::fs::read_dir(root.join(&directory));
        let Ok(entries) = entries else {
            out.unreadable.push(directory);
            continue;
        };
        let mut photos = Vec::new();
        let mut raw = HashMap::new();
        for entry in entries {
            let Ok(entry) = entry else {
                out.unreadable.push(directory.clone());
                break;
            };
            // Names that are not Unicode cannot be stored in the catalog.
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            // Hidden files include the "._" companions macOS writes.
            if name.starts_with('.') {
                continue;
            }
            let path = if directory.is_empty() {
                name.clone()
            } else {
                format!("{directory}/{name}")
            };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(path);
                continue;
            }
            let Some((stem, extension)) = path.rsplit_once('.') else {
                continue;
            };
            let extension = extension.to_ascii_lowercase();
            if RAW.contains(&extension.as_str()) {
                raw.insert(stem.to_lowercase(), path);
            } else if PHOTOS.contains(&extension.as_str()) {
                // Follows a link to a file.
                if let Ok(info) = std::fs::metadata(entry.path()) {
                    photos.push((stem.to_lowercase(), path, info));
                }
            }
        }
        for (stem, path, info) in photos {
            let modified = info
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |time| time.as_nanos() as i64);
            out.files.push(FoundFile {
                raw_path: raw.remove(&stem),
                path,
                file_size: info.len(),
                modified,
            });
        }
        out.lone_raw += raw.len();
    }
    out.files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    out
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

pub fn compare(scan: Scan, known: &[FileRecord]) -> Changes {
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
    let mut out = Changes::default();
    for file in scan.files {
        match known.remove(file.path.as_str()) {
            Some(old)
                if (old.file_size, old.modified) == (file.file_size, file.modified)
                    && old.raw_path == file.raw_path =>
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
                .is_some_and(|rest| rest.starts_with('/'))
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
