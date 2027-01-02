//! What the user has asked for and is not done yet, in a small file beside the catalog, so
//! that it goes on after a crash, when the app was closed, or when a disk is back.
//!
//! What only makes copies, and moves into the library, goes on by itself at the next start.
//! What changes or removes files of the user goes on then only if the user says so: see
//! `coordinator/paused.rs`.
//!
//! Only these need this. Everything else starts from what is in
//! the catalog: folders are looked through again at every start, and files that were not
//! read and thumbnails that were not made are found by that.
//!
//! Not in the catalog itself, because a backup of it may be put back much later, and must
//! not start to move photos then. All steps can be repeated: what is there already is
//! recognized by its contents.

use crate::bring::Bring;
use crate::export::{Export, ExportFormat};
use crate::reach::Need;
use crate::Alone;
use memories_catalog::OnVolume;
use memories_core::{FolderId, PhotoId};
use memories_log::warn;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FILE: &str = "unfinished.txt";
const HEAD: &str = "memories: unfinished work, version 1";
/// Millions of photos fit into this.
const LARGEST: u64 = 64 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    Bring(Vec<PathBuf>, Bring, PathBuf),
    Export(Vec<PhotoId>, Export),
    /// Duplicates on their way to the recycle bin. `true` if only identical ones may go.
    Remove(Vec<Going>, bool),
    /// Files without a copy, into a folder on a second disk.
    Copy(PathBuf, Arc<Vec<Alone>>),
    /// Dates into files.
    Times(Vec<(PhotoId, i64)>),
    /// The dates that were in files before.
    OldTimes,
    /// What the user said, beside these photos. `true` if files of other programs are added to.
    SideFiles(Vec<PhotoId>, bool),
    /// Takes those back.
    NoSideFiles,
}

impl Asked {
    /// Files of the user are changed or removed by it.
    pub fn changes_files(&self) -> bool {
        !matches!(self, Self::Bring(..) | Self::Export(..) | Self::Copy(..))
    }

    /// Files and folders that it needs, besides those of the library.
    pub fn places(&self) -> Vec<Need> {
        match self {
            Self::Bring(_, Bring::Reference, _) => Vec::new(),
            Self::Bring(paths, _, into) => {
                let from = paths.iter().map(|path| Need::new(path, false));
                from.chain([Need::new(into, true)]).collect()
            }
            Self::Export(_, how) => vec![Need::new(&how.folder, true)],
            Self::Copy(folder, _) => vec![Need::new(folder, true)],
            _ => Vec::new(),
        }
    }

    /// Photos or files that are left, or 0 if that is not known.
    pub fn left(&self) -> usize {
        match self {
            Self::Bring(..) | Self::OldTimes | Self::NoSideFiles => 0,
            Self::Export(photos, _) | Self::SideFiles(photos, _) => photos.len(),
            Self::Remove(files, _) => files.len(),
            Self::Copy(_, files) => files.len(),
            Self::Times(all) => all.len(),
        }
    }

    /// Its disk has another letter or mount point now.
    pub fn moved(&mut self, moves: &[(PathBuf, PathBuf)]) {
        match self {
            Self::Bring(paths, _, into) => {
                paths.iter_mut().for_each(|path| moved(path, moves));
                moved(into, moves);
            }
            Self::Export(_, how) => moved(&mut how.folder, moves),
            Self::Copy(folder, files) => {
                moved(folder, moves);
                let files = Arc::make_mut(files).iter_mut();
                files.for_each(|own| moved(&mut own.file, moves));
            }
            _ => {}
        }
    }
}

