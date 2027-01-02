//! Writes what the user said about photos into `.xmp` files beside them, for other programs.
//! Only after the user has confirmed it; see `CLAUDE.md`. No photo is changed, and a file that
//! another program made only gets what it does not say yet, once the user has agreed to that.

use crate::reach::Reach;
use crate::scene::Scene;
use crate::whole::{self, turn};
use crate::{nest, unfinished};
use memories_catalog::{fields, PERSON};
use memories_core::PhotoId;
use memories_ingest::Said;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// What was written, in the folder of the library: one line for each time. The last one of a
/// file counts.
const LIST: &str = "xmp-files.txt";
/// Files of other programs as they were before, in the folder of the library.
const OLD: &str = "old-xmp";
const LARGEST: u64 = 1 << 30;
/// No `.xmp` file is larger. Those with masks of Lightroom have some megabytes.
const MOST: u64 = 64 << 20;
/// Files that are noted together, because each note waits for the disk.
const TOGETHER: usize = 64;
/// A file that Memories wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Own {
    /// Of all that was written. With another one, somebody has changed it since.
    hash: String,
    photo: PathBuf,
    /// What it was before, if another program had made it: a file in [`OLD`].
    before: Option<String>,
    /// The same of what was written before that. A file can still be like this, if its disk
    /// went away between the note and the writing.
    older: Vec<String>,
}

impl Own {
    fn wrote(&self, hash: &str) -> bool {
        self.hash == hash || self.older.iter().any(|old| old == hash)
    }

    /// This one was written in between.
    fn after(mut self, old: Option<&Self>) -> Self {
        for hash in old
            .into_iter()
            .flat_map(|old| old.older.iter().chain([&old.hash]))
        {
            if !self.wrote(hash) {
                self.older.push(hash.clone());
            }
        }
        self
    }
}

fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn line(path: &Path, own: &Own) -> Option<String> {
    // A path cannot be told from the next one after a tab.
    let photo = unfinished::line(&own.photo).filter(|photo| !photo.contains('\t'))?;
    let before = own.before.as_deref().unwrap_or_default();
    let path = unfinished::line(path)?;
    let hashes = own.older.iter().chain([&own.hash]);
    let lines = hashes.map(|hash| format!("{hash}\t{before}\t{photo}\t{path}\n"));
    Some(lines.collect())
}

fn parse(line: &str) -> Option<(PathBuf, Own)> {
    let mut parts = line.splitn(4, '\t');
    let (hash, before, photo) = (parts.next()?, parts.next()?, parts.next()?);
    let path = unfinished::path(parts.next()?);
    let own = Own {
        hash: hash.into(),
        photo: unfinished::path(photo),
        before: (!before.is_empty()).then(|| before.into()),
        older: Vec::new(),
    };
    // The last line can be cut off, and a name must not lead out of the folder.
    let whole = |hash: &str| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
    (whole(hash) && (before.is_empty() || whole(before))).then_some((path, own))
}

fn known(library: &Path) -> io::Result<HashMap<PathBuf, Own>> {
    let mut text = Vec::new();
    match File::open(library.join(LIST)) {
        Ok(file) => file.take(LARGEST).read_to_end(&mut text)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error),
    };
    let text = String::from_utf8_lossy(&text);
    let mut out: HashMap<PathBuf, Own> = HashMap::new();
    for (path, own) in text.lines().filter_map(parse) {
        let own = own.after(out.get(&path));
        out.insert(path, own);
    }
    Ok(out)
}

/// How many files there are that [`undo`] is about.
pub(crate) fn kept(library: &Path) -> usize {
    known(library).map_or(0, |known| known.len())
}

/// What became of the files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SideFiles {
    /// New ones.
    pub made: usize,
    /// Written again, because the user has said something else since.
    pub renewed: usize,
    /// Files of other programs that got what they did not say.
    pub added: usize,
    /// They say everything already.
    pub same: usize,
    pub failed: usize,
    /// Photos that were left out, because another program has made a file for them.
    pub others: Vec<PhotoId>,
}

impl SideFiles {
    pub(crate) fn add(&mut self, other: Self) {
        self.made += other.made;
        self.renewed += other.renewed;
        self.added += other.added;
        self.same += other.same;
        self.failed += other.failed;
        self.others.extend(other.others);
    }

