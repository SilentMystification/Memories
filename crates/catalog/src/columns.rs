use crate::clocks::Clock;
use crate::column::Column;
use crate::edits::AllEdited;
use crate::facts::Facts;
use crate::fields::Fields;
use crate::imports::Imports;
use crate::pairs::Pairs;
use crate::texts::Texts;
use memories_core::{FolderId, PhotoId, Shot};
use std::path::PathBuf;
use std::sync::Arc;

pub const NO_DATE: i64 = i64::MIN;
pub const NO_DEVICE: u32 = u32::MAX;
pub const NO_LOCATION: [i32; 2] = [i32::MIN; 2];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub id: FolderId,
    pub path: PathBuf,
    /// The user can hide a folder without forgetting it.
    pub enabled: bool,
    /// Its drive is not connected. Photos stay visible through their thumbnails.
    pub offline: bool,
    /// Names of the only files in it that belong to the library. `None` for all,
    /// also those in the folders inside.
    pub only: Option<Vec<String>>,
    /// The disk it was on when it was last seen, if that can be recognized.
    pub volume: Option<OnVolume>,
}

/// A place on a disk, whatever drive letter or mount point the disk has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnVolume {
    /// Written on the disk when it was formatted.
    pub id: String,
    /// From the root of the disk. Empty for the root itself.
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: u32,
    pub name: String,
}

/// What is known about the state of a photo file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Condition {
    #[default]
    Unknown,
    Good,
    /// Shows something, but not all of the picture.
    Damaged,
    Unreadable,
}

impl Condition {
    pub fn is_bad(self) -> bool {
        self >= Self::Damaged
    }

    pub(crate) fn from_number(number: i64) -> Self {
        match number {
            1 => Self::Good,
            2 => Self::Damaged,
            3 => Self::Unreadable,
            _ => Self::Unknown,
        }
    }
}

/// The types of files that there are, as people know them. Never stored, so the order can
/// change.
const KINDS: &[&str] = &[
    "JPG", "PNG", "HEIC", "MPO", "3FR", "ARW", "CR2", "CR3", "DNG", "ERF", "NEF", "NRW", "ORF",
    "PEF", "RAF", "RAW", "RW2", "SRW", "RWL", "GPR", "SR2", "SRF", "KDC", "DCR", "MEF", "FFF",
    "IIQ", "MOS", "MRW", "CRW", "X3F", "MP4", "M4V", "MOV", "3GP", "AVI", "MTS", "MKV", "WEBM",
    "WMV", "MPG", "VOB", "MOD", "TOD", "FLV", "OGV", "DV", "INSV", "TIF", "WEBP", "GIF", "BMP",
    "TGA", "ICO", "PNM", "QOI", "DDS", "HDR", "EXR", "FF", "AVIF", "JXL", "JP2", "PSD", "SVG",
    "PDF",
];

/// Those of them that are what the sensor saw.
const RAW: &[&str] = &[
    "3FR", "ARW", "CR2", "CR3", "DNG", "ERF", "NEF", "NRW", "ORF", "PEF", "RAF", "RAW", "RW2",
    "SRW", "RWL", "GPR", "SR2", "SRF", "KDC", "DCR", "MEF", "FFF", "IIQ", "MOS", "MRW", "CRW",
    "X3F",
];

/// A number for the name of a file, without its folder, its type and the case of letters.
/// Files of one shot have the same, and very few others do. Never stored.
pub fn shot_name(path: &str) -> u32 {
    let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
    let name = name.rsplit_once('.').map_or(name, |(name, _)| name);
    name.bytes().fold(0x811C_9DC5, |hash: u32, byte| {
        (hash ^ byte.to_ascii_lowercase() as u32).wrapping_mul(0x0100_0193)
    })
}

/// What a file is for. Two files of one shot are duplicates only if they have the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Picture,
    Raw,
    /// For 3D, with a picture for each eye.
    Stereo,
    /// Never belongs to a photo, whatever its name is.
    Video,
}

impl Role {
    pub const COUNT: usize = 4;
}

/// Type of a file, by its name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Kind(u8);