/// Each move is from where it was to where it is now.
fn moved(path: &mut PathBuf, moves: &[(PathBuf, PathBuf)]) {
    for (from, to) in moves {
        if let Ok(rest) = path.strip_prefix(from) {
            // Joining nothing would add a separator.
            *path = match rest.as_os_str().is_empty() {
                true => to.clone(),
                false => to.join(rest),
            };
            return;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Going {
    pub photo: PhotoId,
    /// Is shown in its place, if it was shown.
    pub shown: Option<PhotoId>,
    pub folder: FolderId,
    /// Relative to the folder, as the catalog has it.
    pub path: String,
    /// As the user has seen it. Older versions did not write it.
    pub content: Option<u128>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub id: u32,
    /// The process that has started it. Its number is in the names of files that it may
    /// have left incomplete.
    pub process: u32,
    pub task: Asked,
    /// What it needs, and on which disks that is as far as it is known.
    pub places: Vec<Need>,
}

pub(crate) struct Unfinished {
    path: PathBuf,
    entries: Vec<Entry>,
    last_id: u32,
}

impl Unfinished {
    /// Reads what an earlier process has left.
    pub fn open(library: &Path) -> Self {
        let path = library.join(FILE);
        let entries = match read(&path) {
            Ok(text) => parse(&text),
            Err(error) => {
                if error.kind() != ErrorKind::NotFound {
                    warn!("unfinished work cannot be read: {error}");
                }
                Vec::new()
            }
        };
        Self {
            last_id: entries.len() as u32,
            path,
            entries,
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Returns a number for [`Self::done`].
    pub fn add(&mut self, task: Asked) -> u32 {
        self.last_id += 1;
        self.entries.push(Entry {
            id: self.last_id,
            process: std::process::id(),
            places: task.places(),
            task,
        });
        self.save();
        self.last_id
    }

    fn entry(&mut self, id: u32) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|entry| entry.id == id)
    }

    pub fn places(&self, id: u32) -> Vec<Need> {
        let entry = self.entries.iter().find(|entry| entry.id == id);
        entry.map_or_else(Vec::new, |entry| entry.places.clone())
    }

    /// The disks of its places are known now.
    pub fn found(&mut self, id: u32, places: Vec<Need>) {
        if let Some(entry) = self.entry(id).filter(|entry| entry.places != places) {
            entry.places = places;
            self.save();
        }
    }

    /// Only this is left of it.
    pub fn change(&mut self, id: u32, task: Asked) {
        if let Some(entry) = self.entry(id) {
            let mut places = task.places();
            for place in &mut places {
                let known = entry.places.iter().find(|own| own.path == place.path);
                place.disk = known.and_then(|own| own.disk.clone());
            }
            (entry.task, entry.places) = (task, places);
            self.save();
        }
    }

    pub fn done(&mut self, id: u32) {
        self.entries.retain(|entry| entry.id != id);
        self.save();
    }

    /// These photos of an export are left.
    pub fn left(&mut self, id: u32, photos: Vec<PhotoId>) {
        let task = self.entry(id).map(|entry| &mut entry.task);
        if let Some(Asked::Export(old, _)) = task {
            *old = photos;
            self.save();
        }
    }

    /// Without it the work goes on all the same, only not after a crash.
    fn save(&self) {
        let result = if self.entries.is_empty() {
            match fs::remove_file(&self.path) {
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
                result => result,
            }
        } else {
            let part = self.path.with_extension("part");
            let written = File::create(&part).and_then(|mut file| {
                file.write_all(write(&self.entries).as_bytes())?;
                file.sync_all()
            });
            written.and_then(|()| fs::rename(&part, &self.path))
        };
        if let Err(error) = result {
            warn!("unfinished work cannot be noted: {error}");
        }
    }
}

fn read(path: &Path) -> std::io::Result<String> {
    let mut text = String::new();
    File::open(path)?.take(LARGEST).read_to_string(&mut text)?;
    Ok(text)
}

/// A path in one line. `None` if it is not Unicode, which the catalog cannot store either.
pub(crate) fn line(path: &Path) -> Option<String> {
    let text = path.to_str()?.replace('%', "%25");
    Some(text.replace('\n', "%0A").replace('\r', "%0D"))
}

pub(crate) fn path(line: &str) -> PathBuf {
    let text = line.replace("%0A", "\n").replace("%0D", "\r");
    text.replace("%25", "%").into()
}

fn write(entries: &[Entry]) -> String {
    let mut out = format!("{HEAD}\n");
    for entry in entries {
        let (process, task) = (entry.process, &entry.task);
        let into = match task {
            Asked::Bring(_, _, into) | Asked::Copy(into, _) => into,
            Asked::Export(_, how) => &how.folder,
            _ => Path::new(""),
        };
        let Some(into) = line(into) else { continue };
        match task {
            Asked::Remove(files, identical) => {
                out += &format!("remove {process} {}\n", *identical as u8);
                for file in files {
                    let Some(path) = line(Path::new(&file.path)) else {
                        continue;
                    };
                    let shown = file.shown.map_or(0, |photo| photo.0);
                    let (photo, folder) = (file.photo.0, file.folder.0);
                    out += &format!("file {photo} {shown} {folder} {path}\n");
                    if let Some(content) = file.content {
                        out += &format!("content {content:x}\n");
                    }
                }
            }
            Asked::Copy(_, files) => {
                out += &format!("second {process}\ninto {into}\n");
                for own in files.iter() {
                    if let Some((file, to)) = line(&own.file).zip(line(&own.to)) {
                        out += &format!("from {file}\nto {to}\n");
                    }
                }
            }
            Asked::Times(all) => {
                out += &format!("dates {process}\n");
                for (photo, taken) in all {
                    out += &format!("date {} {taken}\n", photo.0);
                }
            }
            Asked::SideFiles(photos, add) => {
                out += &format!("beside {process} {}\n", *add as u8);
                for photo in photos {
                    out += &format!("photo {}\n", photo.0);
                }
            }
            Asked::OldTimes => out += &format!("undates {process}\n"),
            Asked::NoSideFiles => out += &format!("unbeside {process}\n"),
            Asked::Bring(paths, how, _) => {
                let how = match how {
                    Bring::Reference => "show",
                    Bring::Copy => "copy",
                    Bring::Camera => "camera",
                    Bring::Move => "move",
                    Bring::Gather => "gather",
                };
                out += &format!("{how} {process}\ninto {into}\n");
                for path in paths.iter().filter_map(|path| line(path)) {
                    out += &format!("from {path}\n");
                }
            }
            Asked::Export(photos, how) => {
                let format = match how.format {
                    ExportFormat::Jpeg => "jpeg",
                    ExportFormat::Png => "png",
                };
                let (quality, longest, plain) = (how.quality, how.longest, how.plain as u8);
                out += &format!("{format} {process} {quality} {longest} {plain}\ninto {into}\n");
                for photo in photos {
                    out += &format!("photo {}\n", photo.0);
                }
            }
        }
        for place in &entry.places {
            let Some(disk) = &place.disk else { continue };
            let (path, on) = (line(&place.path), line(&disk.path));
            if let (Some(path), Some(on)) = (path, on) {
                let whole = [disk.id.as_str(), &on, &path];
                if whole.iter().all(|part| !part.contains(['\t', '\n', '\r'])) {
                    out += &format!("disk {}\n", whole.join("\t"));
                }
            }
        }
        out += "end\n";
    }
    out
}

/// The disk of a place.
fn on_disk(text: &str, places: &mut [Need]) -> Option<()> {
    let mut parts = text.splitn(3, '\t');
    let (id, on, place) = (parts.next()?, path(parts.next()?), path(parts.next()?));
    for own in places.iter_mut().filter(|own| own.path == place) {
        own.disk = Some(OnVolume {
            id: id.into(),
            path: on.clone(),
        });
    }
    Some(())
}

fn going(text: &str) -> Option<Going> {
    let mut parts = text.splitn(4, ' ');
    let mut number = || parts.next()?.parse::<u64>().ok();
    let (photo, shown, folder) = (number()?, number()?, number()?);
    Some(Going {
        photo: PhotoId(photo),
        shown: (shown != 0).then_some(PhotoId(shown)),
        folder: FolderId(folder.try_into().ok()?),
        path: path(parts.next()?).to_str()?.to_owned(),
        content: None,
    })
}

/// Leaves out what is not complete or not understood.
fn parse(text: &str) -> Vec<Entry> {
    let mut lines = text.lines();
    if lines.next() != Some(HEAD) {
        return Vec::new();
    }
    let mut out: Vec<Entry> = Vec::new();
    let mut open: Option<Entry> = None;
    let mut disks: Vec<&str> = Vec::new();
    for text in lines {
        let (word, rest) = text.split_once(' ').unwrap_or((text, ""));
        let mut numbers = rest.split(' ').map(str::parse::<u32>);
        let mut number = || numbers.next()?.ok();
        let task = match word {
            "end" => {
                // Without a target, nothing may be written.
                let whole = open.take().filter(|entry| match &entry.task {
                    Asked::Copy(folder, files) => {
                        !files.is_empty()
                            && !folder.as_os_str().is_empty()
                            // The last one can have no place to go to.
                            && files.iter().all(|own| !own.to.as_os_str().is_empty())
                    }
                    Asked::Times(all) => !all.is_empty(),
                    Asked::SideFiles(photos, _) => !photos.is_empty(),
                    Asked::OldTimes | Asked::NoSideFiles => true,
                    Asked::Bring(paths, _, into) => {
                        !paths.is_empty() && !into.as_os_str().is_empty()
                    }
                    Asked::Export(photos, how) => {
                        !photos.is_empty() && !how.folder.as_os_str().is_empty()
                    }
                    Asked::Remove(files, _) => !files.is_empty(),
                });
                out.extend(whole.map(|mut entry| {
                    entry.places = entry.task.places();
                    for disk in &disks {
                        on_disk(disk, &mut entry.places);
                    }
                    entry
                }));
                continue;
            }
            "disk" => {
                disks.push(rest);
                continue;
            }
            "into" | "from" | "to" | "photo" | "file" | "content" | "date" => {
                match (word, open.as_mut().map(|entry| &mut entry.task)) {
                    ("into", Some(Asked::Bring(_, _, into))) => *into = path(rest),
                    ("into", Some(Asked::Export(_, how))) => how.folder = path(rest),
                    ("from", Some(Asked::Bring(paths, ..))) => paths.push(path(rest)),
                    ("photo", Some(Asked::Export(photos, _))) => {
                        photos.extend(rest.parse().ok().map(PhotoId))
                    }
                    ("file", Some(Asked::Remove(files, _))) => files.extend(going(rest)),
                    ("content", Some(Asked::Remove(files, _))) => {
                        if let Some(file) = files.last_mut() {
                            file.content = u128::from_str_radix(rest, 16).ok();
                        }
                    }
                    ("into", Some(Asked::Copy(folder, _))) => *folder = path(rest),
                    ("from", Some(Asked::Copy(_, files))) => Arc::make_mut(files).push(Alone {
                        file: path(rest),
                        to: PathBuf::new(),
                    }),
                    ("to", Some(Asked::Copy(_, files))) => {
                        // It must not lead out of the folder.
                        let to = Some(path(rest)).filter(|to| is_inside(to));
                        if let Some((file, to)) = Arc::make_mut(files).last_mut().zip(to) {
                            file.to = to;
                        }
                    }
                    ("photo", Some(Asked::SideFiles(photos, _))) => {
                        photos.extend(rest.parse().ok().map(PhotoId))
                    }
                    ("date", Some(Asked::Times(all))) => {
                        let parts = rest.split_once(' ');
                        all.extend(parts.and_then(|(photo, taken)| {
                            Some((PhotoId(photo.parse().ok()?), taken.parse().ok()?))
                        }))
                    }
                    _ => {}
                }
                continue;
            }
            "remove" => number().map(|process| {
                // Older versions did not write it, and then it is not known.
                let identical = number() != Some(0);
                (process, Asked::Remove(Vec::new(), identical))
            }),
            "second" => number().map(|process| {
                let nothing = Asked::Copy(PathBuf::new(), Arc::default());
                (process, nothing)
            }),
            "dates" => number().map(|process| (process, Asked::Times(Vec::new()))),
            "undates" => number().map(|process| (process, Asked::OldTimes)),
            "unbeside" => number().map(|process| (process, Asked::NoSideFiles)),
            "beside" => number().map(|process| {
                let add = number() == Some(1);
                (process, Asked::SideFiles(Vec::new(), add))
            }),
            "show" | "copy" | "camera" | "move" | "gather" => {
                let how = match word {
                    "show" => Bring::Reference,
                    "copy" => Bring::Copy,
                    "camera" => Bring::Camera,
                    "gather" => Bring::Gather,
                    _ => Bring::Move,
                };
                number().map(|process| (process, Asked::Bring(Vec::new(), how, PathBuf::new())))
            }
            "jpeg" | "png" => {
                let format = match word {
                    "jpeg" => ExportFormat::Jpeg,
                    _ => ExportFormat::Png,
                };
                let all = (number(), number(), number());
                let (Some(process), Some(quality), Some(longest)) = all else {
                    open = None;
                    continue;
                };
                // Older versions did not write it.
                let plain = number() == Some(1);
                let how = Export {
                    format,
                    folder: PathBuf::new(),
                    quality: quality.clamp(1, 100) as u8,
                    longest,
                    plain,
                    again: true,
                };
                Some((process, Asked::Export(Vec::new(), how)))
            }
            _ => None,
        };
        disks.clear();
        open = task.map(|(process, task)| Entry {
            id: out.len() as u32 + 1,
            process,
            task,
            places: Vec::new(),
        });
    }
    out
}

fn is_inside(path: &Path) -> bool {
    let mut parts = path.components();
    parts.all(|part| matches!(part, std::path::Component::Normal(_)))
}

/// Whether nothing is left to do for a path that was to be moved: it is gone, while its
/// folder is still there. Otherwise its disk may not be connected.
pub(crate) fn was_moved(path: &Path) -> bool {
    let gone = path
        .symlink_metadata()
        .is_err_and(|error| error.kind() == ErrorKind::NotFound);
    gone && path.parent().is_some_and(Path::is_dir)
}

/// Removes files that a process has left incomplete, and nothing else. Only it can have
/// used these names. If that is this one, nothing of the same kind may be running.
pub(crate) fn clear(folder: &Path, process: u32) {
    let names = [
        format!(".memories-{process}-"),
        format!(".memories-export-{process}-"),
    ];
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str().and_then(|name| name.strip_suffix(".part")) else {
            continue;
        };
        let number = names.iter().find_map(|start| name.strip_prefix(&**start));
        let own = number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if own && entry.file_type().is_ok_and(|kind| kind.is_file()) {
            // A scanner for viruses may still be reading it.
            for _ in 0..20 {
                match fs::remove_file(entry.path()) {
                    Err(error) if error.kind() != ErrorKind::NotFound => {
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                    _ => break,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tasks() -> Vec<Asked> {
        let how = Export {
            format: ExportFormat::Png,
            folder: "/out".into(),
            quality: 90,
            longest: 2048,
            plain: true,
            again: true,
        };
        let paths = vec!["/card/100%0A\nodd".into(), "/b.jpg".into()];
        let going = |photo, shown: Option<u64>, path: &str| Going {
            photo: PhotoId(photo),
            shown: shown.map(PhotoId),
            folder: FolderId(3),
            path: path.into(),
            content: shown.map(|_| u128::MAX / 3),
        };
        let alone = |file: &str, to: &str| Alone {
            file: file.into(),
            to: to.into(),
        };
        let alone = vec![alone("/a b/1%.jpg", "a b/1%.jpg"), alone("/c.jpg", "c.jpg")];
        let files = vec![going(4, Some(5), "a b/100%\n.jpg"), going(6, None, "c.jpg")];
        vec![
            Asked::Bring(paths, Bring::Move, "/photos".into()),
            Asked::Export([3, 1, 2].map(PhotoId).to_vec(), how),
            Asked::Remove(files, false),
            Asked::Copy("/second".into(), alone.into()),
            Asked::Times(vec![(PhotoId(1), -5), (PhotoId(2), 1 << 40)]),
            Asked::OldTimes,
            Asked::SideFiles([4, 5].map(PhotoId).to_vec(), true),
            Asked::NoSideFiles,
        ]
    }

    #[test]
    fn it_is_found_by_the_next_process_until_it_is_done() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = Unfinished::open(dir.path());
        assert!(first.entries().is_empty());
        let ids: Vec<u32> = tasks().into_iter().map(|task| first.add(task)).collect();
        let mut places = first.places(ids[0]);
        places[2].disk = Some(OnVolume {
            id: "1234 ABCD".into(),
            path: "my photos".into(),
        });
        first.found(ids[0], places.clone());
        let mut second = Unfinished::open(dir.path());
        let found: Vec<Asked> = second.entries().iter().map(|e| e.task.clone()).collect();
        assert_eq!(found, tasks());
        assert_eq!(second.entries()[0].process, std::process::id());
        assert_eq!(second.entries()[0].places, places);
        first.left(ids[1], vec![PhotoId(2)]);
        first.done(ids[0]);
        let left = Unfinished::open(dir.path());
        assert_eq!(left.entries().len(), tasks().len() - 1);
        assert!(matches!(&left.entries()[0].task, Asked::Export(p, _) if *p == [PhotoId(2)]));
        for id in second.entries().iter().map(|e| e.id).collect::<Vec<_>>() {
            second.done(id);
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn every_way_to_bring_photos_is_read_again() {
        for how in [
            Bring::Reference,
            Bring::Copy,
            Bring::Camera,
            Bring::Move,
            Bring::Gather,
        ] {
            let task = Asked::Bring(vec!["/card/a.jpg".into()], how, "/photos".into());
            let entry = Entry {
                id: 1,
                process: 7,
                places: task.places(),
                task,
            };
            assert_eq!(parse(&write(std::slice::from_ref(&entry))), [entry]);
        }
    }

    #[test]
    fn damage_does_no_harm() {
        let entries = tasks().into_iter().map(|task| Entry {
            id: 0,
            process: 7,
            places: Vec::new(),
            task,
        });
        let text = write(&entries.collect::<Vec<_>>());
        assert_eq!(parse(&text).len(), tasks().len());
        for end in (0..text.len()).filter(|&end| text.is_char_boundary(end)) {
            assert!(parse(&text[..end]).len() <= tasks().len());
        }
        for bad in ["", "something else", &text.replace(" 7", " x")] {
            assert!(parse(bad).is_empty(), "{bad}");
        }
    }

    #[test]
    fn only_leftovers_of_that_process_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let process = std::process::id() + 1;
        let own = [
            format!(".memories-{process}-0.part"),
            format!(".memories-export-{process}-12.part"),
        ];
        let others = [
            format!(".memories-{process}0-0.part"),
            format!(".memories-{process}-a.part"),
            format!(".memories-{process}-.part"),
            format!("memories-{process}-0.part"),
            "a.jpg".into(),
        ];
        for name in own.iter().chain(&others) {
            fs::write(dir.path().join(name), "x").unwrap();
        }
        clear(dir.path(), process);
        assert!(own.iter().all(|name| !dir.path().join(name).exists()));
        assert!(others.iter().all(|name| dir.path().join(name).exists()));
    }
}