    pub fn text(&self) -> String {
        let counts = [
            ("New", self.made),
            ("Updated", self.renewed),
            ("Added to", self.added),
            ("Unchanged", self.same),
            (
                "Left out, because another program made them",
                self.others.len(),
            ),
            ("Not written", self.failed),
        ];
        let counts = counts.iter().filter(|(_, count)| *count > 0);
        let counts: Vec<_> = counts.map(|(what, n)| format!("{what}: {n}.")).collect();
        match counts.is_empty() {
            true => "There was nothing to write.".into(),
            false => counts.join(" "),
        }
    }
}

/// What the user said about these photos, or about all. Every file of a photo gets the same.
pub(crate) fn said(scene: &Scene, photos: Option<&[PhotoId]>) -> Vec<(PhotoId, Said)> {
    let (snapshot, facts) = (&scene.snapshot, scene.facts());
    let (known, all) = (&snapshot.photos, &snapshot.fields);
    let around = nest::around(all, fields::GROUP);
    let mut values: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, value) in all.values.iter().enumerate() {
        for row in facts.rows(value) {
            values.entry(row).or_default().push(i);
        }
    }
    let wanted: Vec<PhotoId> = match photos {
        Some(photos) => photos.to_vec(),
        None => known.id.to_vec(),
    };
    let mut done = HashSet::new();
    let mut out = Vec::new();
    // Those that are shown first: they know their copies.
    let (shown, alone): (Vec<_>, Vec<_>) = wanted
        .into_iter()
        .partition(|photo| scene.versions.contains_key(photo));
    for photo in shown.into_iter().chain(alone) {
        let files = scene.versions.get(&photo).cloned().unwrap_or(vec![photo]);
        let rows: Vec<usize> = files.iter().filter_map(|f| known.position(*f)).collect();
        let mut own: Vec<usize> = rows
            .iter()
            .filter_map(|row| values.get(&(*row as u32)))
            .flatten()
            .copied()
            .collect();
        own.sort_unstable();
        own.dedup();
        let mut said = Said::default();
        for value in own.into_iter().map(|i| &all.values[i]) {
            let Some(field) = all.field(value.field) else {
                continue;
            };
            let name = value.name.clone();
            match field.name.as_str() {
                _ if field.id == fields::RATING => {
                    said.stars = said.stars.max(name.chars().count().min(5) as u8);
                }
                _ if field.id == fields::COLOR => said.color = Some(name),
                fields::FLAG => said.picked = Some(name == fields::PICKED),
                // Which camera it was, not what is to be seen.
                fields::DEVICE_NAME => {}
                other => {
                    if other == PERSON {
                        said.people.push(name.clone());
                    }
                    let path = nest::path(&around, value.id);
                    let path = path.iter().filter_map(|id| all.value(*id));
                    let path = path.map(|value| value.name.clone());
                    let path = std::iter::once(field.shown().to_owned()).chain(path);
                    said.paths.push(path.collect());
                    said.words.push(name);
                }
            }
        }
        let there = rows.iter().filter(|row| !known.missing[**row]);
        let there = there.map(|row| known.id[*row]);
        out.extend(there.filter(|p| done.insert(*p)).map(|p| (p, said.clone())));
    }
    out
}

