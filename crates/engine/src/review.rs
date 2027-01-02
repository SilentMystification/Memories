//! Which files of a picture can go, and which one should stay. Only rules: nothing here
//! opens or moves a file. See "Removing duplicates" in docs/architecture.md.
//!
//! - A file can go only if another one that stays takes its place: an identical one, or
//!   for pictures also one that the search for copies has found to show the same.
//! - A RAW file and one for 3D are never the copy of a picture, so the best of each stays.
//! - A picture and its RAW file go together, and only if that RAW file is there once more.
//! - What is not known for certain stays.

use crate::scene::without_copies;
use memories_catalog::{
    Columns, Condition, FileRecord, Folder, Known, Role, Snapshot, NO_DATE, NO_DEVICE, NO_LOCATION,
};
use memories_core::{FolderId, PhotoId};
use memories_ingest::is_bin;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Pictures with several files for the same, those first that take the most room.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Review {
    pub pictures: Vec<Picture>,
    /// Of all of them the files that are the same as another one, byte by byte.
    pub identical: Vec<Removal>,
    /// Number and size of these, with their RAW files.
    pub identical_savings: (usize, u64),
}

impl Review {
    fn new(pictures: Vec<Picture>) -> Self {
        let mut out = Self::default();
        for picture in &pictures {
            let keep = picture.identical();
            out.identical.extend(picture.removals(&keep));
            let (files, bytes) = picture.savings(&keep);
            out.identical_savings.0 += files;
            out.identical_savings.1 += bytes;
        }
        out.pictures = pictures;
        out
    }
}

impl Review {
    /// All files that would go if the best one of each picture and kind stays.
    pub(crate) fn all_removals(&self) -> Vec<Removal> {
        let pictures = self.pictures.iter();
        let gone = pictures.map(|picture| picture.removals(&picture.proposed()));
        gone.flatten().collect()
    }
}

/// One picture and its files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// The one that is shown comes first.
    pub files: Vec<Version>,
    /// The best for each role.
    best: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub photo: PhotoId,
    pub path: PathBuf,
    /// Its type, or nothing if that is not known.
    pub kind: &'static str,
    pub size: u64,
    /// The RAW file that belongs to it.
    pub raw: Option<RawCopy>,
    pub width: u32,
    pub height: u32,
    /// Camera-local seconds since 1970.
    pub taken: Option<i64>,
    pub device: Option<String>,
    /// It says where it was taken.
    pub located: bool,
    /// Why it has to stay, whatever else there is.
    pub fixed: Option<String>,
    pub(crate) folder: FolderId,
    pub(crate) record: FileRecord,
    role: Role,
    content: u128,
    picture: u64,
    condition: Condition,
    online: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawCopy {
    pub path: PathBuf,
    pub size: u64,
    modified: i64,
    /// 0 if it is not known.
    content: u128,
}

/// A file to remove, as the user has seen it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Removal {
    pub photo: PhotoId,
    pub(crate) content: u128,
}

/// A file as the catalog knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Seen {
    pub path: PathBuf,
    pub size: u64,
    pub modified: i64,
    /// The first half of BLAKE3.
    pub content: u128,
    /// It was looked at, and is not damaged.
    pub good: bool,
}

/// A file that goes, and the one that takes its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pair {
    pub gone: Seen,
    pub kept: Seen,
    /// All bytes have to be the same.
    pub identical: bool,
    /// The one that stays has to be a good picture. Not every RAW file has one in it that
    /// can be decoded, but the copy of a RAW file is always an identical one.
    pub decode: bool,
}

/// What has to be done for one photo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Step {
    pub photo: PhotoId,
    pub folder: FolderId,
    pub record: FileRecord,
    /// The photo, and its RAW file.
    pub pairs: Vec<Pair>,
    /// Gets its groups, keywords and stars.
    pub heir: PhotoId,
    /// Is shown in its place, if it was shown.
    pub shown: Option<PhotoId>,
}

