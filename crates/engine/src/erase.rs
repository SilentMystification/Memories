//! Destroys what was found out about faces, when the user turns that off and wants it. The
//! library is closed meanwhile, because its files are written anew: what is only deleted stays
//! in unused parts of a database.
//!
//! What was asked for is noted first. If it is interrupted, or something was in the way, it is
//! done at the next start, before the library opens.

use crate::habits::Habits;
use crate::people::file_of;
use crate::BACKUPS;
use memories_catalog::backup::{backups, CATALOG};
use memories_catalog::{erase_faces as erase_in, FaceNumbers};
use memories_faces::MODELS;
use memories_log::{info, warn};
use memories_thumbdb::{Options, ThumbDb};
use std::fs;
use std::path::{Path, PathBuf};

const NOTE: &str = "erase-faces.txt";

/// What goes. Photos never do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EraseFaces {
    /// All of the others.
    Everything,
    /// Faces, what was said about them, and the groups of people.
    People,
    /// Faces and what was said about them. The groups stay.
    Metadata,
    /// The models that were downloaded.
    Model,
    /// The numbers of faces, by which people are recognized.
    Training,
}

impl EraseFaces {
    pub const ALL: [Self; 5] = [
        Self::Everything,
        Self::People,
        Self::Metadata,
        Self::Model,
        Self::Training,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Everything => "everything",
            Self::People => "people",
            Self::Metadata => "metadata",
            Self::Model => "model",
            Self::Training => "training",
        }
    }
}

/// Erases it in the library in this folder, which has to be closed. `progress` hears how much
/// is done, from 0 to 1. Backups are not touched, unless the user wants that.
pub fn erase_faces(
    library: &Path,
    what: EraseFaces,
    in_backups: bool,
    progress: &mut dyn FnMut(f64),
) -> Result<(), String> {
    // No other window of the program can open it meanwhile.
    let _alone = ThumbDb::open(&library.join("thumbs"), Options::default());
    let _alone = _alone.map_err(|error| error.to_string())?;
    let note = match in_backups {
        true => format!("{} {BACKUPS}", what.name()),
        false => what.name().to_owned(),
    };
    let noted = memories_faults::whole::replace(&library.join(NOTE), note.as_bytes());
    noted.map_err(|error| error.to_string())?;
    run(library, what, in_backups, progress)
}

/// Goes on with what was not finished. Nobody waits for it, and the library can be used if it
/// is not possible.
pub(crate) fn finish(library: &Path) {
    let Ok(name) = fs::read_to_string(library.join(NOTE)) else {
        return;
    };
    let (name, more) = name.split_once(' ').unwrap_or((&name, ""));
    let what = EraseFaces::ALL.into_iter().find(|what| what.name() == name);
    // Somebody else has written there.
    let Some(what) = what else { return };
    if let Err(error) = run(library, what, more == BACKUPS, &mut |_| {}) {
        warn!("faces are not completely erased: {error}");
    }
}

fn run(
    library: &Path,
    what: EraseFaces,
    in_backups: bool,
    progress: &mut dyn FnMut(f64),
) -> Result<(), String> {
    use EraseFaces::{Everything, Metadata, Model, People};
    info!("erasing faces: {}", what.name());
    let mut problem = None;
    let mut note = |path: &Path, error: String| {
        warn!("{}: {error}", path.display());
        problem.get_or_insert(format!("{}: {error}", path.display()));
    };
    if matches!(what, Everything | Model) {
        for model in &MODELS {
            let file = file_of(library, model);
            if let Err(error) = remove(&file) {
                note(&file, error);
            }
        }
    }
    if what != Model {
        // The numbers belong to faces, and mean nothing without them.
        let file = library.join(FaceNumbers::FILE);
        for end in ["", "-wal", "-shm"] {
            let mut file = file.clone().into_os_string();
            file.push(end);
            let file = PathBuf::from(file);
            if let Err(error) = remove(&file) {
                note(&file, error);
            }
        }
    }
    let catalog = library.join(CATALOG);
    let faces = matches!(what, Everything | People | Metadata);
    let groups = matches!(what, Everything | People);
    let mut files = vec![catalog.clone()];
    if in_backups && faces {
        files.extend(backups(&library.join(BACKUPS)).into_iter().map(|b| b.path));
        // Of the folder that gets each backup too.
        if let Some(other) = other_backups(&catalog) {
            match other.is_dir() {
                true => files.extend(backups(&other).into_iter().map(|b| b.path)),
                false => note(&other, "it is not there".into()),
            }
        }
    }
    let sizes: Vec<u64> = files
        .iter()
        .map(|file| file.metadata().map_or(1, |info| info.len().max(1)))
        .collect();
    let all: u64 = sizes.iter().sum();
    let mut done = 0;
    for (file, size) in files.iter().zip(sizes) {
        progress(done as f64 / all as f64);
        let result = match faces {
            true => in_catalog(file, groups),
            false => turn_off(file),
        };
        if let Err(error) = result {
            note(file, error);
        }
        done += size;
    }
    progress(1.0);
    match problem {
        None => remove(&library.join(NOTE)),
        Some(problem) => Err(problem),
    }
}

