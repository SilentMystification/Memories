//! What is told in place of a job that fails or hangs, so that nobody waits for it and the
//! user knows. See [`memories_scheduler::Fallback`].

use crate::bring::Brought;
use crate::coordinator::Command;
use crate::lightroom::Outcome;
use crate::reach::Need;
use crate::work::{Events, Work};
use crate::{Event, Update};
use memories_core::PhotoId;
use memories_scheduler::{Fallback, Trouble};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

/// For work that shows after each file that it goes on, or is short.
const USUAL: Duration = Duration::from_secs(2 * 60);
/// For work on all of a large library that cannot show it.
const LONG: Duration = Duration::from_secs(20 * 60);

/// How the text about something in Memories that failed ends, if no job is known.
const GOES_ON: &str = "Other tasks continue.";

/// How the text about a job that failed begins.
pub const ENCOUNTERED: &str = "Memories had a failure. ";

/// Whether a problem is about the program itself, and not about a file or a drive.
pub fn is_failure(problem: &str) -> bool {
    problem.ends_with(GOES_ON) || problem.starts_with(ENCOUNTERED)
}

/// A job that has failed.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Failed {
    pub work: &'static str,
    /// What it was about, if that was a single photo.
    pub photo: Option<PhotoId>,
    pub trouble: Trouble,
    /// How long it was waited for, if it was stuck.
    pub waited: Duration,
}

impl Failed {
    /// Whether it is one of those that [`crate::Engine::try_again`] does anew.
    pub fn can_try_again(&self) -> bool {
        matches!(
            self.work,
            "read text" | "look for faces" | "see what a photo shows"
        )
    }

    /// For people, in Simplified Technical English. `file` is the name of that photo.
    pub fn text(&self, file: Option<&str>) -> String {
        let deed = match (self.work, file) {
            ("read text", Some(file)) => format!("read the text in {file}"),
            (work, Some(file)) => format!("{work}: {file}"),
            (work, None) => work.to_owned(),
        };
        match self.trouble {
            Trouble::Panicked => {
                format!("{ENCOUNTERED}It could not {deed}. {GOES_ON}")
            }
            Trouble::Stuck => {
                let time = match self.waited.as_secs() {
                    seconds if seconds > 300 => format!("{} minutes", seconds / 60),
                    seconds => format!("{seconds} seconds"),
                };
                format!(
                    "{ENCOUNTERED}It could not {deed}. There was no response for {time}. The \
                     drive or the graphics driver can be the cause."
                )
            }
        }
    }
}

pub(crate) enum Answer {
    Tell(Command),
    Show(Event),
}
use Answer::{Show, Tell};

/// As a verb, for people.
fn deed(work: &Work) -> &'static str {
    match work {
        Work::Thumbnail { .. } => "make a thumbnail",
        Work::Original { .. } | Work::Plain(..) => "open a photo",
        Work::Write(..) => work.name(),
        Work::SecondDisk(..) => "look at the second disk",
        Work::CleanUp(..) => "look for photos to do without",
        Work::BestShot(_) => "compare the shots of a burst",
        Work::Stereo(_) => "open a photo in 3D",
        Work::Layout { .. } => "arrange the photos",
        Work::Lightroom(..) => "read a catalog of Lightroom",
        Work::BackUp(..) | Work::BackUpForMerges(_) => "make a backup",
        Work::Room(_) => "look at the free space",
        Work::CheckLibrary => "check the library",
        Work::FindWayBack => "find a backup that is good",
        Work::Export(..) => "export a photo",
        Work::Pins(..) => "find the places of photos",
        Work::Metadata(..) => "read what files say about their photos",
        work => work.name(),
    }
}

fn photo_of(work: &Work) -> Option<PhotoId> {
    match work {
        Work::Thumbnail { photo, .. } | Work::Original { photo, .. } => Some(*photo),
        Work::Export(photo, ..) | Work::Merge(photo, _) | Work::Plain(photo, _) => Some(*photo),
        Work::Recognition(job) => job.photo(),
        Work::OpenVideo(photo, _) => Some(*photo),
        Work::Stereo(files) => files.first().copied(),
        _ => None,
    }
}