fn seen(content: [u8; 16]) -> u128 {
    u128::from_le_bytes(content)
}

/// What the choice of the best file goes by, the most important first. More is better.
const REASONS: [&str; 9] = [
    "It has the most pixels",
    "It says which camera took it",
    "It says when it was taken",
    "It says where it was taken",
    "It is the original of a phone",
    "Its RAW file is with it",
    "It is beside its RAW or 3D file",
    "It is the largest file, so it was compressed the least",
    "It was in the library first",
];

fn stem(path: &Path) -> (Option<&Path>, String) {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    (path.parent(), name.to_lowercase())
}

impl Version {
    fn pixels(&self) -> u64 {
        self.width as u64 * self.height as u64
    }

    /// It can take the place of another one.
    fn is_sound(&self) -> bool {
        self.online && self.content != 0 && !self.condition.is_bad()
    }

    fn is_identical(&self, other: &Self) -> bool {
        let of = |v: &Self| (v.role, v.content, v.size);
        self.content != 0 && of(self) == of(other)
    }

    fn seen(&self) -> Seen {
        Seen {
            path: self.path.clone(),
            size: self.record.file_size,
            modified: self.record.modified,
            content: self.content,
            good: self.condition == Condition::Good,
        }
    }

    /// Files that go with it.
    pub fn count(&self) -> usize {
        1 + self.raw.is_some() as usize
    }

    /// Of all files that go with it.
    pub fn bytes(&self) -> u64 {
        self.size + self.raw.as_ref().map_or(0, |raw| raw.size)
    }
}

impl RawCopy {
    fn seen(&self) -> Seen {
        Seen {
            path: self.path.clone(),
            size: self.size,
            modified: self.modified,
            content: self.content,
            good: false,
        }
    }
}

impl Picture {
    fn new(files: Vec<Version>) -> Self {
        let mut out = Self {
            files,
            best: Vec::new(),
        };
        for role in [Role::Picture, Role::Raw, Role::Stereo, Role::Video] {
            let of_role = (0..out.files.len()).filter(|&i| out.files[i].role == role);
            let sound = of_role.filter(|&i| out.files[i].is_sound());
            // Of equal ones the first.
            let best = sound.min_by_key(|&i| Reverse(out.merits(i)));
            out.best.extend(best);
        }
        out
    }

    /// See [`REASONS`].
    fn merits(&self, file: usize) -> [u64; REASONS.len()] {
        let v = &self.files[file];
        let place = stem(&v.path);
        let others = self.files.iter().filter(|other| other.role != v.role);
        let beside = others.filter(|other| stem(&other.path) == place).count();
        [
            v.pixels(),
            v.device.is_some().into(),
            v.taken.is_some().into(),
            v.located.into(),
            (v.kind == "HEIC").into(),
            v.raw.is_some().into(),
            beside.min(1) as u64,
            v.size,
            u64::MAX - v.photo.0,
        ]
    }

    /// The file that takes the place of one that goes.
    fn heir(&self, gone: usize, keep: &[bool], identical: bool) -> Option<(usize, bool)> {
        let v = &self.files[gone];
        let kept = || {
            let others = (0..self.files.len()).filter(|&i| i != gone && keep[i]);
            others.filter(|&i| self.files[i].is_sound())
        };
        let best = |a: &usize| Reverse(self.merits(*a));
        let same = kept().filter(|&i| self.files[i].is_identical(v));
        if let Some(same) = same.min_by_key(best) {
            return Some((same, true));
        }
        let alike = kept().filter(|&i| {
            let other = &self.files[i];
            let pictures = [v.role, other.role] == [Role::Picture; 2];
            pictures && v.picture != 0 && v.picture == other.picture
        });
        let alike = alike.min_by_key(best).filter(|_| !identical);
        alike.map(|alike| (alike, false))
    }