/// What is to be done for one photo.
enum Step {
    Same,
    Nothing,
    /// Another program has made the file.
    Other,
    Write {
        path: PathBuf,
        text: String,
        own: Own,
        what: What,
    },
    /// Nothing is said any more.
    TakeBack(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Made,
    Renewed,
    Added,
}

/// The names that a file for a photo can have, the usual one first: "a.xmp" and "a.jpg.xmp".
fn names(photo: &Path) -> [PathBuf; 2] {
    let mut long = photo.file_name().unwrap_or_default().to_owned();
    long.push(".xmp");
    [photo.with_extension("xmp"), photo.with_file_name(long)]
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let info = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        info => info?,
    };
    if !info.is_file() || info.len() > MOST {
        return Err(io::Error::other("it is no usual .xmp file"));
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(MOST).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

fn plan(
    library: &Path,
    known: &HashMap<PathBuf, Own>,
    photo: &Path,
    said: &Said,
    add: bool,
) -> io::Result<Step> {
    if !fs::metadata(photo)?.is_file() {
        return Err(io::Error::other("the photo is not there"));
    }
    let [short, long] = names(photo);
    let ours = |path: &PathBuf| known.get(path).filter(|own| own.photo == photo);
    // "a.png" and "a.jpg" cannot both have "a.xmp".
    let taken = known.get(&short).is_some_and(|own| own.photo != photo);
    let longer = ours(&long).is_some() || taken || long.symlink_metadata().is_ok();
    let path = if longer { long } else { short };
    let now = read(&path)?;
    let hash_now = now.as_deref().map(hash);
    let write = |text: String, before, what| Step::Write {
        own: Own {
            hash: hash(text.as_bytes()),
            photo: photo.into(),
            before,
            older: Vec::new(),
        }
        .after(known.get(&path)),
        path: path.clone(),
        text,
        what,
    };
    let own = ours(&path).filter(|own| hash_now.as_ref().is_some_and(|now| own.wrote(now)));
    if let Some(own) = own {
        if said.is_empty() {
            return Ok(Step::TakeBack(path));
        }
        let text = match &own.before {
            None => Some(said.file()),
            Some(before) => {
                let old = fs::read_to_string(library.join(OLD).join(before))?;
                said.added_to(&old)
            }
        };
        let text = text.ok_or_else(|| io::Error::other("the old file is not as expected"))?;
        return Ok(match hash_now == Some(hash(text.as_bytes())) {
            true => Step::Same,
            false => write(text, own.before.clone(), What::Renewed),
        });
    }
    if said.is_empty() {
        return Ok(Step::Nothing);
    }
    let Some(now) = now else {
        return Ok(write(said.file(), None, What::Made));
    };
    let old = String::from_utf8(now).map_err(io::Error::other)?;
    match said.added_to(&old) {
        Some(text) if text == old => Ok(Step::Same),
        _ if !add => Ok(Step::Other),
        Some(text) => Ok(write(text, hash_now, What::Added)),
        None => Err(io::Error::other("its .xmp file is not written as expected")),
    }
}

/// Keeps what a file was, and what it is going to be. Until that is on the disk, nothing of the
/// user is changed.
fn note(library: &Path, steps: &[(PhotoId, Step)]) -> io::Result<()> {
    let mut lines = String::new();
    for (_, step) in steps {
        let Step::Write {
            path, own, what, ..
        } = step
        else {
            continue;
        };
        if let (What::Added, Some(before)) = (what, &own.before) {
            let old = library.join(OLD);
            fs::create_dir_all(&old)?;
            let copy = old.join(before);
            if !copy.exists() {
                let bytes = read(path)?.filter(|bytes| hash(bytes) == *before);
                let bytes = bytes.ok_or_else(|| io::Error::other("it was changed just now"))?;
                whole::write(&copy, &bytes, None, true)?;
            }
        }
        lines += &line(path, own).ok_or_else(|| io::Error::other("its name cannot be noted"))?;
    }
    if lines.is_empty() {
        return Ok(());
    }
    let mut list = OpenOptions::new()
        .append(true)
        .create(true)
        .open(library.join(LIST))?;
    list.write_all(lines.as_bytes())?;
    list.sync_all()
}

/// Only after the user has confirmed it. With `add`, also into files of other programs. Also
/// gives the photos whose disk is away.
pub(crate) fn write_all(
    library: &Path,
    photos: &[(PhotoId, PathBuf, Said)],
    add: bool,
    reach: &Reach,
    stop: &dyn Fn() -> bool,
) -> (SideFiles, Vec<PhotoId>) {
    let _turn = turn();
    let mut out = SideFiles::default();
    let mut known = match known(library) {
        Ok(known) => known,
        Err(error) => {
            memories_log::warn!("the list of .xmp files cannot be read: {error}");
            out.failed = photos.len();
            return (out, Vec::new());
        }
    };
    let mut rest = Vec::new();
    let mut taken_back = false;
    for some in photos.chunks(TOGETHER) {
        let mut steps = Vec::new();
        for (photo, path, said) in some {
            memories_scheduler::alive();
            if stop() || reach.skips(path) {
                rest.push(*photo);
                continue;
            }
            match plan(library, &known, path, said, add) {
                Ok(step) => {
                    if let Step::Write { path, own, .. } = &step {
                        known.insert(path.clone(), own.clone());
                    }
                    steps.push((*photo, step));
                }
                Err(_) if reach.lost(path) => rest.push(*photo),
                Err(error) => {
                    memories_log::warn!("an .xmp file was not written: {error}");
                    out.failed += 1;
                }
            }
        }
        if let Err(error) = note(library, &steps) {
            memories_log::warn!(".xmp files were not written: {error}");
            out.failed += steps.len();
            continue;
        }
        for (photo, step) in steps {
            memories_scheduler::alive();
            let file = match &step {
                Step::Write { path, .. } | Step::TakeBack(path) => path.clone(),
                _ => PathBuf::new(),
            };
            let done = match step {
                Step::Same => {
                    out.same += 1;
                    Ok(())
                }
                Step::Nothing => Ok(()),
                Step::Other => {
                    out.others.push(photo);
                    Ok(())
                }
                Step::Write {
                    path, text, what, ..
                } => whole::write(&path, text.as_bytes(), None, what != What::Made).map(|()| {
                    match what {
                        What::Made => out.made += 1,
                        What::Renewed => out.renewed += 1,
                        What::Added => out.added += 1,
                    }
                }),
                Step::TakeBack(path) => take_back(library, &path, &known[&path]).map(|_| {
                    out.renewed += 1;
                    known.remove(&path);
                    taken_back = true;
                }),
            };
            if let Err(error) = done {
                if reach.lost(&file) {
                    rest.push(photo);
                    continue;
                }
                memories_log::warn!("an .xmp file was not written: {error}");
                out.failed += 1;
            }
        }
    }
    if taken_back {
        save(library, &known);
    }
    (out, rest)
}

/// What became of undoing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SideFilesUndone {
    pub removed: usize,
    /// Files of other programs that are as they were before.
    pub restored: usize,
    /// Left as they are: changed since, or not there. They can be tried again.
    pub kept: usize,
}

impl SideFilesUndone {
    /// Those that were kept are looked at again each time.
    pub(crate) fn add(&mut self, other: Self) {
        self.removed += other.removed;
        self.restored += other.restored;
        self.kept = other.kept;
    }

