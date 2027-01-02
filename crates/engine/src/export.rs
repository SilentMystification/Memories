//! Writes copies of photos as JPEG or PNG into a folder that the user has chosen.
//!
//! - Nothing is ever replaced. A name that is taken gets a number.
//! - Never into a folder of the library or beside a photo: the copies would be taken for
//!   new photos, and nothing is written beside the photos of the user.

use crate::whole::name_copy;
use memories_codec::encode;
use memories_codec::image::Image;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Jpeg,
    Png,
}

impl ExportFormat {
    pub fn name(self) -> &'static str {
        match self {
            Self::Jpeg => "JPEG",
            Self::Png => "PNG",
        }
    }

    fn ending(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }
}

/// How photos are exported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportChoices {
    /// `None` to ask each time.
    pub folder: Option<PathBuf>,
    /// Of a JPEG. One of [`ExportChoices::QUALITIES`].
    pub quality: u8,
    /// Longest side in pixels. 0 for all there are.
    pub longest: u32,
    /// The photos as they are in their files, without what the user changed.
    pub plain: bool,
}

impl ExportChoices {
    pub const QUALITIES: [u8; 6] = [70, 80, 85, 90, 95, 100];
    pub const SIZES: [u32; 6] = [1024, 1600, 2048, 3000, 4096, 0];
}

impl Default for ExportChoices {
    fn default() -> Self {
        Self {
            folder: None,
            quality: 90,
            longest: 0,
            plain: false,
        }
    }
}

/// One request of the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Export {
    pub format: ExportFormat,
    pub folder: PathBuf,
    pub quality: u8,
    pub longest: u32,
    pub plain: bool,
    /// It goes on after an interruption, so some of the photos may be there already.
    pub again: bool,
}

/// How exporting went.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exported {
    pub done: usize,
    pub failed: usize,
    /// Why the first photo failed.
    pub error: Option<String>,
    pub folder: PathBuf,
}

impl Exported {
    pub(crate) fn add(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => self.done += 1,
            Err(error) => {
                self.failed += 1;
                self.error.get_or_insert(error);
            }
        }
    }
}

/// A new folder for copies that are only made for the clipboard. The ones before are gone: they
/// were pasted already, or something else was copied since.
pub(crate) fn for_clipboard() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Relaxed);
    std::env::temp_dir()
        .join("memories-clipboard")
        .join(format!("{}-{number}", std::process::id()))
}

/// Makes the folder of [`for_clipboard`] and removes all others beside it.
pub(crate) fn prepare(folder: &Path) -> io::Result<()> {
    if let Some(all) = folder.parent() {
        // Links in it are removed and not followed.
        for old in fs::read_dir(all).into_iter().flatten().flatten() {
            let _ = fs::remove_dir_all(old.path());
        }
    }
    fs::create_dir_all(folder)
}

/// Why nothing may be written there, if so. `folders` are those of the library.
pub(crate) fn refusal<'a>(
    target: &Path,
    photo: &Path,
    mut folders: impl Iterator<Item = &'a Path>,
) -> Option<String> {
    // The same place can have several names.
    let real = |path: &Path| path.canonicalize().ok();
    let Some(target) = real(target) else {
        return Some("the folder for exports is not there".into());
    };
    let inside = folders.any(|folder| real(folder).is_some_and(|f| target.starts_with(f)));
    let beside = photo.parent().and_then(real) == Some(target);
    (inside || beside)
        .then(|| "that folder belongs to the library. Please choose one outside of it".into())
}

/// Longest side as asked for, but never larger than it is.
fn fitted(image: Image, longest: u32) -> Image {
    let now = image.width.max(image.height);
    if longest == 0 || now <= longest {
        return image;
    }
    let side = |pixels: u32| {
        let new = (pixels as u64 * longest as u64 + now as u64 / 2) / now as u64;
        (new as u32).max(1)
    };
    image.shrunk(side(image.width), side(image.height))
}

/// Gives a JPEG file back as it is: compressing its picture again would only lose some of it.
/// Not if less quality is asked for than it has.
/// What the file says about the camera and the place stays in it.
pub(crate) fn write_unchanged(file: &[u8], photo: &Path, how: &Export) -> Result<(), String> {
    save(file, photo, how).map_err(|error| error.to_string())
}