    /// The same RAW file at a photo that stays.
    fn raw_heir(&self, raw: &RawCopy, gone: usize, keep: &[bool]) -> Option<Seen> {
        let same =
            |seen: &Seen| raw.content != 0 && (seen.content, seen.size) == (raw.content, raw.size);
        let kept = (0..self.files.len()).filter(|&i| i != gone && keep[i]);
        let kept = kept.map(|i| &self.files[i]).filter(|v| v.online);
        let raws = kept.flat_map(|v| {
            let own = (v.role == Role::Raw).then(|| v.seen());
            own.into_iter().chain(v.raw.as_ref().map(RawCopy::seen))
        });
        raws.into_iter().find(same)
    }

    /// What has to happen for a file to go, or why it cannot. `identical` if only copies
    /// that are the same byte by byte may take its place.
    fn plan(&self, gone: usize, keep: &[bool], identical: bool) -> Result<Step, String> {
        let v = &self.files[gone];
        if let Some(why) = &v.fixed {
            return Err(why.clone());
        }
        let Some((heir, same)) = self.heir(gone, keep, identical) else {
            return Err(match v.role {
                Role::Picture => "No other good file of this picture would stay".into(),
                _ => "No identical copy of it would stay".into(),
            });
        };
        let mut pairs = vec![Pair {
            gone: v.seen(),
            kept: self.files[heir].seen(),
            identical: same,
            decode: matches!(v.role, Role::Picture | Role::Stereo),
        }];
        if let Some(raw) = &v.raw {
            let kept = self.raw_heir(raw, gone, keep);
            pairs.push(Pair {
                gone: raw.seen(),
                kept: kept.ok_or("Its RAW file has no other copy that stays")?,
                identical: true,
                decode: false,
            });
        }
        let shown = (0..self.files.len()).find(|&i| keep[i]);
        Ok(Step {
            photo: v.photo,
            folder: v.folder,
            record: v.record.clone(),
            pairs,
            heir: self.files[heir].photo,
            shown: shown.filter(|_| gone == 0).map(|i| self.files[i].photo),
        })
    }

    /// Keeps more files until everything that goes may go.
    fn settle(&self, mut keep: Vec<bool>, identical: bool) -> Vec<bool> {
        // A file that stays only helps the others, so once is enough.
        for i in 0..keep.len() {
            if !keep[i] && self.plan(i, &keep, identical).is_err() {
                keep[i] = true;
            }
        }
        keep
    }

