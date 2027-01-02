//! Whether the disks are there that a long task needs. Everything that copies, moves, writes or
//! removes files asks here after a failure, so that a disk that has left is never taken for
//! files that are broken or gone. What could not be reached waits; see
//! `coordinator/paused.rs`.

use crate::volumes::{volume_of, ListVolumes, Volume};
use memories_catalog::{Folder, OnVolume};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// A file or folder that a task needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Need {
    pub path: PathBuf,
    /// The disk it was on, if that can be recognized.
    pub disk: Option<OnVolume>,
    /// Files are written into it.
    pub target: bool,
    /// It counts as away whenever it is not there, as folders of the library do. Of others, one
    /// that was deleted from a disk that is there is not waited for.
    pub must: bool,
}

impl Need {
    pub fn new(path: &Path, target: bool) -> Self {
        Self {
            path: path.to_owned(),
            disk: None,
            target,
            must: target,
        }
    }

    pub fn of(folder: &Folder) -> Self {
        Self {
            disk: folder.volume.clone(),
            must: true,
            ..Self::new(&folder.path, false)
        }
    }

    /// The same, with the disk that it is on now. If it is away already, the folders of the
    /// library can tell.
    pub fn on_its_disk(mut self, volumes: &[Volume], folders: &[Folder]) -> Self {
        if self.disk.is_none() && self.path.exists() {
            self.disk = volume_of(volumes, &self.path);
        }
        if self.disk.is_none() {
            self.disk = folders.iter().find_map(|folder| {
                let inside = self.path.strip_prefix(&folder.path).ok()?;
                let known = folder.volume.as_ref()?;
                Some(OnVolume {
                    id: known.id.clone(),
                    path: known.path.join(inside),
                })
            });
        }
        self
    }

    /// Where it is now, which is somewhere else if its disk has got another letter. `None`
    /// while it is away.
    pub fn now(&self, volumes: &[Volume]) -> Option<PathBuf> {
        let known = self.disk.as_ref().filter(|_| !volumes.is_empty());
        if let Some(known) = known {
            let here = volume_of(volumes, &self.path);
            if here.is_none_or(|here| here.id != known.id) {
                // Another disk, or only the empty place of it, can be there.
                let same = |volume: &&Volume| volume.id.as_ref() == Some(&known.id);
                let roots = volumes.iter().filter(same).map(|volume| &volume.root);
                let mut paths = roots.map(|root| match known.path.as_os_str().is_empty() {
                    // Joining nothing would add a separator.
                    true => root.clone(),
                    false => root.join(&known.path),
                });
                return paths.find(|path| path.exists());
            }
        }
        let there = match self.path.symlink_metadata() {
            Ok(_) => !self.must || self.path.is_dir(),
            Err(error) => match error.kind() {
                _ if self.must => false,
                // The folder around it is there, so it was deleted.
                ErrorKind::NotFound => self.path.parent().is_some_and(Path::is_dir),
                ErrorKind::PermissionDenied => true,
                _ => false,
            },
        };
        there.then(|| self.path.clone())
    }
}

/// The places of one job, and which of them are known to be away.
pub(crate) struct Reach<'a> {
    volumes: &'a ListVolumes,
    places: Vec<Need>,
    away: Mutex<Vec<Need>>,
}

impl<'a> Reach<'a> {
    pub fn new(volumes: &'a ListVolumes, places: Vec<Need>) -> Self {
        Self {
            volumes,
            places,
            away: Mutex::default(),
        }
    }

    /// The innermost one around this file.
    fn around(&self, path: &Path) -> Option<&Need> {
        let around = self.places.iter().filter(|p| path.starts_with(&p.path));
        around.max_by_key(|place| place.path.components().count())
    }

    fn is_known(&self, place: &Need) -> bool {
        let away = self.away.lock().unwrap_or_else(PoisonError::into_inner);
        away.contains(place)
    }

    fn look(&self, place: &Need) -> bool {
        if self.is_known(place) {
            return true;
        }
        let away = place.now(&(self.volumes)()).as_ref() != Some(&place.path);
        if away {
            let mut all = self.away.lock().unwrap_or_else(PoisonError::into_inner);
            all.push(place.clone());
        }
        away
    }

    /// After something failed with this file: whether its disk is away, and not the file broken.
    pub fn lost(&self, path: &Path) -> bool {
        self.around(path).is_some_and(|place| self.look(place))
    }

    /// Whether that is known already, so that nothing has to be tried with this file.
    pub fn skips(&self, path: &Path) -> bool {
        self.around(path).is_some_and(|place| self.is_known(place))
    }

    /// Whether a folder that is written into is away.
    pub fn no_target(&self) -> bool {
        let mut targets = self.places.iter().filter(|place| place.target);
        targets.any(|place| self.look(place))
    }

    pub fn has_lost(&self) -> bool {
        let away = self.away.lock().unwrap_or_else(PoisonError::into_inner);
        !away.is_empty()
    }