impl Kind {
    pub fn of(path: &str) -> Self {
        let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
        let is = |name: &str| extension.eq_ignore_ascii_case(name);
        let same = [
            ("JPEG", "JPG"),
            ("HEIF", "HEIC"),
            ("HIF", "HEIC"),
            ("TIFF", "TIF"),
            ("JPE", "JPG"),
            ("SVGZ", "SVG"),
            ("ASF", "WMV"),
            ("MPEG", "MPG"),
            ("M2V", "MPG"),
            ("J2K", "JP2"),
            ("PSB", "PSD"),
            ("JFIF", "JPG"),
            ("DIB", "BMP"),
            ("PPM", "PNM"),
            ("PGM", "PNM"),
            ("PBM", "PNM"),
            ("3G2", "3GP"),
            ("M2TS", "MTS"),
        ];
        let usual = same.iter().find(|(other, _)| is(other));
        let found = KINDS.iter().position(|name| match usual {
            Some((_, usual)) => name == usual,
            None => is(name),
        });
        Self(found.map_or(0, |i| i as u8 + 1))
    }

    pub fn role(self) -> Role {
        match self.name() {
            Some("MPO") => Role::Stereo,
            Some(
                "MP4" | "M4V" | "MOV" | "3GP" | "AVI" | "MTS" | "MKV" | "WEBM" | "WMV" | "MPG"
                | "VOB" | "MOD" | "TOD" | "FLV" | "OGV" | "DV" | "INSV",
            ) => Role::Video,
            Some(name) if RAW.contains(&name) => Role::Raw,
            _ => Role::Picture,
        }
    }

    /// `None` if it is not known, or if there is no file.
    pub fn name(self) -> Option<&'static str> {
        KINDS.get((self.0 as usize).checked_sub(1)?).copied()
    }
}

/// One entry per photo in every column, sorted by photo ID.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Columns {
    pub id: Column<PhotoId>,
    pub folder: Column<FolderId>,
    /// Camera-local seconds since 1970, or [`NO_DATE`].
    pub taken: Column<i64>,
    /// [`Device::id`], or [`NO_DEVICE`].
    pub device: Column<u32>,
    /// Latitude and longitude in millionths of a degree, or [`NO_LOCATION`].
    pub location: Column<[i32; 2]>,
    /// Size as displayed, after applying orientation and what the user changed. That of the
    /// file is [`Columns::whole`].
    pub width: Column<u32>,
    pub height: Column<u32>,
    /// Changes whenever the photo file changes.
    pub source_key: Column<u64>,
    /// Content hash of the file, or 0 while it is unknown. Identical files have
    /// the same.
    pub content: Column<u128>,
    pub file_size: Column<u64>,
    /// Size of the RAW file that belongs to it, or 0 without one.
    pub raw_size: Column<u64>,
    /// Milliseconds that a video lasts, or 0 if this is none or nobody knows.
    pub duration: Column<u32>,
    /// Type of the file, and of the RAW file that belongs to it.
    pub kinds: Column<[Kind; 2]>,
    /// See [`shot_name`].
    pub name: Column<u32>,
    /// Describes the picture for finding converted copies, or 0 if unknown.
    pub fingerprint: Column<u128>,
    /// The first photo of the set of copies this one belongs to, or 0.
    pub picture: Column<u64>,
    pub condition: Column<Condition>,
    /// The file was gone at the last scan.
    pub missing: Column<bool>,
    /// See [`crate::Import::id`].
    pub import: Column<u32>,
    /// When the file was made, in the time of this computer, or [`NO_DATE`].
    pub created: Column<i64>,
    /// See [`crate::directory_key`].
    pub directory: Column<i64>,
    pub directories: crate::Directories,
    pub shot: Column<Shot>,
    /// The number of a lens in [`crate::Snapshot::lenses`], or 0.
    pub lens: Column<u32>,
    /// Photos that the user changed.
    pub edited: AllEdited,
    /// What the user has said about photos. It is in `device` and `taken` already.
    pub facts: Facts,
    /// Photos that may be the same picture, or of which the user said it.
    pub pairs: Pairs,
    /// What the user has written about photos.
    pub notes: Texts,
    /// Faces that were found, if the user wants that.
    pub faces: crate::Faces,
    /// What other programs have written into the files.
    pub captions: Texts,
    /// The directory that a photo came from, if the program has copied or moved it.
    pub origins: Texts,
    /// Photos whose location is only a guess, and how fine. The engine fills it in; the catalog
    /// has none.
    pub guessed: std::collections::HashMap<PhotoId, crate::Finest>,
}