    /// What only this file knows of those that would stay.
    fn alone_with(&self, file: usize, keep: &[bool]) -> Option<&'static str> {
        type Knows = fn(&Version) -> bool;
        let known: [(Knows, &str); 3] = [
            (|v| v.taken.is_some(), "Only it says when it was taken"),
            (|v| v.device.is_some(), "Only it says which camera took it"),
            (|v| v.located, "Only it says where it was taken"),
        ];
        let others = || (0..self.files.len()).filter(|&i| i != file && keep[i]);
        let lost = known.into_iter().find(|(knows, _)| {
            knows(&self.files[file]) && !others().any(|i| knows(&self.files[i]))
        });
        lost.map(|(_, why)| why)
    }

    /// Larger than the best, but damaged. Somebody may be able to repair it.
    fn is_larger_wreck(&self, file: usize) -> bool {
        let v = &self.files[file];
        let mut best = self.best.iter().map(|&i| &self.files[i]);
        v.condition.is_bad() && best.any(|b| b.role == v.role && b.pixels() < v.pixels())
    }

    /// The versions of the picture from the best to the worst, as a number for each file.
    /// Identical files are the same version. Those that cannot be used come last.
    pub fn ranks(&self) -> Vec<usize> {
        let worth = |i: usize| (self.files[i].is_sound(), self.merits(i));
        let mut order: Vec<usize> = (0..self.files.len()).collect();
        order.sort_by_key(|&i| Reverse(worth(i)));
        let mut out = vec![usize::MAX; order.len()];
        let mut next = 0;
        for i in order {
            if out[i] != usize::MAX {
                continue;
            }
            for (j, rank) in out.iter_mut().enumerate() {
                if j == i || self.files[j].is_identical(&self.files[i]) {
                    *rank = next;
                }
            }
            next += 1;
        }
        out
    }

    /// The file that would stay if only one could.
    pub fn pick(&self) -> Option<usize> {
        let worth = |i: &usize| (self.files[*i].is_sound(), self.merits(*i));
        (0..self.files.len()).min_by_key(|i| Reverse(worth(i)))
    }

    /// In a word, how a file compares with the best one.
    pub fn word(&self, file: usize) -> &'static str {
        let ranks = self.ranks();
        let Some(pick) = self.pick() else { return "" };
        let (own, best) = (&self.files[file], &self.files[pick]);
        match () {
            _ if file == pick => "Best",
            _ if own.condition.is_bad() => "Damaged",
            _ if ranks[file] == ranks[pick] => "Same as the best",
            _ if own.role != best.role => own.kind,
            _ if own.pixels() < best.pixels() => "Smaller",
            _ => "Another version",
        }
    }

    /// Which files should stay.
    pub fn proposed(&self) -> Vec<bool> {
        let mut keep: Vec<bool> = (0..self.files.len())
            .map(|i| self.best.contains(&i) || self.is_larger_wreck(i))
            .collect();
        for i in 0..keep.len() {
            keep[i] = keep[i] || self.alone_with(i, &keep).is_some();
        }
        self.settle(keep, false)
    }

    /// The same if only identical files may go.
    pub fn identical(&self) -> Vec<bool> {
        let count = self.files.len();
        let first = |i: usize| {
            let v = &self.files[i];
            let same = (0..count).filter(|&j| j == i || self.files[j].is_identical(v));
            same.min_by_key(|&j| Reverse(self.merits(j))) == Some(i)
        };
        self.settle((0..count).map(first).collect(), true)
    }

    /// Changes whether a file stays, or tells why that is not possible.
    pub fn toggle(&self, file: usize, keep: &mut [bool]) -> Result<(), String> {
        if !keep[file] {
            keep[file] = true;
            return Ok(());
        }
        keep[file] = false;
        let gone = (0..keep.len()).filter(|&i| !keep[i]);
        let checked = gone.map(|i| self.plan(i, keep, false));
        let result = checked.collect::<Result<Vec<_>, _>>();
        if let Err(why) = result {
            keep[file] = true;
            return Err(why);
        }
        Ok(())
    }

    /// Why a file stays, or why it can go.
    pub fn reason(&self, file: usize, keep: &[bool]) -> String {
        let v = &self.files[file];
        if !keep[file] {
            return match self.plan(file, keep, false) {
                Ok(step) => {
                    let other = self.files.iter().position(|v| v.photo == step.heir);
                    let same = match step.pairs[0].identical {
                        true => "Identical to file",
                        false => "Shows the same as file",
                    };
                    format!("{same} {}", other.unwrap_or(0) + 1)
                }
                Err(why) => why,
            };
        }
        if let Some(why) = &v.fixed {
            return why.clone();
        }
        if self.best.contains(&file) {
            let own = self.merits(file);
            let of_role = (0..self.files.len()).filter(|&i| i != file);
            let of_role = of_role.filter(|&i| self.files[i].role == v.role);
            // Those that go matter more than others that stay.
            let next = of_role.map(|i| (!keep[i], self.merits(i))).max();
            let Some((_, next)) = next else {
                return match v.role {
                    Role::Picture => "The only one of its type".into(),
                    _ => format!("The only {} file", v.kind),
                };
            };
            let why = (0..own.len()).find(|&i| own[i] != next[i]);
            // A better one is damaged, or cannot be used for another reason.
            return match why.filter(|&i| own[i] > next[i]) {
                Some(why) => REASONS[why].into(),
                None => "It is the best one that can be read".into(),
            };
        }
        if self.is_larger_wreck(file) {
            return "Damaged, but larger than the best one".into();
        }
        let mut without = keep.to_vec();
        without[file] = false;
        match self.plan(file, &without, false) {
            Err(why) => why,
            Ok(_) => self.alone_with(file, keep).unwrap_or("You keep it").into(),
        }
    }

    pub fn removals(&self, keep: &[bool]) -> Vec<Removal> {
        let gone = self.files.iter().zip(keep).filter(|(_, keep)| !**keep);
        gone.map(|(v, _)| Removal {
            photo: v.photo,
            content: v.content,
        })
        .collect()
    }

    /// Number and size of the files that go.
    pub fn savings(&self, keep: &[bool]) -> (usize, u64) {
        let gone = self.files.iter().zip(keep).filter(|(_, keep)| !**keep);
        gone.fold((0, 0), |(count, bytes), (v, _)| {
            (count + v.count(), bytes + v.bytes())
        })
    }
}