fn remove(file: &Path) -> Result<(), String> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
        _ => Ok(()),
    }
}

fn other_backups(catalog: &Path) -> Option<PathBuf> {
    let catalog = memories_catalog::Catalog::open(catalog).ok()?;
    let folder = catalog.setting("backup").ok()??;
    (!folder.is_empty()).then(|| folder.into())
}

fn turn_off(file: &Path) -> Result<(), String> {
    let catalog = memories_catalog::Catalog::open(file).map_err(|error| error.to_string())?;
    let saved = catalog.save_setting("recognize_people".into(), "false".into());
    saved.wait().map_err(|error| error.to_string())
}

fn in_catalog(file: &Path, groups: bool) -> Result<(), String> {
    // Backups are known by when they were made.
    let time = file.metadata().and_then(|info| info.modified());
    let setting = |name: &str, old: &str| match name {
        "recognize_people" => Some("false".to_owned()),
        // What was searched for can have names in it.
        "searches" if groups => {
            let mut habits = Habits::read(old);
            habits
                .0
                .retain(|habit| !habit.text.to_lowercase().contains("person"));
            Some(habits.text())
        }
        _ => None,
    };
    erase_in(file, groups, &setting).map_err(|error| error.to_string())?;
    if let (Ok(time), Ok(file)) = (time, fs::File::options().write(true).open(file)) {
        let _ = file.set_modified(time);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_catalog::{Catalog, FaceTold, FoundFace, Looked, PERSON};

    /// Whether any file of the library has these bytes.
    fn is_somewhere(folder: &Path, text: &str) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                out.extend(is_somewhere(&path, text));
            } else {
                let bytes = fs::read(&path).unwrap();
                if bytes
                    .windows(text.len())
                    .any(|part| part == text.as_bytes())
                {
                    out.push(path);
                }
            }
        }
        out
    }

    fn library(dir: &Path) {
        let catalog = Catalog::open(&dir.join(CATALOG)).unwrap();
        let folder = catalog.add_folder("/photos".into()).wait().unwrap();
        let photo = memories_catalog::NewPhoto {
            serial: None,
            path: "a.jpg".into(),
            raw: None,
            file_size: 1,
            modified: 1,
            taken: None,
            device: None,
            location: None,
            shot: Default::default(),
            lens: None,
            caption: None,
            width: 60,
            height: 40,
            duration: 0,
        };
        catalog.put_photos(folder, vec![photo]).wait().unwrap();
        let photo = catalog.snapshot().photos.id[0];
        let found = FoundFace {
            rect: [1, 2, 3, 4],
            sure: 90,
        };
        let key = memories_catalog::source_key(1, 1);
        let looked: Looked = (photo, key, vec![found]);
        let faces = catalog.set_faces(vec![looked]).wait().unwrap();
        catalog
            .assign(vec![photo], PERSON, "Rosalinde Quux")
            .wait()
            .unwrap();
        catalog
            .assign(vec![photo], "Group", "Holiday")
            .wait()
            .unwrap();
        let person = catalog
            .snapshot()
            .fields
            .person("Rosalinde Quux")
            .unwrap()
            .id;
        let told = FaceTold {
            person: Some(person),
            ..Default::default()
        };
        catalog
            .tell_faces(vec![(faces[0][0], told)])
            .wait()
            .unwrap();
        for (name, value) in [
            ("recognize_people", "true"),
            (
                "searches",
                "3 20000 person:\"rosalinde quux\"\n1 20000 beach\n",
            ),
        ] {
            catalog
                .save_setting(name.into(), value.into())
                .wait()
                .unwrap();
        }
        let numbers = FaceNumbers::open(&dir.join(FaceNumbers::FILE), "a").unwrap();
        numbers
            .put(&[(faces[0][0], b"NUMBERSOFAFACE".map(|b| b as i8).to_vec())])
            .unwrap();
        fs::create_dir_all(dir.join("models")).unwrap();
        fs::write(file_of(dir, &MODELS[0]), "model").unwrap();
        drop(catalog);
        let reason = memories_catalog::backup::Reason::Usual;
        memories_catalog::backup::back_up(&dir.join(CATALOG), &dir.join(BACKUPS), reason).unwrap();
    }

    #[test]
    fn nothing_is_left_of_what_was_erased() {
        for (what, in_backups) in EraseFaces::ALL
            .into_iter()
            .flat_map(|what| [(what, false), (what, true)])
        {
            let dir = tempfile::tempdir().unwrap();
            let dir = dir.path();
            library(dir);
            assert_eq!(
                is_somewhere(dir, "Rosalinde").len(),
                2,
                "also in the backup"
            );
            assert!(!is_somewhere(dir, "NUMBERSOFAFACE").is_empty());
            let made = backups(&dir.join(BACKUPS))[0].made;
            let backup = backups(&dir.join(BACKUPS))[0].path.clone();
            let before = fs::read(&backup).unwrap();
            let mut last = 0.0;
            erase_faces(dir, what, in_backups, &mut |share| {
                assert!(share >= last);
                last = share;
            })
            .unwrap();
            assert_eq!(last, 1.0);
            let names = is_somewhere(dir, "osalinde");
            let groups = matches!(what, EraseFaces::Everything | EraseFaces::People);
            let expected = match (groups, in_backups) {
                (true, true) => 0,
                (true, false) => 1,
                _ => 2,
            };
            if !in_backups {
                assert!(fs::read(&backup).unwrap() == before, "a backup was touched");
            }
            assert_eq!(names.len(), expected, "{what:?}: {names:?}");
            let numbers = is_somewhere(dir, "NUMBERSOFAFACE").len();
            assert_eq!(numbers > 0, what == EraseFaces::Model, "{what:?}");
            let model = file_of(dir, &MODELS[0]).exists();
            let kept = !matches!(what, EraseFaces::Everything | EraseFaces::Model);
            assert_eq!(model, kept, "{what:?}");
            assert_eq!(backups(&dir.join(BACKUPS))[0].made, made);
            assert!(!dir.join(NOTE).exists());
            // Everything else is still there.
            for file in [
                dir.join(CATALOG),
                backups(&dir.join(BACKUPS))[0].path.clone(),
            ] {
                let catalog = Catalog::open(&file).unwrap();
                let snapshot = catalog.snapshot();
                assert_eq!(snapshot.photos.len(), 1);
                assert!(snapshot
                    .fields
                    .values
                    .iter()
                    .any(|value| value.name == "Holiday"));
                let main = file.ends_with(CATALOG);
                let faces = matches!(what, EraseFaces::Model | EraseFaces::Training)
                    || !main && !in_backups;
                assert_eq!(snapshot.photos.faces.len(), faces as usize, "{what:?}");
                if main {
                    let off = catalog.setting("recognize_people").unwrap();
                    assert_eq!(off.as_deref(), Some("false"));
                    let searches = catalog.setting("searches").unwrap().unwrap();
                    assert!(searches.contains("beach"));
                }
            }
        }
    }

    #[test]
    fn what_was_interrupted_is_done_at_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        library(dir);
        finish(dir);
        assert_eq!(
            is_somewhere(dir, "Rosalinde").len(),
            2,
            "nobody has asked for it"
        );
        fs::write(dir.join(NOTE), "everything").unwrap();
        finish(dir);
        assert_eq!(is_somewhere(dir, "osalinde").len(), 1, "only in the backup");
        fs::write(dir.join(NOTE), format!("everything {BACKUPS}")).unwrap();
        finish(dir);
        assert!(is_somewhere(dir, "osalinde").is_empty());
        assert!(!dir.join(NOTE).exists());
    }
}
