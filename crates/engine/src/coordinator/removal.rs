//! Photos that are removed or move to the recycle bin.

use super::*;

impl Coordinator {
    /// Brings the catalog in line with what an earlier process has moved to the recycle
    /// bin. Moves nothing: the user is not here to be asked. Also gives those that are left.
    pub(super) fn note_removed(&mut self, files: &[Going]) -> (Removed, Vec<Going>) {
        let snapshot = self.catalog.snapshot();
        let mut result = Removed {
            interrupted: true,
            ..Default::default()
        };
        let mut left = Vec::new();
        for file in files {
            let Some(folder) = snapshot.folder(file.folder) else {
                continue;
            };
            let path = folder.path.join(&file.path);
            let known = self.catalog.photo_path(file.photo);
            // The place of a drive that is away can be there, but without anything in it.
            let top = path.parent() == Some(&folder.path);
            let empty =
                || std::fs::read_dir(&folder.path).is_ok_and(|mut all| all.next().is_none());
            let away = folder.offline || top && empty();
            if known.ok() != Some(path.clone()) {
                continue;
            }
            if away || !was_moved(&path) {
                // Without its contents, nobody can tell whether it is still the same file.
                left.extend(file.content.is_some().then(|| file.clone()));
                continue;
            }
            let photos = &snapshot.photos;
            if let Some(row) = photos.position(file.photo) {
                result.files += 1;
                result.bytes += photos.file_size[row];
            }
            let record = FileRecord {
                id: file.photo,
                path: file.path.clone(),
                raw: None,
                file_size: 0,
                modified: 0,
                missing: false,
            };
            self.is_gone(file.folder, record, file.shown);
        }
        // Everything before this is in the catalog then.
        if let Err(error) = self.catalog.hand_over(Vec::new()).wait() {
            self.unsaved(error);
        }
        (result, left)
    }

    /// A file is in the recycle bin. Another one is shown in its place.
    pub(super) fn is_gone(&mut self, folder: FolderId, record: FileRecord, shown: Option<PhotoId>) {
        // At once, or a folder of which all files are gone would count as not connected.
        // Not waited for, because there can be thousands.
        if let Some(shown) = shown {
            self.catalog.hand_over(vec![(record.id, shown)]);
            self.slots_changed = true;
        }
        self.catalog.set_missing(folder, vec![record], true);
    }

    pub(super) fn remove(&mut self, files: Vec<Removal>, identical: bool) {
        if !CAN_REMOVE {
            return self.problem("This system has no recycle bin");
        }
        if self.removing.is_some() || files.is_empty() {
            return;
        }
        let all = files.len();
        let work = Work::PlanRemoval(files, identical);
        match self.headers.submit(Task::new(Priority::Import, work)) {
            Ok(ticket) => {
                self.removing = Some(Removing {
                    ticket,
                    steps: None,
                    left: all,
                    all,
                    identical,
                    rest: Vec::new(),
                    away: Vec::new(),
                    result: Removed::default(),
                    about: AboutPhotos::default(),
                })
            }
            Err(_) => self.events.send(Event::Removed(Removed {
                error: Some("Too much is waiting".into()),
                ..Default::default()
            })),
        }
    }

    pub(super) fn removal_planned(&mut self, steps: Vec<Step>, refused: Vec<String>) {
        let Some(removing) = &mut self.removing else {
            return;
        };
        (removing.left, removing.all) = (steps.len(), steps.len());
        removing.result.skipped = refused;
        let identical = removing.identical;
        if steps.is_empty() || removing.result.stopped {
            return self.finish_removing(None);
        }
        self.keep_values(&steps);
        let going = steps.iter().map(|step| Going {
            photo: step.photo,
            shown: step.shown,
            folder: step.folder,
            path: step.record.path.clone(),
            content: step.pairs.first().map(|pair| pair.gone.content),
        });
        let task = Asked::Remove(going.collect(), identical);
        let id = self.unfinished.add(task);
        self.submit_removal(steps, id);
    }

    fn submit_removal(&mut self, steps: Vec<Step>, id: u32) {
        let steps = Arc::new(steps);
        let work = Work::Remove(steps.clone());
        let submitted = self.headers.submit(Task::new(Priority::Import, work));
        let Some(removing) = &mut self.removing else {
            return;
        };
        removing.steps = Some((steps, id));
        match submitted {
            Ok(ticket) => removing.ticket = ticket,
            Err(_) => self.finish_removing(Some("Too much is waiting".into())),
        }
    }

    /// The disk of the rest is back. Each file is compared with the one that stays once more.
    pub(super) fn go_on_removing(&mut self, mut removing: Removing) {
        let rest = std::mem::take(&mut removing.rest);
        let id = removing.steps.as_ref().map_or(0, |(_, id)| *id);
        removing.left = rest.len();
        self.removing = Some(removing);
        self.submit_removal(rest, id);
    }