/// What the catalog knows besides the snapshot.
pub(crate) trait Records {
    /// All files of a folder.
    fn files(&self, folder: FolderId) -> Vec<FileRecord>;
    /// RAW files of photos with this size.
    fn raw_files(&self, size: u64) -> Vec<Known>;
    /// Why nothing in a folder can be moved to the recycle bin.
    fn refuses(&self, folder: &Folder) -> Option<String>;
}

/// Looks at all pictures, or only at the one that a file belongs to.
pub(crate) fn review(snapshot: &Snapshot, records: &dyn Records, only: Option<PhotoId>) -> Review {
    let photos = &snapshot.photos;
    let (_, versions) = without_copies(snapshot, &snapshot.shown());
    let rows = versions.into_values().filter(|rows| {
        let wanted = only.is_none_or(|only| rows.iter().any(|&r| photos.id[r as usize] == only));
        wanted && photos.duplicates(rows.iter().map(|&row| row as usize)) > 1
    });
    let groups: Vec<Vec<u32>> = rows.collect();
    let mut wanted: HashMap<FolderId, Option<String>> = HashMap::new();
    for &row in groups.iter().flatten() {
        let folder = photos.folder[row as usize];
        wanted.entry(folder).or_insert_with(|| {
            let folder = snapshot.folder(folder).filter(|folder| !folder.offline);
            folder.and_then(|folder| records.refuses(folder))
        });
    }
    let files = wanted.keys().flat_map(|folder| records.files(*folder));
    let mut files: HashMap<PhotoId, FileRecord> = files.map(|file| (file.id, file)).collect();
    let mut raws: HashMap<u64, Vec<Known>> = HashMap::new();
    let mut version = |row: usize| {
        let folder = snapshot.folder(photos.folder[row])?;
        let record = files.remove(&photos.id[row]).filter(|r| !r.missing)?;
        let raw = record.raw.as_ref().map(|raw| {
            let known = raws.entry(raw.file_size);
            let known = known.or_insert_with(|| records.raw_files(raw.file_size));
            let own = known.iter().find(|known| known.id == record.id);
            RawCopy {
                path: folder.path.join(&raw.path),
                size: raw.file_size,
                modified: raw.modified,
                content: own.map_or(0, |known| seen(known.hash)),
            }
        });
        let path = folder.path.join(&record.path);
        let in_bin = path.iter().any(|name| name.to_str().is_some_and(is_bin));
        let known = record.file_size == photos.file_size[row];
        let fixed = if folder.offline {
            Some("Its drive is not connected".to_owned())
        } else if photos.content[row] == 0 || !known {
            Some("It was not read completely yet".into())
        } else if in_bin {
            Some("It is in the recycle bin already".into())
        } else if photos.raw_size[row] != 0 && raw.is_none() {
            Some("Its RAW file is in another folder".into())
        } else if raw.as_ref().is_some_and(|raw| raw.content == 0) {
            Some("Its RAW file was not read completely yet".into())
        } else {
            wanted[&folder.id].clone()
        };
        Some(version_of(
            snapshot,
            photos,
            row,
            (path, record, raw),
            folder,
            fixed,
            in_bin,
        ))
    };
    let mut pictures: Vec<Picture> = Vec::new();
    for rows in groups {
        let files: Vec<Version> = rows.iter().filter_map(|&r| version(r as usize)).collect();
        // One of them has changed just now.
        if files.len() == rows.len() {
            pictures.push(Picture::new(files));
        }
    }
    pictures.sort_by_cached_key(|picture| {
        let (_, bytes) = picture.savings(&picture.proposed());
        (Reverse(bytes), picture.files[0].photo)
    });
    Review::new(pictures)
}