/// The least that lets everybody else go on. What the job was to find is taken as not there,
/// and is looked for again at the next occasion. What would be asked for again at once is not
/// answered at all: another one would only hang as well.
fn answers(work: &Work, why: &str) -> Vec<Answer> {
    match work {
        Work::Sample(_)
        | Work::Cameras(_)
        | Work::Space(_)
        | Work::CheckLibrary
        | Work::SaveProfile
        | Work::ClearUp(..)
        | Work::FindDisks(..)
        | Work::FindCards
        | Work::TryHeic(_)
        | Work::Examples(..)
        | Work::Compare(_)
        | Work::World
        | Work::Pins(..) => Vec::new(),
        // A network drive that does not answer must not end the looks for all others.
        Work::Drives(..) => vec![Tell(Command::DrivesStuck)],
        Work::Devices => vec![Show(Event::Devices(Vec::new()))],
        Work::ListFolder(folder) => vec![Show(Event::Folders(folder.clone(), Vec::new()))],
        Work::PhotosOf(view, _) => vec![Show(Event::PhotosOf(*view, Vec::new()))],
        Work::FindFile(view, name) => {
            vec![Show(Event::FileFound(*view, name.clone(), None))]
        }
        Work::Recognition(job) => job.answers(why),
        Work::LookForUpdate(.., asked) => {
            let mut out = vec![Tell(Command::LookedForUpdate(false))];
            if *asked {
                out.push(Show(Event::Update(Update::Failed(why.into()))));
            }
            out
        }
        Work::InstallUpdate(..) => vec![
            Tell(Command::UpdateDone),
            Show(Event::Update(Update::Failed(why.into()))),
        ],
        Work::BackUpForMerges(_) => vec![Show(Event::MergesRefused(why.into()))],
        Work::BackUp(..) => vec![Tell(Command::BackedUp(false))],
        Work::Room(_) => vec![Tell(Command::Room(false))],
        Work::FindWayBack => vec![Show(Event::LibraryDamaged(None))],
        // Nothing in it is marked as missing by this.
        Work::Scan(folder, ..) => vec![Tell(Command::Scanned {
            folder: *folder,
            files: Vec::new(),
        })],
        Work::Metadata(_, files, _) => {
            vec![Tell(Command::MetadataRead(files.len(), files.len()))]
        }
        // A phone that leaves or breaks can hang its driver. The import waits until it answers.
        Work::Plan(paths, by, into, ..) if paths.iter().any(|p| crate::phones::is_stage(p)) => {
            let nothing = crate::work::Planned {
                away: paths.iter().map(|p| Need::new(p, false)).collect(),
                stuck: true,
                ..crate::work::Planned::nothing(by.0, into, Brought::default())
            };
            vec![Tell(Command::Planned(nothing))]
        }
        Work::Plan(_, by, into, ..) => {
            let nothing = Brought {
                error: Some(why.into()),
                ..Default::default()
            };
            let nothing = crate::work::Planned::nothing(by.0, into, nothing);
            vec![Tell(Command::Planned(nothing))]
        }
        Work::Bring(shots, ..) => {
            let nothing = Brought {
                failed: shots.iter().map(crate::bring::Shot::photos).sum(),
                error: Some(why.into()),
                ..Default::default()
            };
            vec![Tell(Command::Brought(
                nothing,
                Default::default(),
                Vec::new(),
            ))]
        }
        Work::Export(photo, ..) => {
            vec![Tell(Command::Exported(*photo, Err(why.into()), Vec::new()))]
        }
        Work::Layout { .. } => vec![Tell(Command::LayoutFailed)],
        Work::Duplicates(..) => vec![Tell(Command::DuplicatesFound(None))],
        Work::FindOriginal(_) => vec![Tell(Command::FoldersSearched(None))],
        Work::Lenses(_, true) => Vec::new(),
        // What was written before it failed is read at the next scan.
        Work::Write(id, task, ..) => {
            let failed = crate::work::Did::failed(task, why);
            let failed = failed.map(|did| Tell(Command::Written(*id, did, None, Vec::new())));
            failed.into_iter().collect()
        }
        Work::CleanUp(..) => vec![Show(Event::Cleanup(crate::Cleanup::Stopped))],
        Work::BestShot(shots) => vec![Show(Event::BestShot(crate::BestShot {
            shots: shots.clone(),
            unread: shots.len(),
            ..Default::default()
        }))],
        Work::SecondDisk(..) => vec![Show(Event::SecondDisk(crate::SecondDisk::Stopped))],
        Work::Lenses(_, false) => vec![Tell(Command::LensesFound(Vec::new()))],
        Work::Merge(photo, _) => vec![Tell(Command::Merged(*photo, Err(why.into())))],
        Work::Review(_) => vec![Show(Event::Review(Arc::default()))],
        Work::ChooseRemovals => vec![Tell(Command::RemovalsChosen(Vec::new()))],
        Work::Spread(into, true) => {
            vec![Tell(Command::GatherPlanned(Vec::new(), into.clone(), true))]
        }
        Work::Spread(_, false) => vec![Show(Event::Spread(Default::default()))],
        Work::PlanRemoval(..) => vec![Tell(Command::RemovalPlanned(Vec::new(), Vec::new()))],
        Work::Remove(_) => vec![Tell(Command::RemovalDone(Some(why.into()), Vec::new()))],
        Work::Check(_) => vec![Tell(Command::Checked(false))],
        Work::Verify(after) => vec![Tell(Command::Verified(Some(*after), false))],
        Work::Lightroom(sources, _) => {
            let all = sources.iter();
            let all = all.map(|source| (source.id, Outcome::Failed(why.into())));
            vec![Tell(Command::LightroomRead(all.collect()))]
        }
        Work::HashRaw(_) => vec![Tell(Command::RawHashed(None))],
        Work::Locate(_) => vec![Tell(Command::LocationsRead(None, false))],
        Work::Created(_) => vec![Tell(Command::CreatedRead(None))],
        Work::Thumbnail { photo, .. } => vec![Tell(Command::ThumbFailed(*photo))],
        Work::Original {
            photo,
            px,
            cancelled,
            ..
        } => vec![
            Show(Event::Unreadable(*photo)),
            Tell(Command::OriginalDone(*photo, *px, cancelled.clone())),
        ],
        Work::Plain(photo, _) => vec![Show(Event::Plain(*photo, None))],
        Work::Stereo(files) => {
            let first = files.first();
            let none = |file: &PhotoId| Show(Event::Stereo(*file, None));
            first.map(none).into_iter().collect()
        }
        Work::Files(view, _) => vec![Show(Event::Files(*view, Vec::new()))],
        Work::AsJpeg(view, ..) => vec![
            Tell(Command::Converting([0; 2])),
            Show(Event::Files(*view, Vec::new())),
        ],
        Work::OpenVideo(video, _) => {
            let failed = crate::video::Opened::Failed(why.into());
            vec![Show(Event::Video(*video, failed))]
        }
    }
}