    pub fn text(&self) -> String {
        format!(
            "The .xmp files were undone. Removed: {}. As they were before: {}. Left as they are: {}.",
            self.removed, self.restored, self.kept
        )
    }
}

enum Undone {
    Removed,
    Restored,
    /// Somebody has removed it.
    Gone,
}

fn take_back(library: &Path, path: &Path, own: &Own) -> io::Result<Undone> {
    let Some(now) = read(path)? else {
        // Its folder is there, so it was removed by somebody.
        return match path.parent().is_some_and(Path::is_dir) {
            true => Ok(Undone::Gone),
            false => Err(io::Error::other("its folder is not there")),
        };
    };
    let now = hash(&now);
    if own.before.as_ref() == Some(&now) {
        return Ok(Undone::Gone);
    }
    if !own.wrote(&now) {
        return Err(io::Error::other("the file was changed since"));
    }
    let Some(before) = &own.before else {
        fs::remove_file(path)?;
        return Ok(Undone::Removed);
    };
    let old = fs::read(library.join(OLD).join(before))?;
    if hash(&old) != *before {
        return Err(io::Error::other("the copy of the old file is damaged"));
    }
    whole::write(path, &old, None, true)?;
    Ok(Undone::Restored)
}

/// The list with only these, and the copies that they need.
fn save(library: &Path, known: &HashMap<PathBuf, Own>) {
    let list = library.join(LIST);
    let mut lines: Vec<String> = known.iter().filter_map(|(p, own)| line(p, own)).collect();
    lines.sort_unstable();
    let saved = match lines.is_empty() {
        true => fs::remove_file(&list),
        false => whole::write(&list, lines.concat().as_bytes(), None, true),
    };
    if let Err(error) = saved {
        // The copies stay too: the old list still speaks of them.
        return memories_log::warn!("the list of .xmp files was not saved: {error}");
    }
    let needed: HashSet<&str> = known.values().filter_map(|o| o.before.as_deref()).collect();
    for file in fs::read_dir(library.join(OLD))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = file.file_name();
        if !name.to_str().is_some_and(|name| needed.contains(name)) {
            let _ = fs::remove_file(file.path());
        }
    }
}