pub(crate) struct Row {
    pub id: PhotoId,
    pub folder: FolderId,
    pub taken: i64,
    pub device: u32,
    pub location: [i32; 2],
    pub width: u32,
    pub height: u32,
    pub source_key: u64,
    pub content: u128,
    pub file_size: u64,
    pub raw_size: u64,
    pub duration: u32,
    pub kinds: [Kind; 2],
    pub name: u32,
    pub fingerprint: u128,
    pub picture: u64,
    pub condition: Condition,
    pub missing: bool,
    pub import: u32,
    pub shot: Shot,
    pub lens: u32,
    /// Where it is inside its folder, see [`crate::directory_key`].
    pub directory: String,
}

impl Columns {
    /// How many files of a picture are for the same. A RAW file beside a JPEG makes no
    /// duplicate, and two of each are two, not four.
    pub fn duplicates(&self, rows: impl Iterator<Item = usize>) -> u32 {
        let mut counts = [0; Role::COUNT];
        rows.for_each(|row| counts[self.kinds[row][0].role() as usize] += 1);
        counts.into_iter().max().unwrap_or(0)
    }

    /// Whether the file is a video, by its name.
    pub fn is_video(&self, row: usize) -> bool {
        self.kinds[row][0].role() == Role::Video
    }

    pub fn len(&self) -> usize {
        self.id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.id.is_empty()
    }

    pub fn position(&self, photo: PhotoId) -> Option<usize> {
        self.id.binary_search(&photo).ok()
    }

    /// Replaces a photo or appends a new one, whose ID is always the highest.
    pub(crate) fn put(&mut self, mut row: Row) {
        let fact = self.fact(row.id);
        row.device = fact.device.unwrap_or(row.device);
        row.taken = fact.taken.unwrap_or(row.taken);
        row.lens = fact.lens.unwrap_or(row.lens);
        row.location = fact.place.unwrap_or(row.location);
        match self.position(row.id) {
            Some(i) => {
                self.folder.set(i, row.folder);
                self.taken.set(i, row.taken);
                self.device.set(i, row.device);
                self.location.set(i, row.location);
                self.set_whole(i, (row.width, row.height));
                self.source_key.set(i, row.source_key);
                self.content.set(i, row.content);
                self.file_size.set(i, row.file_size);
                self.raw_size.set(i, row.raw_size);
                self.duration.set(i, row.duration);
                self.kinds.set(i, row.kinds);
                self.name.set(i, row.name);
                self.fingerprint.set(i, row.fingerprint);
                self.picture.set(i, row.picture);
                self.condition.set(i, row.condition);
                self.missing.set(i, row.missing);
                self.import.set(i, row.import);
                self.shot.set(i, row.shot);
                self.lens.set(i, row.lens);
                self.place(i, row.folder, &row.directory);
            }
            None => {
                debug_assert!(self.id.last().is_none_or(|&last| last < row.id));
                self.id.push(row.id);
                self.folder.push(row.folder);
                self.taken.push(row.taken);
                self.device.push(row.device);
                self.location.push(row.location);
                self.width.push(row.width);
                self.height.push(row.height);
                self.source_key.push(row.source_key);
                self.content.push(row.content);
                self.file_size.push(row.file_size);
                self.raw_size.push(row.raw_size);
                self.duration.push(row.duration);
                self.kinds.push(row.kinds);
                self.name.push(row.name);
                self.fingerprint.push(row.fingerprint);
                self.picture.push(row.picture);
                self.condition.push(row.condition);
                self.missing.push(row.missing);
                self.import.push(row.import);
                self.created.push(NO_DATE);
                self.shot.push(row.shot);
                self.lens.push(row.lens);
                self.directory.push(0);
                self.place(self.len() - 1, row.folder, &row.directory);
            }
        }
    }

