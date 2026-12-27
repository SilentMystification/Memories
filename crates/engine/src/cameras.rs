//! Cameras and memory cards that are connected, and what came from them before.
//!
//! A device is known again by what formatting wrote on it, as folders on other disks are. For
//! each one there is a list of the files that were copied, in our own folder: so nothing comes
//! back that the user has removed from the library, and a card without news is left alone.
//! Nothing is ever changed on the device.

use crate::volumes::Volume;
use memories_ingest::{is_photo, modified};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// Where cameras put photos and videos, on Sony cameras also in the later ones. Each folder is
/// copied with its own name.
const FOLDERS: [&str; 5] = [
    "DCIM",
    "MP_ROOT",
    "PRIVATE/M4ROOT",
    "PRIVATE/AVCHD",
    "AVCHD",
];
const LISTS: &str = "cameras";
/// Folders inside each other. Cameras need three.
const DEEPEST: usize = 8;
/// More files than this are not from a camera.
const MOST_FILES: usize = 200_000;

/// A camera or a memory card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Camera {
    pub id: String,
    /// As the system shows it.
    pub name: String,
    pub folders: Vec<PathBuf>,
}

/// What the user wants from a device that is known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraRule {
    pub id: String,
    pub name: String,
    /// Copy what is new whenever it is connected. Otherwise it is ignored.
    pub always: bool,
}

/// The device, if it looks like one of a camera.
pub(crate) fn of(volume: &Volume) -> Option<Camera> {
    let id = volume.id.clone().filter(|_| volume.removable)?;
    let there = FOLDERS.iter().map(|folder| volume.root.join(folder));
    let folders: Vec<PathBuf> = there.filter(|folder| folder.is_dir()).collect();
    (!folders.is_empty()).then(|| Camera {
        id,
        name: volume.name.clone(),
        folders,
    })
}

/// A file as it is on the device: its place there, size and time.
type Seen = (String, u64, i64);

/// The files that were copied from a device.
#[derive(Debug, Default)]
pub(crate) struct Copied(HashSet<Seen>);

fn list_of(data: &Path, id: &str) -> PathBuf {
    let name = blake3::hash(id.as_bytes()).to_hex();
    data.join(LISTS).join(format!("{}.txt", &name[..24]))
}

fn seen(folder: &Path, file: &Path) -> io::Result<Seen> {
    let info = file.metadata()?;
    let place = file.strip_prefix(folder.parent().unwrap_or(folder));
    let place = place
        .unwrap_or(file)
        .to_string_lossy()
        .replace(['\n', '\r'], " ");
    // Windows takes both, so the same file can come with either of them.
    let place = match cfg!(windows) {
        true => place.replace('\\', "/"),
        false => place,
    };
    Ok((place, info.len(), modified(&info)))
}

impl Copied {
    pub fn read(data: &Path, id: &str) -> Self {
        let Ok(file) = File::open(list_of(data, id)) else {
            return Self::default();
        };
        let line = |line: String| {
            let mut parts = line.splitn(3, ' ');
            let (size, time) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
            Some((parts.next()?.to_owned(), size, time))
        };
        let lines = BufReader::new(file).lines().map_while(Result::ok);
        Self(lines.filter_map(line).collect())
    }

    /// Whether a file at this place on the device, of this size and time, was copied.
    pub fn contains(&self, place: &str, size: u64, time: i64) -> bool {
        self.0.contains(&(place.to_owned(), size, time))
    }

    pub fn has(&self, camera: &Camera, file: &Path) -> bool {
        let folder = camera
            .folders
            .iter()
            .find(|folder| file.starts_with(folder));
        folder
            .and_then(|folder| seen(folder, file).ok())
            .is_some_and(|seen| self.0.contains(&seen))
    }
}

/// Notes files that are in the library now.
pub(crate) fn note<'a>(
    data: &Path,
    camera: &Camera,
    files: impl Iterator<Item = &'a Path>,
) -> io::Result<()> {
    let mut text = String::new();
    for file in files {
        let Some(folder) = camera
            .folders
            .iter()
            .find(|folder| file.starts_with(folder))
        else {
            continue;
        };
        let (place, size, time) = seen(folder, file)?;
        text += &format!("{size} {time} {place}\n");
    }
    // Several photos are copied at the same time.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let list = list_of(data, &camera.id);
    fs::create_dir_all(data.join(LISTS))?;
    let mut file = File::options().create(true).append(true).open(list)?;
    file.write_all(text.as_bytes())
}

