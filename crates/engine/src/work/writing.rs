//! Tasks that go through a list of files: copies for a second disk, dates and what the user
//! said for other programs, and taking those back. Only after the user has confirmed them; see
//! `CLAUDE.md`. All of them say in the same way what is left because a disk is away.

use super::*;
use crate::second_disk::Copied;
use crate::side_files::{self, SideFilesUndone};
use crate::write_times::{self, Dated, TimesRestored, TimesWritten};
use crate::SideFiles;
use memories_ingest::Said;

/// How one of them went.
#[derive(Clone, Debug)]
pub(crate) enum Did {
    Copied(Copied),
    /// With the files that it was about.
    Times(TimesWritten, Vec<PathBuf>),
    OldTimes(TimesRestored, Vec<PathBuf>),
    SideFiles(SideFiles),
    NoSideFiles(SideFilesUndone),
}

impl Did {
    /// `None` if it is another kind of task.
    pub fn nothing(task: &Asked) -> Option<Self> {
        Some(match task {
            Asked::Copy(..) => Self::Copied(Default::default()),
            Asked::Times(_) => Self::Times(Default::default(), Vec::new()),
            Asked::OldTimes => Self::OldTimes(Default::default(), Vec::new()),
            Asked::SideFiles(..) => Self::SideFiles(Default::default()),
            Asked::NoSideFiles => Self::NoSideFiles(Default::default()),
            Asked::Bring(..) | Asked::Export(..) | Asked::Remove(..) => return None,
        })
    }

    /// Nothing more of it can be done, for this reason.
    pub fn failed(task: &Asked, why: &str) -> Option<Self> {
        let mut out = Self::nothing(task)?;
        match &mut out {
            Self::Copied(done) => {
                (done.failed, done.error) = (task.left(), Some(why.into()));
            }
            Self::Times(done, _) => done.kept = task.left(),
            Self::SideFiles(done) => done.failed = task.left(),
            Self::OldTimes(..) | Self::NoSideFiles(_) => {}
        }
        Some(out)
    }

    pub fn add(&mut self, other: Self) {
        match (self, other) {
            (Self::Copied(all), Self::Copied(new)) => all.add(new),
            (Self::Times(all, files), Self::Times(new, more)) => {
                all.add(new);
                files.extend(more);
            }
            (Self::OldTimes(all, files), Self::OldTimes(new, more)) => {
                all.add(new);
                files.extend(more);
            }
            (Self::SideFiles(all), Self::SideFiles(new)) => all.add(new),
            (Self::NoSideFiles(all), Self::NoSideFiles(new)) => all.add(new),
            _ => {}
        }
    }
}

impl Context {
    /// Gives how it went, and what is left.
    pub(super) fn write(
        &self,
        task: &Asked,
        said: &[(PhotoId, Said)],
        reach: &Reach,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<(Did, Option<Asked>)> {
        let path = |photo: PhotoId| self.catalog.photo_path(photo).ok();
        let some = |is_empty: bool, rest: Asked| (!is_empty).then_some(rest);
        Some(match task {
            Asked::Copy(folder, files) => {
                let on = |done| self.event(Event::SecondDisk(SecondDisk::Copying(done)));
                let (done, rest) = second_disk::copy(folder, files, reach, stop, &on);
                let rest = some(rest.is_empty(), Asked::Copy(folder.clone(), rest.into()));
                (Did::Copied(done), rest)
            }
            Asked::Times(all) => {
                let with_path =
                    |(photo, taken): &(PhotoId, i64)| Some((*photo, path(*photo)?, *taken));
                let all: Vec<Dated> = all.iter().filter_map(with_path).collect();
                let (done, rest) = write_times::write_all(&self.library, &all, reach, stop);
                let left: HashSet<PhotoId> = rest.iter().map(|(photo, ..)| *photo).collect();
                let files = all.into_iter().filter(|(photo, ..)| !left.contains(photo));
                let files = files.map(|(_, path, _)| path).collect();
                let rest: Vec<_> = rest.iter().map(|(photo, _, at)| (*photo, *at)).collect();
                let rest = some(rest.is_empty(), Asked::Times(rest));
                (Did::Times(done, files), rest)
            }
            Asked::SideFiles(_, add) => {
                let all = said.iter().filter_map(|(photo, said)| {
                    let path = path(*photo)?;
                    Some((*photo, path, said.clone()))
                });
                let all: Vec<_> = all.collect();
                let (done, rest) = side_files::write_all(&self.library, &all, *add, reach, stop);
                let rest = some(rest.is_empty(), Asked::SideFiles(rest, *add));
                (Did::SideFiles(done), rest)
            }
            // Both have a list of their own, in which all stays that could not be done.
            Asked::OldTimes => {
                let (done, files) = write_times::restore(&self.library, reach, stop);
                let rest = reach.has_lost().then(|| task.clone());
                (Did::OldTimes(done, files), rest)
            }
            Asked::NoSideFiles => {
                let done = side_files::undo(&self.library, reach, stop);
                let rest = reach.has_lost().then(|| task.clone());
                (Did::NoSideFiles(done), rest)
            }
            Asked::Bring(..) | Asked::Export(..) | Asked::Remove(..) => return None,
        })
    }

    /// What can be taken back now.
    pub(super) fn tell_what_was_written(&self, task: &Asked) {
        match task {
            Asked::Times(_) | Asked::OldTimes => {
                let [jpeg, beside] = write_times::kept(&self.library);
                self.event(Event::OldDates { jpeg, beside });
            }
            Asked::SideFiles(..) | Asked::NoSideFiles => {
                let kept = side_files::kept(&self.library);
                self.event(Event::SideFilesKept(kept));
            }
            _ => {}
        }
    }
}