fn version_of(
    snapshot: &Snapshot,
    photos: &Columns,
    row: usize,
    (path, record, raw): (PathBuf, FileRecord, Option<RawCopy>),
    folder: &Folder,
    fixed: Option<String>,
    in_bin: bool,
) -> Version {
    let device = Some(photos.device[row]).filter(|device| *device != NO_DEVICE);
    Version {
        photo: photos.id[row],
        path,
        kind: photos.kinds[row][0].name().unwrap_or_default(),
        size: record.file_size,
        raw,
        width: photos.whole(row).0,
        height: photos.whole(row).1,
        taken: Some(photos.taken[row]).filter(|taken| *taken != NO_DATE),
        device: device.and_then(|device| snapshot.device_name(device).map(str::to_owned)),
        located: photos.location[row] != NO_LOCATION,
        fixed,
        folder: folder.id,
        role: photos.kinds[row][0].role(),
        content: photos.content[row],
        picture: photos.picture[row],
        condition: photos.condition[row],
        online: !folder.offline && !in_bin,
        record,
    }
}

/// What has to be done for these files, by what is known now, and why some of them stay.
pub(crate) fn plan(
    review: &Review,
    removals: &[Removal],
    identical: bool,
) -> (Vec<Step>, Vec<String>) {
    let mut wanted: HashMap<PhotoId, u128> = HashMap::new();
    wanted.extend(removals.iter().map(|gone| (gone.photo, gone.content)));
    let (mut steps, mut refused) = (Vec::new(), Vec::new());
    for picture in &review.pictures {
        let files = &picture.files;
        let asked: Vec<Option<u128>> = files.iter().map(|v| wanted.remove(&v.photo)).collect();
        let keep: Vec<bool> = asked.iter().map(Option::is_none).collect();
        for (i, content) in asked.iter().enumerate() {
            let Some(content) = content else { continue };
            let step = match *content == files[i].content {
                true => picture.plan(i, &keep, identical),
                false => Err("It has changed".into()),
            };
            match step {
                Ok(step) => steps.push(step),
                Err(why) => refused.push(format!("{}: {why}", files[i].path.display())),
            }
        }
    }
    let changed = wanted.len();
    refused.extend((0..changed).map(|_| "A file is no duplicate any more".to_owned()));
    (steps, refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(photo: u64, path: &str, content: u128) -> Version {
        let kind = memories_catalog::Kind::of(path);
        Version {
            photo: PhotoId(photo),
            path: path.into(),
            kind: kind.name().unwrap_or_default(),
            size: 1000,
            raw: None,
            width: 400,
            height: 300,
            taken: Some(0),
            device: Some("Camera".into()),
            located: false,
            fixed: None,
            folder: FolderId(1),
            record: FileRecord {
                id: PhotoId(photo),
                path: path.into(),
                raw: None,
                file_size: 1000,
                modified: 0,
                missing: false,
            },
            role: kind.role(),
            content,
            picture: 1,
            condition: Condition::Unknown,
            online: true,
        }
    }

    fn raw(path: &str, content: u128) -> Option<RawCopy> {
        Some(RawCopy {
            path: path.into(),
            size: 5000,
            modified: 0,
            content,
        })
    }

    #[test]
    fn the_best_of_each_role_stays() {
        let picture = Picture::new(vec![
            version(1, "a/1.jpg", 1),
            version(2, "b/1.jpg", 1),
            version(3, "a/1.cr2", 2),
            version(4, "b/1.cr2", 2),
            version(5, "a/1.mpo", 3),
        ]);
        let keep = picture.proposed();
        assert_eq!(keep, [true, false, true, false, true]);
        assert_eq!(picture.identical(), keep);
        assert_eq!(picture.savings(&keep), (2, 2000));
        assert_eq!(picture.reason(1, &keep), "Identical to file 1");
        assert_eq!(picture.reason(4, &keep), "The only MPO file");
        // Not even the user can take the last one of a role.
        for last in [0, 2, 4] {
            let mut changed = keep.clone();
            assert!(picture.toggle(last, &mut changed).is_err());
            assert_eq!(changed, keep);
        }
        // But may take another one, and then the first.
        let mut changed = keep.clone();
        picture.toggle(1, &mut changed).unwrap();
        picture.toggle(0, &mut changed).unwrap();
        assert_eq!(changed, [false, true, true, false, true]);
    }

    #[test]
    fn a_raw_file_is_no_copy_of_another_or_of_a_picture() {
        let files = [(1, "a/1.jpg", 1), (2, "a/1.cr2", 2), (3, "b/1.cr2", 3)];
        let files = files.map(|(photo, path, content)| version(photo, path, content));
        let picture = Picture::new(files.into());
        assert_eq!(picture.proposed(), [true; 3]);
        for file in 0..3 {
            assert!(picture.toggle(file, &mut [true; 3]).is_err());
        }
    }

    #[test]
    fn the_raw_file_of_a_photo_is_never_lost() {
        let mut files = vec![version(1, "a/1.jpg", 1), version(2, "b/1.jpg", 1)];
        // The one with fewer merits has the only RAW file.
        files[1].raw = raw("b/1.cr2", 9);
        files[0].located = true;
        let alone = Picture::new(files.clone());
        assert_eq!(alone.proposed(), [true, true]);
        assert_eq!(alone.identical(), [true, true]);
        assert!(alone.toggle(1, &mut [true; 2]).is_err());
        assert!(alone.reason(1, &[true; 2]).contains("RAW"));

        // Another RAW file is no copy, and one of which nothing is known neither.
        for (content, fixed) in [(8, None), (0, Some("unknown".to_owned()))] {
            files[0].raw = raw("a/1.cr2", content);
            files[0].fixed = fixed;
            let picture = Picture::new(files.clone());
            assert_eq!(picture.proposed(), [true, true]);
        }
        // With the same one, both files go.
        files[0].raw = raw("a/1.cr2", 9);
        files[0].fixed = None;
        let picture = Picture::new(files);
        let keep = picture.proposed();
        assert_eq!(keep, [true, false]);
        assert_eq!(picture.savings(&keep), (2, 6000));
        let review = Review::new(vec![picture.clone()]);
        let (steps, refused) = plan(&review, &picture.removals(&keep), true);
        assert_eq!((steps.len(), refused.len()), (1, 0));
        let gone = steps[0].pairs.iter().map(|pair| pair.gone.path.clone());
        assert_eq!(
            gone.collect::<Vec<_>>(),
            ["b/1.jpg", "b/1.cr2"].map(PathBuf::from)
        );
        assert!(steps[0].pairs.iter().all(|pair| pair.identical));
    }

    #[test]
    fn damaged_offline_and_unread_files_replace_nothing() {
        let changes: [fn(&mut Version); 4] = [
            |v| v.condition = Condition::Damaged,
            |v| v.condition = Condition::Unreadable,
            |v| v.online = false,
            |v| v.content = 0,
        ];
        for change in changes {
            let mut files = vec![version(1, "a/1.jpg", 1), version(2, "b/1.jpg", 1)];
            files[0].width = 800;
            change(&mut files[0]);
            files[1].content = 2;
            let picture = Picture::new(files);
            assert!(picture.proposed()[1], "the good one stays");
            assert!(picture.toggle(1, &mut [true; 2]).is_err());
        }
        // With no good one at all, everything stays.
        let mut files = vec![version(1, "a/1.jpg", 1), version(2, "b/1.jpg", 1)];
        for file in &mut files {
            file.condition = Condition::Damaged;
        }
        let picture = Picture::new(files);
        assert_eq!(picture.proposed(), [true; 2]);
        assert_eq!(picture.identical(), [true; 2]);
        assert!(picture.toggle(0, &mut [true; 2]).is_err());
    }

    #[test]
    fn a_fixed_file_stays() {
        let mut files = vec![version(1, "a/1.jpg", 1), version(2, "b/1.jpg", 1)];
        files[1].fixed = Some("no recycle bin".into());
        let picture = Picture::new(files);
        assert_eq!(picture.proposed(), [true; 2]);
        assert_eq!(picture.identical(), [true; 2]);
        assert_eq!(
            picture.toggle(1, &mut [true; 2]),
            Err("no recycle bin".into())
        );
        assert_eq!(picture.reason(1, &[true; 2]), "no recycle bin");
    }

    #[test]
    fn converted_copies_need_the_search_and_are_never_identical() {
        let mut files = vec![
            version(1, "a/1.jpg", 1),
            version(2, "b/small.png", 2),
            version(3, "c/1.jpg", 3),
        ];
        files[1].width = 100;
        // Joined by its name and time only.
        files[2].picture = 0;
        let picture = Picture::new(files);
        assert_eq!(picture.proposed(), [true, false, true]);
        assert_eq!(picture.identical(), [true; 3]);
        assert_eq!(picture.reason(0, &picture.proposed()), REASONS[0]);
        let review = Review::new(vec![picture.clone()]);
        let removals = picture.removals(&picture.proposed());
        assert_eq!(plan(&review, &removals, false).0.len(), 1);
        let (steps, refused) = plan(&review, &removals, true);
        assert_eq!((steps.len(), refused.len()), (0, 1));
    }

    #[test]
    fn the_only_file_with_a_date_is_proposed_to_stay() {
        let mut files = vec![version(1, "a/1.jpg", 1), version(2, "b/1.jpg", 2)];
        files[0].width = 800;
        files[0].taken = None;
        let picture = Picture::new(files);
        assert_eq!(picture.proposed(), [true, true]);
        assert!(picture.reason(1, &[true; 2]).contains("when"));
        picture.toggle(1, &mut [true; 2]).unwrap();
    }

    #[test]
    fn a_plan_goes_by_what_is_known_now() {
        let files = vec![version(1, "a/1.jpg", 1), version(2, "b/1.jpg", 1)];
        let picture = Picture::new(files.clone());
        let removals = picture.removals(&picture.proposed());
        // It has other contents now.
        let mut changed = files.clone();
        (changed[0].content, changed[1].content) = (2, 2);
        for files in [changed, files[..1].to_vec()] {
            let review = Review::new(vec![Picture::new(files)]);
            let (steps, refused) = plan(&review, &removals, false);
            assert_eq!((steps.len(), refused.len()), (0, 1));
        }
        // Nobody may ask for all files of a picture.
        let review = Review::new(vec![picture.clone()]);
        let all = picture.removals(&[false, false]);
        assert_eq!(plan(&review, &all, false).0, []);
    }

    #[test]
    fn the_position_goes_to_the_next_one() {
        let mut files = vec![
            version(1, "a/1.jpg", 1),
            version(2, "b/1.jpg", 1),
            version(3, "c/1.jpg", 1),
        ];
        files[2].located = true;
        let picture = Picture::new(files);
        let keep = picture.proposed();
        assert_eq!(keep, [false, false, true]);
        let review = Review::new(vec![picture.clone()]);
        let (steps, _) = plan(&review, &picture.removals(&keep), false);
        let shown: Vec<_> = steps.iter().map(|step| step.shown).collect();
        assert_eq!(shown, [Some(PhotoId(3)), None]);
        assert!(steps.iter().all(|step| step.heir == PhotoId(3)));
    }
}