/// Counts the photos and videos that were not copied yet.
pub(crate) fn count_new(data: &Path, camera: &Camera, cancelled: &dyn Fn() -> bool) -> usize {
    let copied = Copied::read(data, &camera.id);
    let mut pending: Vec<(PathBuf, usize)> =
        camera.folders.iter().map(|f| (f.clone(), 0)).collect();
    let (mut count, mut all) = (0, 0);
    while let Some((folder, depth)) = pending.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            all += 1;
            if cancelled() || all > MOST_FILES {
                return count;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            match entry.file_type() {
                _ if name.starts_with('.') => {}
                Ok(kind) if kind.is_dir() && depth < DEEPEST => {
                    pending.push((entry.path(), depth + 1));
                }
                Ok(kind) if kind.is_file() && is_photo(&name) => {
                    count += !copied.has(camera, &entry.path()) as usize;
                }
                _ => {}
            }
        }
    }
    count
}

/// The camera that a file is on.
pub(crate) fn around<'a>(cameras: &'a [Camera], file: &Path) -> Option<&'a Camera> {
    let on_it = |camera: &&Camera| camera.folders.iter().any(|f| file.starts_with(f));
    cameras.iter().find(on_it)
}

/// Rules as text for the settings, one in each line.
pub(crate) fn rules_text(rules: &[CameraRule]) -> String {
    let clean = |text: &str| text.replace(['\t', '\n', '\r'], " ");
    let line = |rule: &CameraRule| {
        let what = if rule.always { "always" } else { "ignore" };
        format!("{what}\t{}\t{}", clean(&rule.id), clean(&rule.name))
    };
    rules.iter().map(line).collect::<Vec<_>>().join("\n")
}

pub(crate) fn read_rules(text: &str) -> Vec<CameraRule> {
    let rule = |line: &str| {
        let mut parts = line.split('\t');
        let always = match parts.next()? {
            "always" => true,
            "ignore" => false,
            _ => return None,
        };
        Some(CameraRule {
            always,
            id: parts.next()?.to_owned(),
            name: parts.next()?.to_owned(),
        })
    };
    text.lines().filter_map(rule).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_removable_devices_with_folders_of_a_camera_count() {
        let dir = tempfile::tempdir().unwrap();
        let mut volume = Volume {
            id: Some("card".into()),
            root: dir.path().into(),
            name: "SONY".into(),
            removable: true,
        };
        assert_eq!(of(&volume), None);
        fs::create_dir_all(dir.path().join("DCIM/100MSDCF")).unwrap();
        fs::create_dir_all(dir.path().join("PRIVATE/M4ROOT/CLIP")).unwrap();
        let camera = of(&volume).unwrap();
        assert_eq!((camera.name.as_str(), camera.folders.len()), ("SONY", 2));
        volume.removable = false;
        assert_eq!(of(&volume), None, "a disk that stays");
        (volume.removable, volume.id) = (true, None);
        assert_eq!(of(&volume), None, "nothing to know it by");
    }

    #[test]
    fn what_was_copied_is_known_again() {
        let dir = tempfile::tempdir().unwrap();
        let (card, data) = (dir.path().join("card"), dir.path().join("data"));
        let folder = card.join("DCIM/100MSDCF");
        fs::create_dir_all(&folder).unwrap();
        for name in ["a.jpg", "b.arw", "c d.jpg", "notes.txt", ".hidden.jpg"] {
            fs::write(folder.join(name), name).unwrap();
        }
        let camera = Camera {
            id: "a/b:c".into(),
            name: "SONY".into(),
            folders: vec![card.join("DCIM")],
        };
        let count = || count_new(&data, &camera, &|| false);
        assert_eq!(count(), 3);
        let files = [
            folder.join("a.jpg"),
            card.join("DCIM").join("100MSDCF").join("c d.jpg"),
        ];
        note(&data, &camera, files.iter().map(PathBuf::as_path)).unwrap();
        assert_eq!(count(), 1);
        // The camera has begun to count anew, or another card was put in.
        fs::write(folder.join("a.jpg"), "another photo").unwrap();
        assert_eq!(count(), 2);
        let other = Camera {
            id: "other".into(),
            ..camera.clone()
        };
        assert_eq!(count_new(&data, &other, &|| false), 3);
    }

    #[test]
    fn rules_are_saved() {
        let rule = |id: &str, always| CameraRule {
            id: id.into(),
            name: format!("Card {id}"),
            always,
        };
        let rules = [rule("exFAT:1234", true), rule("x", false)];
        assert_eq!(read_rules(&rules_text(&rules)), rules);
        assert_eq!(read_rules("what\tis\tthis\nalways"), []);
    }
}
