//! Large tasks that wait, and how they go on. All of them, whatever they do with files, take the
//! same way:
//!
//! - Each is in the list of unfinished work (`unfinished.rs`) before it begins, with the disks
//!   that it needs.
//! - A worker that fails asks [`crate::reach`] whether the disk is away. What could not be
//!   reached is not counted as failed, but is the rest of the task.
//! - A task with a rest is paused. Others go on meanwhile. [`Work::Drives`] looks for its disks
//!   together with those of the library, and once one is back, the task goes on with the rest.
//! - After a crash or a restart, the same happens with what the list has. Only what changes or
//!   removes files of the user waits for a "yes" then: an earlier one does not count.

use super::*;

/// What the user is told about a task that waits. See [`Event::Paused`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pause {
    /// For [`crate::Engine::go_on`] and [`crate::Engine::drop_paused`].
    pub id: u32,
    pub what: LongTask,
    /// Photos or files that are left, or 0 if that is not known.
    pub left: usize,
    /// What is away. `None` if it was interrupted by the end of the program, and the user has
    /// to say whether it goes on.
    pub away: Option<PathBuf>,
    /// It is a phone, which has to be connected and unlocked.
    pub phone: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LongTask {
    Bring(Bring),
    Export,
    SecondDisk,
    WriteTimes,
    RestoreTimes,
    WriteSideFiles,
    UndoSideFiles,
    RemoveDuplicates,
}

impl LongTask {
    fn of(task: &Asked) -> Self {
        match task {
            Asked::Bring(_, how, _) => Self::Bring(*how),
            Asked::Export(..) => Self::Export,
            Asked::Remove(..) => Self::RemoveDuplicates,
            Asked::Copy(..) => Self::SecondDisk,
            Asked::Times(_) => Self::WriteTimes,
            Asked::OldTimes => Self::RestoreTimes,
            Asked::SideFiles(..) => Self::WriteSideFiles,
            Asked::NoSideFiles => Self::UndoSideFiles,
        }
    }
}

/// One of the tasks of `work/writing.rs`.
pub(super) struct Writing {
    pub id: u32,
    pub task: Arc<Asked>,
    /// When the user asked for it.
    said: Arc<Vec<(PhotoId, memories_ingest::Said)>>,
    so_far: Option<Did>,
    stop: Arc<AtomicBool>,
    /// Another one changes files. They do so one after the other.
    queued: bool,
}

/// What is needed to go on.
pub(super) enum Held {
    Bring(Vec<PathBuf>, Bring, PathBuf, Asking),
    Export(Exporting),
    Remove(Removing),
    Write(Writing),
    /// Begun by an earlier process, and changes files of the user: about so many.
    Question(Asked, usize),
}

pub(super) struct Paused {
    id: u32,
    away: Vec<Need>,
    held: Held,
}

impl Paused {
    fn is_question(&self) -> bool {
        matches!(self.held, Held::Question(..))
    }

    pub fn news(&self) -> Pause {
        let (what, left) = match &self.held {
            Held::Bring(_, how, _, asking) => (LongTask::Bring(*how), asking.left),
            Held::Export(own) => (LongTask::Export, own.waiting.len()),
            Held::Remove(own) => (LongTask::RemoveDuplicates, own.rest.len()),
            Held::Write(own) => (LongTask::of(&own.task), own.task.left()),
            Held::Question(task, left) => (LongTask::of(task), *left),
        };
        Pause {
            id: self.id,
            what,
            left,
            away: self.away.first().map(|need| need.path.clone()),
            phone: self
                .away
                .first()
                .is_some_and(|n| crate::phones::is_stage(&n.path)),
        }
    }
}

/// Adds those that are not there yet.
pub(super) fn add_needs(all: &mut Vec<Need>, more: Vec<Need>) {
    for need in more {
        if !all.contains(&need) {
            all.push(need);
        }
    }
}

impl Coordinator {
    /// Notes a task, and finds out on which disks it goes on.
    pub(super) fn begin(&mut self, task: Asked) -> u32 {
        let id = self.unfinished.add(task);
        let needs = self.unfinished.places(id);
        if !needs.is_empty() {
            // Before all that it does itself.
            let work = Work::FindDisks(id, needs);
            let _ = self.headers.submit(Task::new(Priority::Import, work));
        }
        id
    }

    pub(super) fn pause(&mut self, id: u32, away: Vec<Need>, held: Held) {
        info!("a task waits, because a disk is away");
        self.paused.push(Paused { id, away, held });
        self.drives_at = self
            .drives_at
            .min(Instant::now() + super::soon(DRIVE_INTERVAL));
        self.tell_paused();
    }

    pub(super) fn tell_paused(&self) {
        let all = self.paused.iter().map(Paused::news).collect();
        self.events.send(Event::Paused(all));
    }