fn give_up(work: &Work) -> Duration {
    match work {
        Work::BackUp(..)
        | Work::CheckLibrary
        | Work::FindWayBack
        | Work::BackUpForMerges(_)
        | Work::Lightroom(..)
        | Work::Duplicates(..)
        | Work::Review(_)
        | Work::ChooseRemovals
        | Work::PlanRemoval(..)
        | Work::Remove(_)
        | Work::Bring(..)
        | Work::Plan(..)
        | Work::Scan(..)
        | Work::Merge(..)
        | Work::Layout { .. } => LONG,
        Work::Recognition(job) if job.is_long() => LONG,
        _ => USUAL,
    }
}

pub(crate) fn of_work(work: &Work, commands: &Sender<Command>, events: &Events) -> Fallback {
    let (name, photo) = (deed(work), photo_of(work));
    // What it needs is small, and little compared with the work.
    let answers = answers(work, "it was given up, because it failed or took too long");
    let (commands, events) = (commands.clone(), events.clone());
    let waited = give_up(work);
    Fallback {
        give_up: waited,
        answer: Box::new(move |trouble| {
            for answer in answers {
                match answer {
                    Tell(command) => {
                        let _ = commands.send(command);
                    }
                    Show(event) => events.send(event),
                }
            }
            let _ = commands.send(Command::Failed(Failed {
                work: name,
                photo,
                trouble,
                waited,
            }));
        }),
    }
}

/// For lanes that work on the photos of others.
pub(crate) fn of_photo(
    work: &'static str,
    photo: PhotoId,
    commands: &Sender<Command>,
    answer: Command,
) -> Fallback {
    let commands = commands.clone();
    Fallback {
        give_up: USUAL,
        answer: Box::new(move |trouble| {
            let _ = commands.send(answer);
            let _ = commands.send(Command::Failed(Failed {
                work,
                photo: Some(photo),
                trouble,
                waited: USUAL,
            }));
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_told_about_a_failure_is_known_as_one() {
        let mut failed = Failed {
            work: "load texts",
            photo: None,
            trouble: Trouble::Panicked,
            waited: USUAL,
        };
        assert!(is_failure(&failed.text(None)));
        assert!(!is_failure("IMG_1.jpg cannot be read"));
        (failed.work, failed.trouble) = ("read text", Trouble::Stuck);
        let text = failed.text(Some("IMG_1.jpg"));
        assert!(is_failure(&text), "{text}");
        assert_eq!(
            text,
            "Memories had a failure. It could not read the text in IMG_1.jpg. There was no \
             response for 120 seconds. The drive or the graphics driver can be the cause."
        );
        (failed.work, failed.waited) = ("make a backup", LONG);
        let text = failed.text(None);
        assert!(text.contains("no response for 20 minutes"), "{text}");
    }
}