    /// The files that stay get the groups, keywords, stars and so on of those that go. The
    /// user sees them together as one picture.
    pub(super) fn keep_values(&mut self, steps: &[Step]) {
        let snapshot = self.catalog.snapshot();
        let photos = &snapshot.photos;
        // Also what they have through a group, which may be the folder that the file leaves.
        // Not through a saved search: that finds photos by what they are.
        let spots = things::spots(&snapshot);
        let places = things::place_keys(&snapshot, &spots, [].iter());
        let words = self.desk.words(self.gallery.looks());
        let facts = Facts {
            snapshot: &snapshot,
            words: &words,
            places: &places,
            searches: &Searches::new(),
            spots: &spots,
            today: self.today,
        };
        // Files that go by row, and those that stay, with the one that stays.
        let mut heirs: HashMap<u32, PhotoId> = HashMap::new();
        for step in steps {
            for photo in [step.photo, step.heir] {
                heirs.extend(photos.position(photo).map(|row| (row as u32, step.heir)));
            }
        }
        let before = snapshot.fields.clone();
        let fields: &Fields = &snapshot.fields;
        for field in &fields.fields {
            // With its own values, and all of them. The last one is shown of a field that
            // has only one.
            let mut last: HashMap<PhotoId, [Option<u32>; 2]> = HashMap::new();
            for value in fields.values.iter().filter(|v| v.field == field.id) {
                let mut has: HashMap<PhotoId, bool> = HashMap::new();
                for row in facts.rows(value) {
                    if let Some(heir) = heirs.get(&row) {
                        *has.entry(*heir).or_default() |= photos.id[row as usize] == *heir;
                    }
                }
                if field.exclusive {
                    for (heir, own) in has {
                        let entry = last.entry(heir).or_default();
                        entry[1] = Some(value.id);
                        if own {
                            entry[0] = Some(value.id);
                        }
                    }
                } else {
                    let new = has.into_iter().filter(|(_, own)| !own);
                    self.give(
                        new.map(|(heir, _)| heir).collect(),
                        &field.name,
                        &value.name,
                    );
                }
            }
            for (heir, [own, any]) in last {
                let new = any.filter(|_| own != any).and_then(|id| fields.value(id));
                if let Some(value) = new {
                    self.give(vec![heir], &field.name, &value.name);
                }
            }
        }
        let after = self.catalog.snapshot().fields;
        if before != after {
            let name = "Groups and stars of duplicates".into();
            self.remember(name, Change::Fields(before, after));
        }
    }

    pub(super) fn give(&mut self, photos: Vec<PhotoId>, field: &str, value: &str) {
        if !photos.is_empty() {
            if let Err(error) = self.catalog.assign(photos, field, value).wait() {
                self.unsaved(error);
            }
        }
    }

    pub(super) fn removed(&mut self, index: usize, moved: Moved, later: bool) {
        let Some(removing) = &mut self.removing else {
            return;
        };
        let Some((steps, _)) = &removing.steps else {
            return;
        };
        let step = steps[index].clone();
        removing.left = steps.len() - index - 1;
        if later {
            return removing.rest.push(step);
        }
        removing.result.files += moved.files;
        removing.result.bytes += moved.bytes;
        if let Some(Refusal::Skip(why)) = moved.refusal {
            removing.result.skipped.push(why);
            removing.about.failed.push(step.photo);
        }
        if moved.files > 0 {
            removing.about.done.push(step.shown.unwrap_or(step.heir));
            self.is_gone(step.folder, step.record, step.shown);
            self.layout_needed = true;
        }
    }

    pub(super) fn finish_removing(&mut self, error: Option<String>) {
        let Some(mut removing) = self.removing.take() else {
            return;
        };
        let waits = error.is_none() && !removing.result.stopped;
        if let (Some((_, id)), true) = (&removing.steps, waits && !removing.rest.is_empty()) {
            let (id, away) = (*id, std::mem::take(&mut removing.away));
            return self.pause(id, away, paused::Held::Remove(removing));
        }
        self.finish_removal(removing, error);
    }

    pub(super) fn finish_removal(&mut self, removing: Removing, error: Option<String>) {
        let mut result = removing.result;
        let mut about = removing.about;
        // One can have had several copies.
        about.done.sort_unstable();
        about.done.dedup();
        result.error = error;
        if let Some((steps, id)) = removing.steps {
            // Everything before this is in the catalog then.
            if let Err(error) = self.catalog.hand_over(Vec::new()).wait() {
                self.unsaved(error);
            }
            self.unfinished.done(id);
            for step in steps.iter() {
                self.scan_at.insert(step.folder, Instant::now());
            }
            // Those that are left still have duplicates.
            if let Some(sets) = self.duplicates.take() {
                let photos = self.catalog.snapshot().photos;
                let left = sets.iter().cloned().filter_map(|set| set.present(&photos));
                let left: Vec<DuplicateSet> = left.collect();
                self.duplicates = (!left.is_empty()).then(|| Arc::new(left));
            }
        }
        let stopped = result.stopped;
        self.tell_about(Event::Removed(result), about.done, about.failed);
        self.changed_by_user();
        if let Some((_, Stage::Remove)) = self.consolidating {
            // Whoever stops the first part does not want the second one either.
            match stopped {
                true => self.consolidating = None,
                false => self.gather(),
            }
        }
    }
}