    /// What [`Work::Drives`] has to look for.
    pub(super) fn needed(&self) -> Vec<(u32, Vec<Need>)> {
        let waiting = self.paused.iter().filter(|paused| !paused.is_question());
        let needs = |own: &Paused| {
            // Their disks may have been found out later.
            let known = self.unfinished.places(own.id);
            let needs = own.away.iter().map(|need| {
                let known = known.iter().find(|known| known.path == need.path);
                known.unwrap_or(need).clone()
            });
            (own.id, needs.collect())
        };
        waiting.map(needs).collect()
    }

    pub(super) fn waits_for_disks(&self) -> bool {
        self.paused.iter().any(|paused| !paused.is_question())
    }

    /// Whether the photos of this place will come as soon as it is back.
    pub(super) fn is_coming(&self, folders: &[PathBuf]) -> bool {
        let paused = self.paused.iter().filter_map(|paused| match &paused.held {
            Held::Bring(paths, ..) => Some(paths),
            _ => None,
        });
        let asked = self.to_bring.iter().map(|(paths, ..)| paths);
        let running = self.planning.iter().map(|asking| &asking.paths);
        let bringing = self.bringing.iter().map(|own| &own.request.paths);
        let mut all = paused.chain(asked).chain(running).chain(bringing);
        all.any(|paths| paths.iter().any(|path| folders.contains(path)))
    }

    /// Goes on with what an earlier process has not finished.
    pub(super) fn resume(&mut self) {
        let own = std::process::id();
        let (mut added, mut exported) = (0, 0);
        for entry in self.unfinished.entries().to_vec() {
            let Entry {
                id, process, task, ..
            } = entry;
            match task {
                Asked::Bring(paths, how, into) => {
                    added += 1;
                    let request = Asking {
                        id,
                        before: Some(process),
                        ..Default::default()
                    };
                    self.to_bring.push_back((paths, how, into, request));
                }
                Asked::Export(photos, how) => {
                    exported += 1;
                    if process != own {
                        let clear = Work::ClearUp(how.folder.clone(), process);
                        let _ = self.headers.submit(Task::new(Priority::Import, clear));
                    }
                    self.export(photos, how, id);
                }
                Asked::Remove(files, identical) => {
                    let (result, left) = self.note_removed(&files);
                    let done = files.iter().filter_map(|file| file.shown).collect();
                    self.tell_about(Event::Removed(result), done, Vec::new());
                    if left.is_empty() {
                        self.unfinished.done(id);
                        continue;
                    }
                    let left = Asked::Remove(left, identical);
                    self.unfinished.change(id, left.clone());
                    self.ask_to_go_on(id, left);
                }
                task if task.changes_files() => self.ask_to_go_on(id, task),
                task => self.write(id, task, None),
            }
        }
        if added + exported > 0 {
            info!("unfinished: {added} imports, {exported} exports");
            self.events.send(Event::Resumed { added, exported });
        }
        if !self.paused.is_empty() {
            self.tell_paused();
        }
    }

    fn ask_to_go_on(&mut self, id: u32, task: Asked) {
        let left = match task {
            Asked::OldTimes => crate::write_times::kept(&self.data).iter().sum(),
            Asked::NoSideFiles => crate::side_files::kept(&self.data),
            _ => task.left(),
        };
        self.paused.push(Paused {
            id,
            away: Vec::new(),
            held: Held::Question(task, left),
        });
    }

    /// The disks of these tasks are back, and where their places are now.
    pub(super) fn disks_are_back(&mut self, back: Vec<(u32, Vec<(PathBuf, PathBuf)>)>) {
        for (id, mut moves) in back {
            moves.retain(|(from, to)| from != to);
            self.go_on(id, &moves);
        }
    }

    /// Of one that was interrupted, only after the user has said so.
    pub(super) fn go_on(&mut self, id: u32, moves: &[(PathBuf, PathBuf)]) {
        let Some(at) = self.paused.iter().position(|paused| paused.id == id) else {
            return;
        };
        // One removal after the other, as always.
        let removes = matches!(
            self.paused[at].held,
            Held::Remove(_) | Held::Question(Asked::Remove(..), _)
        );
        if removes && self.removing.is_some() {
            return;
        }
        let Paused { held, .. } = self.paused.remove(at);
        info!("a task goes on");
        if !moves.is_empty() {
            let known = self.unfinished.entries().iter();
            let task = known.clone().find(|own| own.id == id);
            if let Some(mut task) = task.map(|own| own.task.clone()) {
                task.moved(moves);
                self.unfinished.change(id, task);
                // They are on the same disks as before.
                let needs = self.unfinished.places(id);
                let _ = self
                    .headers
                    .submit(Task::new(Priority::Import, Work::FindDisks(id, needs)));
            }
        }
        match held {
            Held::Bring(paths, how, into, request) => {
                let mut task = Asked::Bring(paths, how, into);
                task.moved(moves);
                if let Asked::Bring(paths, how, into) = task {
                    self.to_bring.push_back((paths, how, into, request));
                }
            }
            Held::Export(mut exporting) => {
                let mut task = Asked::Export(Vec::new(), (*exporting.how).clone());
                task.moved(moves);
                if let Asked::Export(_, mut how) = task {
                    // The last ones can be there, although nobody heard of it.
                    how.again = true;
                    exporting.result.folder.clone_from(&how.folder);
                    exporting.how = Arc::new(how);
                }
                self.exporting.push_back(exporting);
            }
            Held::Remove(removing) => self.go_on_removing(removing),
            Held::Write(mut writing) => {
                Arc::make_mut(&mut writing.task).moved(moves);
                self.submit_writing(writing);
            }
            Held::Question(Asked::Remove(files, identical), _) => {
                // It is decided anew what may go, and noted again.
                self.unfinished.done(id);
                let removal = |file: &Going| {
                    Some(Removal {
                        photo: file.photo,
                        content: file.content?,
                    })
                };
                self.remove(files.iter().filter_map(removal).collect(), identical);
            }
            Held::Question(task, _) => self.write(id, task, None),
        }
        self.tell_paused();
    }

