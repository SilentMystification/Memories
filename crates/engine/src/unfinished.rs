//! What the user has asked for and is not done yet, in a small file beside the catalog, so
//! that it goes on after a crash or when the app was closed.
//!
//! The removal of duplicates is noted as well, but does not go on by itself: see
//! `Coordinator::resume`.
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
use memories_core::{FolderId, PhotoId};
use memories_log::warn;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

const FILE: &str = "unfinished.txt";
const HEAD: &str = "memories: unfinished work, version 1";
/// Millions of photos fit into this.
const LARGEST: u64 = 64 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    Bring(Vec<PathBuf>, Bring, PathBuf),
    Export(Vec<PhotoId>, Export),
    /// Duplicates on their way to the recycle bin.
    Remove(Vec<Going>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Going {
    pub photo: PhotoId,
    /// Is shown in its place, if it was shown.
    pub shown: Option<PhotoId>,
    pub folder: FolderId,
    /// Relative to the folder, as the catalog has it.
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub id: u32,
    /// The process that has started it. Its number is in the names of files that it may
    /// have left incomplete.
    pub process: u32,
    pub task: Asked,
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
            task,
        });
        self.save();
        self.last_id
    }

    pub fn done(&mut self, id: u32) {
        self.entries.retain(|entry| entry.id != id);
        self.save();
    }

    /// These photos of an export are left.
    pub fn left(&mut self, id: u32, photos: Vec<PhotoId>) {
        let entry = self.entries.iter_mut().find(|entry| entry.id == id);
        if let Some(Asked::Export(old, _)) = entry.map(|entry| &mut entry.task) {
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
    for Entry { process, task, .. } in entries {
        let into = match task {
            Asked::Bring(_, _, into) => into,
            Asked::Export(_, how) => &how.folder,
            Asked::Remove(_) => Path::new(""),
        };
        let Some(into) = line(into) else { continue };
        match task {
            Asked::Remove(files) => {
                out += &format!("remove {process}\n");
                for file in files {
                    let Some(path) = line(Path::new(&file.path)) else {
                        continue;
                    };
                    let shown = file.shown.map_or(0, |photo| photo.0);
                    let (photo, folder) = (file.photo.0, file.folder.0);
                    out += &format!("file {photo} {shown} {folder} {path}\n");
                }
            }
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
        out += "end\n";
    }
    out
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
    for text in lines {
        let (word, rest) = text.split_once(' ').unwrap_or((text, ""));
        let mut numbers = rest.split(' ').map(str::parse::<u32>);
        let mut number = || numbers.next()?.ok();
        let task = match word {
            "end" => {
                // Without a target, nothing may be written.
                let whole = open.take().filter(|entry| match &entry.task {
                    Asked::Bring(paths, _, into) => {
                        !paths.is_empty() && !into.as_os_str().is_empty()
                    }
                    Asked::Export(photos, how) => {
                        !photos.is_empty() && !how.folder.as_os_str().is_empty()
                    }
                    Asked::Remove(files) => !files.is_empty(),
                });
                out.extend(whole);
                continue;
            }
            "into" | "from" | "photo" | "file" => {
                match (word, open.as_mut().map(|entry| &mut entry.task)) {
                    ("into", Some(Asked::Bring(_, _, into))) => *into = path(rest),
                    ("into", Some(Asked::Export(_, how))) => how.folder = path(rest),
                    ("from", Some(Asked::Bring(paths, ..))) => paths.push(path(rest)),
                    ("photo", Some(Asked::Export(photos, _))) => {
                        photos.extend(rest.parse().ok().map(PhotoId))
                    }
                    ("file", Some(Asked::Remove(files))) => files.extend(going(rest)),
                    _ => {}
                }
                continue;
            }
            "remove" => number().map(|process| (process, Asked::Remove(Vec::new()))),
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
        open = task.map(|(process, task)| Entry {
            id: out.len() as u32 + 1,
            process,
            task,
        });
    }
    out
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
/// used these names.
pub(crate) fn clear(folder: &Path, process: u32) {
    if process == std::process::id() {
        return;
    }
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

    fn tasks() -> [Asked; 3] {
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
        };
        let files = vec![going(4, Some(5), "a b/100%\n.jpg"), going(6, None, "c.jpg")];
        [
            Asked::Bring(paths, Bring::Move, "/photos".into()),
            Asked::Export([3, 1, 2].map(PhotoId).to_vec(), how),
            Asked::Remove(files),
        ]
    }

    #[test]
    fn it_is_found_by_the_next_process_until_it_is_done() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = Unfinished::open(dir.path());
        assert!(first.entries().is_empty());
        let ids = tasks().map(|task| first.add(task));
        let mut second = Unfinished::open(dir.path());
        let found: Vec<Asked> = second.entries().iter().map(|e| e.task.clone()).collect();
        assert_eq!(found, tasks());
        assert_eq!(second.entries()[0].process, std::process::id());
        first.left(ids[1], vec![PhotoId(2)]);
        first.done(ids[0]);
        let left = Unfinished::open(dir.path());
        assert_eq!(left.entries().len(), 2);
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
                task,
            };
            assert_eq!(parse(&write(std::slice::from_ref(&entry))), [entry]);
        }
    }

    #[test]
    fn damage_does_no_harm() {
        let entries = tasks().map(|task| Entry {
            id: 0,
            process: 7,
            task,
        });
        let text = write(&entries);
        assert_eq!(parse(&text).len(), 3);
        for end in (0..text.len()).filter(|&end| text.is_char_boundary(end)) {
            assert!(parse(&text[..end]).len() <= 3);
        }
        for bad in [
            "",
            "something else",
            &text.replace("into", "onto").replace("file", "fail"),
            &text.replace(" 7", " x"),
        ] {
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