/// Writes one picture. `photo` is the file it comes from, for its name, and `taken` when
/// that was, as the library knows it.
pub(crate) fn write(
    image: Image,
    photo: &Path,
    taken: Option<i64>,
    how: &Export,
) -> Result<(), String> {
    let image = fitted(image, how.longest);
    let taken = taken.map(|taken| {
        let text = crate::clock::time_text(taken).replace('-', ":");
        format!("{text}:{:02}", taken.rem_euclid(60))
    });
    let data = match how.format {
        ExportFormat::Jpeg => encode::jpeg(&image, how.quality, taken.as_deref())?,
        ExportFormat::Png => encode::png(&image)?,
    };
    save(&data, photo, how).map_err(|error| error.to_string())
}

fn save(data: &[u8], photo: &Path, how: &Export) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Relaxed);
    let part = format!(".memories-export-{}-{number}.part", std::process::id());
    let part = how.folder.join(part);
    // Under another name until it is whole.
    let mut file = File::options().write(true).create_new(true).open(&part)?;
    let written = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    let named = written.and_then(|()| name(data, &part, photo, how));
    if !matches!(named, Ok(true)) {
        let _ = fs::remove_file(&part);
    }
    named.map(|_| ())
}

/// Returns `false` if the same picture has one of its names already.
fn name(data: &[u8], part: &Path, photo: &Path, how: &Export) -> io::Result<bool> {
    let stem = photo.file_stem().unwrap_or_default().to_string_lossy();
    let ending = how.format.ending();
    for number in 1..100_000 {
        let name = match number {
            1 => format!("{stem}.{ending}"),
            n => format!("{stem} ({n}).{ending}"),
        };
        let target = how.folder.join(name);
        match name_copy(part, &target) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                let same = |info: fs::Metadata| info.len() == data.len() as u64;
                let same = how.again && target.metadata().is_ok_and(same);
                if same && fs::read(&target)? == data {
                    return Ok(false);
                }
            }
            result => return result.map(|()| true),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn how(folder: &Path, format: ExportFormat, longest: u32) -> Export {
        Export {
            format,
            folder: folder.into(),
            quality: 90,
            longest,
            plain: false,
            again: false,
        }
    }

    #[test]
    fn nothing_is_replaced_and_nothing_is_left_over() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.jpg"), "mine").unwrap();
        for _ in 0..2 {
            let how = how(dir.path(), ExportFormat::Jpeg, 0);
            write(Image::new(30, 20), Path::new("x/a.arw"), None, &how).unwrap();
        }
        let entries = fs::read_dir(dir.path()).unwrap().flatten();
        let mut names: Vec<_> = entries
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["a (2).jpg", "a (3).jpg", "a.jpg"]);
        let first = fs::read_to_string(dir.path().join("a.jpg")).unwrap();
        assert_eq!(first, "mine");
        // After an interruption, it is not written once more.
        let mut how = how(dir.path(), ExportFormat::Jpeg, 0);
        how.again = true;
        write(Image::new(30, 20), Path::new("x/a.arw"), None, &how).unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
    }

    #[test]
    fn sizes_only_shrink_and_keep_their_shape() {
        let size = |longest| {
            let image = fitted(Image::new(300, 200), longest);
            (image.width, image.height)
        };
        assert_eq!(size(0), (300, 200));
        assert_eq!(size(1000), (300, 200));
        assert_eq!(size(150), (150, 100));
        assert_eq!(size(1), (1, 1));
    }

    #[test]
    fn the_library_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        for name in ["photos/deep", "single", "out"] {
            fs::create_dir_all(at(name)).unwrap();
        }
        let folders = [at("photos"), at("gone")];
        let photo = at("single/a.jpg");
        let refused = |target: &str| {
            let folders = folders.iter().map(PathBuf::as_path);
            refusal(&at(target), &photo, folders).is_some()
        };
        assert!(refused("photos") && refused("photos/deep"));
        assert!(refused("single"), "beside a photo");
        assert!(refused("nowhere"));
        assert!(!refused("out"));
    }
}