    /// The user does not want the rest any more. What is done stays.
    pub(super) fn drop_paused(&mut self, id: u32) {
        let Some(at) = self.paused.iter().position(|paused| paused.id == id) else {
            return;
        };
        let Paused { held, .. } = self.paused.remove(at);
        match held {
            Held::Bring(_, how, into, request) => self.finish_bringing(how, into, request),
            Held::Export(exporting) => self.finish_export(exporting),
            Held::Remove(mut removing) => {
                removing.rest.clear();
                removing.result.stopped = true;
                self.finish_removal(removing, None);
            }
            Held::Write(writing) => self.finish_writing(writing),
            Held::Question(..) => self.unfinished.done(id),
        }
        self.tell_paused();
    }

    /// A new task of `work/writing.rs`, or the rest of one that an earlier process has begun.
    pub(super) fn write(
        &mut self,
        id: u32,
        task: Asked,
        said: Option<Vec<(PhotoId, memories_ingest::Said)>>,
    ) {
        let said = said.unwrap_or_else(|| match &task {
            Asked::SideFiles(photos, _) => crate::side_files::said(&self.scene, Some(photos)),
            _ => Vec::new(),
        });
        let stop = match task {
            Asked::Copy(..) => self.second_disk.clone(),
            _ => Default::default(),
        };
        self.submit_writing(Writing {
            id,
            task: Arc::new(task),
            said: Arc::new(said),
            so_far: None,
            stop,
            queued: false,
        });
    }

    fn submit_writing(&mut self, mut writing: Writing) {
        let mut others = self.writing.iter();
        writing.queued = writing.task.changes_files() && others.any(|own| own.task.changes_files());
        if !writing.queued {
            self.start_writing(&writing);
        }
        self.writing.push(writing);
    }

    fn start_writing(&self, writing: &Writing) {
        let work = Work::Write(
            writing.id,
            writing.task.clone(),
            writing.said.clone(),
            self.unfinished.places(writing.id),
            writing.stop.clone(),
        );
        let _ = self.submit(work, Priority::Visible, 0);
    }

    pub(super) fn written(&mut self, id: u32, did: Did, rest: Option<Asked>, away: Vec<Need>) {
        let Some(at) = self.writing.iter().position(|own| own.id == id) else {
            return;
        };
        let mut writing = self.writing.remove(at);
        let changes = |own: &Writing| own.task.changes_files();
        if changes(&writing) {
            if let Some(next) = self.writing.iter().position(|own| own.queued) {
                self.writing[next].queued = false;
                self.start_writing(&self.writing[next]);
            }
        }
        match &mut writing.so_far {
            Some(so_far) => so_far.add(did),
            none => *none = Some(did),
        }
        match rest.filter(|_| !away.is_empty() && !writing.stop.load(Relaxed)) {
            Some(rest) => {
                self.unfinished.change(id, rest.clone());
                if let Asked::SideFiles(photos, _) = &rest {
                    let left: HashSet<&PhotoId> = photos.iter().collect();
                    let said = writing.said.iter().filter(|(own, _)| left.contains(own));
                    writing.said = Arc::new(said.cloned().collect());
                }
                if matches!(rest, Asked::Copy(..)) {
                    // Nothing moves until it goes on.
                    self.events.send(Event::SecondDisk(SecondDisk::Stopped));
                }
                writing.task = Arc::new(rest);
                self.pause(id, away, Held::Write(writing));
            }
            None => self.finish_writing(writing),
        }
    }

    fn finish_writing(&mut self, writing: Writing) {
        self.unfinished.done(writing.id);
        let nothing = || Did::nothing(&writing.task);
        match writing.so_far.or_else(nothing) {
            Some(Did::Copied(done)) => {
                self.events
                    .send(Event::SecondDisk(SecondDisk::Copied(done)));
            }
            Some(Did::SideFiles(done)) => self.events.send(Event::SideFiles(done)),
            Some(Did::NoSideFiles(done)) => self.events.send(Event::Warning(done.text())),
            Some(Did::Times(done, files)) => {
                self.tell_about_files(Event::Warning(done.text()), files);
                // The changed files are read again.
                self.rescan();
            }
            Some(Did::OldTimes(done, files)) => {
                self.tell_about_files(Event::Warning(done.text()), files);
                self.rescan();
            }
            None => {}
        }
    }
}