    pub(crate) fn remove_folder(&mut self, folder: FolderId) {
        let keep: Vec<bool> = self.folder.iter().map(|&f| f != folder).collect();
        // Nothing of it was there.
        if keep.iter().all(|keep| *keep) {
            return;
        }
        fn filter<T: Copy>(column: &mut Column<T>, keep: &[bool]) {
            column.retain(|i| keep[i]);
        }
        let ids = self.id.clone();
        let gone = |photo: &PhotoId| ids.binary_search(photo).is_ok_and(|i| !keep[i]);
        if self.edited.keys().any(gone) {
            let mut left = (*self.edited).clone();
            left.retain(|photo, _| !gone(photo));
            self.edited = Arc::new(left);
        }
        if self.facts.keys().any(gone) {
            let mut left = (*self.facts).clone();
            left.retain(|photo, _| !gone(photo));
            self.facts = Arc::new(left);
        }
        if self.faces.values().any(|face| gone(&face.photo)) {
            Arc::make_mut(&mut self.faces).retain(|_, face| !gone(&face.photo));
        }
        for texts in [&mut self.notes, &mut self.captions, &mut self.origins] {
            if texts.keys().any(gone) {
                Arc::make_mut(texts).retain(|photo, _| !gone(photo));
            }
        }
        if self.pairs.keys().any(|(a, b)| gone(a) || gone(b)) {
            let mut left = (*self.pairs).clone();
            left.retain(|(a, b), _| !gone(a) && !gone(b));
            self.pairs = Arc::new(left);
        }
        filter(&mut self.id, &keep);
        filter(&mut self.folder, &keep);
        filter(&mut self.taken, &keep);
        filter(&mut self.device, &keep);
        filter(&mut self.location, &keep);
        filter(&mut self.width, &keep);
        filter(&mut self.height, &keep);
        filter(&mut self.source_key, &keep);
        filter(&mut self.content, &keep);
        filter(&mut self.file_size, &keep);
        filter(&mut self.raw_size, &keep);
        filter(&mut self.duration, &keep);
        filter(&mut self.kinds, &keep);
        filter(&mut self.name, &keep);
        filter(&mut self.fingerprint, &keep);
        filter(&mut self.picture, &keep);
        filter(&mut self.condition, &keep);
        filter(&mut self.missing, &keep);
        filter(&mut self.import, &keep);
        filter(&mut self.created, &keep);
        filter(&mut self.directory, &keep);
        filter(&mut self.shot, &keep);
        filter(&mut self.lens, &keep);
    }
}

/// The whole catalog at one moment. Cheap to clone.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// Increases with every published change.
    pub version: u64,
    pub folders: Arc<Vec<Folder>>,
    pub devices: Arc<Vec<Device>>,
    /// By name and number, like the devices.
    pub lenses: Arc<Vec<Device>>,
    pub photos: Arc<Columns>,
    pub fields: Arc<Fields>,
    /// The times in `photos` are corrected by these already.
    pub clocks: Arc<Vec<Clock>>,
    /// All of them, by their number.
    pub imports: Imports,
}

impl Snapshot {
    /// Positions of the photos to show: present, and in an enabled folder.
    /// Photos in offline folders are included.
    pub fn shown(&self) -> Vec<u32> {
        let mut enabled: Vec<FolderId> = self
            .folders
            .iter()
            .filter(|f| f.enabled)
            .map(|f| f.id)
            .collect();
        enabled.sort_unstable();
        let photos = &self.photos;
        (0..photos.len())
            .filter(|&i| !photos.missing[i] && enabled.binary_search(&photos.folder[i]).is_ok())
            .map(|i| i as u32)
            .collect()
    }

    pub fn folder(&self, id: FolderId) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }

    pub fn device_name(&self, id: u32) -> Option<&str> {
        let i = self.devices.binary_search_by_key(&id, |d| d.id).ok()?;
        Some(&self.devices[i].name)
    }
}
