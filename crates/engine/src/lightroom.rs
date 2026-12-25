//! Takes over what the user said about photos in Lightroom, once or for as long as the
//! catalog is linked. Only in this direction: Lightroom never learns of anything here.
//!
//! A worker reads and compares. The coordinator adds the folders and changes the values,
//! so that both are like actions of the user, and can be undone.

use crate::disk::real_path;
use memories_catalog::{fields, Catalog, Error, Given, Source};
use memories_core::PhotoId;
use memories_lightroom as lightroom;
use memories_lightroom::{Mark, Root};
use memories_profile::scope;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// What a look at a catalog has shown.
pub(crate) enum Outcome {
    Unchanged,
    /// Lightroom has it open.
    InUse,
    /// The disk may be somewhere else.
    Missing,
    Failed(String),
    /// Folders that are new in it, by the name that it has for them, and where they are.
    /// It has to be read again when they have been scanned.
    Folders(Vec<(String, PathBuf)>),
    Read(Box<Found>),
}

/// Everything that a catalog says about photos that are here.
pub(crate) struct Found {
    pub seen: Vec<PhotoId>,
    pub given: Vec<Given>,
    pub stamp: String,
    /// Photos in it that are not here.
    pub unknown: usize,
    /// Its folders that do not exist on this computer.
    pub absent: Vec<PathBuf>,
}

/// News for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lightroom {
    /// It goes on when Lightroom is closed.
    Waiting,
    /// The first time for this catalog, or something has changed in it.
    Done {
        first: bool,
        /// Photos that both know.
        photos: usize,
        changed: usize,
        /// Photos in Lightroom that are not here.
        unknown: usize,
        /// Folders of Lightroom that do not exist on this computer.
        absent: Vec<PathBuf>,
    },
}

/// The same for both names of a file. Windows and macOS ignore the case of letters.
fn key(folder: &Path, path: &str) -> String {
    let text = folder.join(path).to_string_lossy().replace('\\', "/");
    if cfg!(any(windows, target_os = "macos")) {
        text.to_lowercase()
    } else {
        text
    }
}

fn place(root: &Root) -> Option<PathBuf> {
    let beside = root.beside.iter();
    let mut places = std::iter::once(&root.path).chain(beside);
    places
        .find(|path| path.is_dir())
        .map(|path| real_path(path))
}

fn given(mark: Mark) -> (&'static str, String) {
    match mark {
        Mark::Stars(count) => ("Rating", "★".repeat(count as usize)),
        Mark::Color(name) => ("Color", name.into()),
        Mark::Picked => (fields::FLAG, fields::PICKED.into()),
        Mark::Rejected => (fields::FLAG, fields::REJECTED.into()),
        Mark::Keyword(name) => (fields::KEYWORD, name),
        Mark::Collection(name) => ("Group", name),
    }
}

/// Looks whether there is something new. `anyway` also if the file is the same, because
/// there are new photos here.
pub(crate) fn look(catalog: &Catalog, source: &Source, anyway: bool) -> Outcome {
    let _scope = scope("read Lightroom");
    let read = || -> Result<_, lightroom::Error> {
        let stamp = lightroom::stamp(&source.path)?;
        if stamp == source.stamp && !anyway {
            return Ok(None);
        }
        let contents = lightroom::read(&source.path)?;
        // Lightroom may have been started meanwhile.
        if lightroom::stamp(&source.path)? != stamp {
            return Err(lightroom::Error::InUse);
        }
        Ok(Some((stamp, contents)))
    };
    let (stamp, contents) = match read() {
        Ok(None) => return Outcome::Unchanged,
        Ok(Some(read)) => read,
        Err(lightroom::Error::InUse) => return Outcome::InUse,
        Err(lightroom::Error::Missing) => return Outcome::Missing,
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    let places: Vec<Option<PathBuf>> = contents.roots.iter().map(place).collect();
    let roots = || contents.roots.iter().zip(&places);
    let name = |root: &Root| root.path.to_string_lossy().into_owned();
    let new: Vec<(String, PathBuf)> = roots()
        .filter_map(|(root, place)| Some((name(root), place.clone()?)))
        .filter(|(name, _)| !source.roots.contains(name))
        .collect();
    if !new.is_empty() {
        return Outcome::Folders(new);
    }

    let absent = roots().filter(|(_, place)| place.is_none());
    let absent = absent.map(|(root, _)| root.path.clone()).collect();
    match compare(catalog, &contents.photos, &places) {
        Ok((seen, given, unknown)) => Outcome::Read(Box::new(Found {
            seen,
            given,
            stamp,
            unknown,
            absent,
        })),
        Err(error) => Outcome::Failed(error.to_string()),
    }
}

type Compared = (Vec<PhotoId>, Vec<Given>, usize);

fn compare(
    catalog: &Catalog,
    photos: &[lightroom::Photo],
    places: &[Option<PathBuf>],
) -> Result<Compared, Error> {
    let there = photos.iter().enumerate().filter_map(|(index, photo)| {
        let place = places[photo.root].as_ref()?;
        Some((key(place, &photo.path), index))
    });
    let there: HashMap<String, usize> = there.collect();
    // A photo here can be two files there: RAW and JPEG.
    let mut both: BTreeMap<PhotoId, Vec<usize>> = BTreeMap::new();
    let mut found = vec![false; photos.len()];
    for folder in catalog.snapshot().folders.iter() {
        let place = real_path(&folder.path);
        let files = catalog.files(folder.id)?;
        let files = files.into_iter().filter(|file| !file.missing);
        let files = files.map(|file| (file.id, file.path));
        let raw = catalog.raw_files(folder.id)?.into_iter();
        for (photo, path) in files.chain(raw.map(|(photo, raw)| (photo, raw.path))) {
            if let Some(&index) = there.get(&key(&place, &path)) {
                found[index] = true;
                both.entry(photo).or_default().push(index);
            }
        }
    }
    let mut values: BTreeMap<(&str, String), Vec<PhotoId>> = BTreeMap::new();
    for (photo, files) in &both {
        let marks = files.iter().map(|&index| &photos[index].marks[..]);
        for mark in lightroom::together(marks) {
            values.entry(given(mark)).or_default().push(*photo);
        }
    }
    let given = values.into_iter().map(|((field, value), photos)| Given {
        field: field.into(),
        value,
        photos,
    });
    let unknown = found.iter().filter(|found| !**found).count();
    Ok((both.into_keys().collect(), given.collect(), unknown))
}