/// Only after the user has confirmed it: removes the files that were made, and gives those of
/// other programs back what they were. Those whose disk is away stay in the list.
pub(crate) fn undo(library: &Path, reach: &Reach, stop: &dyn Fn() -> bool) -> SideFilesUndone {
    let _turn = turn();
    let mut out = SideFilesUndone::default();
    let Ok(mut known) = known(library) else {
        return out;
    };
    known.retain(|path, own| {
        memories_scheduler::alive();
        if stop() || reach.skips(path) {
            return true;
        }
        match take_back(library, path, own) {
            Ok(Undone::Removed) => out.removed += 1,
            Ok(Undone::Restored) => out.restored += 1,
            Ok(Undone::Gone) => {}
            Err(_) if reach.lost(path) => return true,
            Err(error) => {
                memories_log::warn!("an .xmp file was not undone: {error}");
                out.kept += 1;
                return true;
            }
        }
        false
    });
    save(library, &known);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::volumes::ListVolumes;

    fn write_all(library: &Path, all: &[(PhotoId, PathBuf, Said)], add: bool) -> SideFiles {
        let volumes: ListVolumes = std::sync::Arc::new(Vec::new);
        super::write_all(
            library,
            all,
            add,
            &Reach::new(&volumes, Vec::new()),
            &|| false,
        )
        .0
    }

    fn undo(library: &Path) -> SideFilesUndone {
        let volumes: ListVolumes = std::sync::Arc::new(Vec::new);
        super::undo(library, &Reach::new(&volumes, Vec::new()), &|| false)
    }

    fn said(words: &[&str]) -> Said {
        Said {
            stars: 3,
            words: words.iter().map(|word| word.to_string()).collect(),
            ..Default::default()
        }
    }

    /// A folder with these photos, and one for the library.
    fn start(names: &[&str]) -> (tempfile::TempDir, PathBuf, Vec<PathBuf>) {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("library");
        fs::create_dir(&library).unwrap();
        let photos = names.iter().map(|name| dir.path().join(name));
        let photos: Vec<PathBuf> = photos.collect();
        photos.iter().for_each(|p| fs::write(p, "photo").unwrap());
        (dir, library, photos)
    }

    fn all(photos: &[PathBuf], said: &Said) -> Vec<(PhotoId, PathBuf, Said)> {
        let numbered = photos.iter().zip(1..);
        numbered
            .map(|(path, id)| (PhotoId(id), path.clone(), said.clone()))
            .collect()
    }

    #[test]
    fn files_are_made_renewed_and_removed() {
        let (dir, library, photos) = start(&["a.jpg", "a.png", "b.jpg"]);
        let first = all(&photos, &said(&["one"]));
        assert_eq!(write_all(&library, &first, false).made, 3);
        let at = |name: &str| fs::read_to_string(dir.path().join(name)).unwrap();
        assert!(at("a.xmp").contains("one") && at("a.png.xmp").contains("one"));
        assert_eq!(write_all(&library, &first, false).same, 3);
        let second = all(&photos, &said(&["two"]));
        assert_eq!(write_all(&library, &second, false).renewed, 3);
        assert!(at("a.xmp").contains("two") && !at("a.xmp").contains("one"));
        // Nothing is said about one any more.
        assert_eq!(
            write_all(&library, &all(&photos[..1], &Said::default()), false).renewed,
            1
        );
        assert!(!dir.path().join("a.xmp").exists() && kept(&library) == 2);
        // Another program has changed one since.
        fs::write(dir.path().join("b.xmp"), "mine").unwrap();
        let undone = undo(&library);
        assert_eq!([undone.removed, undone.kept], [1, 1]);
        assert_eq!(
            (at("b.xmp").as_str(), at("a.jpg").as_str()),
            ("mine", "photo")
        );
    }

    #[test]
    fn files_of_others_are_left_out_until_the_user_agrees() {
        let (dir, library, photos) = start(&["a.jpg", "b.jpg", "c.jpg"]);
        let theirs = said(&["theirs"]).file();
        let path = dir.path().join("a.xmp");
        fs::write(&path, &theirs).unwrap();
        fs::write(dir.path().join("b.jpg.xmp"), "no xml").unwrap();
        let photos = all(&photos, &said(&["ours"]));
        let done = write_all(&library, &photos, false);
        assert_eq!((done.made, done.others), (1, vec![PhotoId(1), PhotoId(2)]));
        assert_eq!(fs::read_to_string(&path).unwrap(), theirs);
        let done = write_all(&library, &photos, true);
        assert_eq!([done.added, done.failed, done.same], [1, 1, 1]);
        let both = fs::read_to_string(&path).unwrap();
        assert!(both.contains("ours") && both.contains("theirs"));
        // It is one of ours now, so nobody is asked again.
        let done = write_all(
            &library,
            &all(&[dir.path().join("a.jpg")], &said(&["new"])),
            false,
        );
        assert_eq!(done.renewed, 1);
        assert!(!fs::read_to_string(&path).unwrap().contains("ours"));
        let undone = undo(&library);
        assert_eq!([undone.removed, undone.restored, undone.kept], [1, 1, 0]);
        assert_eq!(fs::read_to_string(&path).unwrap(), theirs);
        assert_eq!(
            fs::read_to_string(dir.path().join("b.jpg.xmp")).unwrap(),
            "no xml"
        );
        assert_eq!(kept(&library), 0);
        assert_eq!(fs::read_dir(library.join(OLD)).unwrap().count(), 0);
    }
}