    /// Looks at all of them.
    pub fn look_at_all(&self) {
        let volumes = (self.volumes)();
        for place in &self.places {
            if place.now(&volumes).as_ref() != Some(&place.path) && !self.is_known(place) {
                let mut all = self.away.lock().unwrap_or_else(PoisonError::into_inner);
                all.push(place.clone());
            }
        }
    }

    pub fn away(self) -> Vec<Need> {
        self.away
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Like [`Reach::each`], with several files at the same time.
    pub fn each_at_once<T: Clone + Sync>(
        &self,
        files: &[T],
        path: impl Fn(&T) -> &Path + Sync,
        stop: &(dyn Fn() -> bool + Sync),
        act: impl Fn(&T) -> std::io::Result<()> + Sync,
        failed: impl Fn(&T, std::io::Error) + Sync,
    ) -> Vec<T> {
        let rest = Mutex::new(Vec::new());
        memories_scheduler::split(crate::coordinator::PARALLEL_COPIES, files.len(), &|i| {
            memories_scheduler::alive();
            let (file, path) = (&files[i], path(&files[i]));
            let is_target = |place: &Need| place.target && self.is_known(place);
            let left = if stop() || self.skips(path) || self.places.iter().any(is_target) {
                true
            } else {
                act(file).is_err_and(|error| {
                    let lost = self.lost(path) || self.no_target();
                    if !lost {
                        failed(file, error);
                    }
                    lost
                })
            };
            if left {
                let mut rest = rest.lock().unwrap_or_else(PoisonError::into_inner);
                rest.push(i);
            }
        });
        let mut rest = rest.into_inner().unwrap_or_else(PoisonError::into_inner);
        rest.sort_unstable();
        rest.into_iter().map(|i| files[i].clone()).collect()
    }

    /// Does something with each of these files. Returns those whose disk is away, and those
    /// that were not begun because it was stopped. `failed` hears of all other failures.
    pub fn each<T: Clone>(
        &self,
        files: &[T],
        path: impl Fn(&T) -> &Path,
        stop: &dyn Fn() -> bool,
        mut act: impl FnMut(usize, &T) -> std::io::Result<()>,
        mut failed: impl FnMut(&T, std::io::Error),
    ) -> Vec<T> {
        let mut rest = Vec::new();
        for (i, file) in files.iter().enumerate() {
            memories_scheduler::alive();
            if stop() || self.skips(path(file)) {
                rest.push(file.clone());
                continue;
            }
            if let Err(error) = act(i, file) {
                match self.lost(path(file)) || self.no_target() {
                    true => rest.push(file.clone()),
                    false => failed(file, error),
                }
            }
            if self.places.iter().any(|p| p.target && self.is_known(p)) {
                rest.extend_from_slice(&files[i + 1..]);
                break;
            }
        }
        rest
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::Arc;

    fn volume(id: &str, root: &Path) -> Volume {
        Volume {
            id: Some(id.into()),
            root: root.into(),
            name: String::new(),
            removable: true,
        }
    }

    #[test]
    fn a_disk_that_left_is_told_from_a_file_that_was_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let [e, f] = ["e", "f"].map(|name| dir.path().join(name));
        fs::create_dir_all(e.join("photos")).unwrap();
        let on_e = [volume("one", &e)];
        let photos = Need::new(&e.join("photos"), false).on_its_disk(&on_e, &[]);
        assert_eq!(photos.now(&on_e), Some(e.join("photos")));
        // Only the place of the disk is left, or another disk is at it.
        assert_eq!(photos.now(&[volume("other", &f)]), None);
        assert_eq!(photos.now(&[volume("other", &e)]), None);
        // It is back under another letter.
        fs::create_dir_all(f.join("photos")).unwrap();
        assert_eq!(photos.now(&[volume("one", &f)]), Some(f.join("photos")));
        // Without a name of the disk, the folder around it tells.
        let unknown = |path: &str, target| Need::new(&dir.path().join(path), target);
        assert!(unknown("e/deleted", false).now(&[]).is_some());
        assert!(unknown("g/photos", false).now(&[]).is_none());
        assert!(unknown("e/deleted", true).now(&[]).is_none());
    }

    #[test]
    fn what_is_on_a_disk_that_is_away_comes_back_as_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("here/photos")).unwrap();
        fs::write(dir.path().join("here/photos/a"), "a").unwrap();
        let volumes: ListVolumes = Arc::new(Vec::new);
        let folders = ["here/photos", "away/photos"].map(|path| dir.path().join(path));
        let places = folders.iter().map(|path| Need::new(path, false)).collect();
        let reach = Reach::new(&volumes, places);
        let files = [
            "here/photos/a",
            "away/photos/b",
            "here/photos/c",
            "away/photos/d",
        ];
        let files = files.map(|path| dir.path().join(path));
        let (mut tried, mut failed) = (0, Vec::new());
        let rest = reach.each(
            &files,
            |path| path,
            &|| false,
            |_, path| {
                tried += 1;
                fs::read(path).map(drop)
            },
            |path, _| failed.push(path.clone()),
        );
        assert_eq!(rest, [files[1].clone(), files[3].clone()]);
        assert_eq!((tried, failed), (3, vec![files[2].clone()]));
        assert_eq!(reach.away().len(), 1);
    }
}
