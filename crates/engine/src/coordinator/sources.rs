//! Folders, imports, backups and updates.

use super::*;

impl Coordinator {
    pub(super) fn stop_working_on(&mut self, folder: FolderId) {
        self.stop_watching(folder);
        self.files.retain(|(owner, _)| *owner != folder);
        self.scan_at.remove(&folder);
    }

    /// Every photo of a folder would be there twice if one around it is known as
    /// well, and would count as a copy of itself.
    pub(super) fn absorb_inner_folders(&mut self) {
        let snapshot = self.catalog.snapshot();
        let folders = &snapshot.folders;
        let real: HashMap<FolderId, PathBuf> =
            folders.iter().map(|f| (f.id, real_path(&f.path))).collect();
        for inner in folders.iter().filter(|f| f.enabled && !f.offline) {
            // The outermost one.
            let around = folders
                .iter()
                .filter(|f| f.only.is_none() && f.enabled && !f.offline)
                .filter(|f| f.id != inner.id && real[&inner.id].starts_with(&real[&f.id]))
                // Of two names for one place, the first stays.
                .filter(|f| real[&inner.id] != real[&f.id] || f.id < inner.id)
                .min_by_key(|f| (real[&f.id].components().count(), f.id));
            let Some(outer) = around else { continue };
            let below = real[&inner.id].strip_prefix(&real[&outer.id]).ok();
            let names = below.map(|below| below.iter().map(|name| name.to_str()));
            let Some(names) = names.and_then(|names| names.collect::<Option<Vec<_>>>()) else {
                continue;
            };
            let below: String = names.iter().map(|name| format!("{name}/")).collect();
            self.stop_working_on(inner.id);
            let absorb = self.catalog.absorb_folder(inner.id, outer.id, below);
            let result = absorb.wait();
            self.scan_at.insert(outer.id, Instant::now());
            self.after(result);
        }
    }

    /// Windows keeps a watched folder open, which would get in the user's way.
    pub(super) fn stop_watching(&self, folder: FolderId) {
        let snapshot = self.catalog.snapshot();
        let mut watcher = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((watcher, folder)) = watcher.as_mut().zip(snapshot.folder(folder)) {
            // Fails if it was never watched.
            let _ = watcher.unwatch(&folder.path);
        }
    }

    /// Another file of a picture may be shown one day, and has to be in the same
    /// groups then.
    pub(super) fn all_versions(&self, mut photos: Vec<PhotoId>) -> Vec<PhotoId> {
        let versions = &self.scene.versions;
        let others = photos.iter().filter_map(|photo| versions.get(photo));
        let others: Vec<PhotoId> = others.flatten().copied().collect();
        photos.extend(others);
        photos
    }

    /// Gives the photos of a folder that failed another chance.
    pub(super) fn try_again(&mut self, folder: FolderId) {
        let photos = &self.scene.snapshot.photos;
        let of_folder = |photo: &PhotoId| {
            let row = photos.position(*photo);
            row.is_some_and(|row| photos.folder[row] == folder)
        };
        let before = self.failed.len();
        self.failed.retain(|photo| !of_folder(photo));
        let again = before - self.failed.len();
        self.progress.failed = self.progress.failed.saturating_sub(again);
        self.gone.retain(|photo, _| !of_folder(photo));
        self.scanned_again.remove(&folder);
        self.layout_needed |= again > 0;
    }

    /// These could not be read before, and seem to be there now.
    pub(super) fn read_again(&mut self, photos: Vec<PhotoId>) {
        for photo in &photos {
            if self.failed.remove(photo) {
                self.progress.failed = self.progress.failed.saturating_sub(1);
                self.layout_needed = true;
            }
        }
        if !photos.is_empty() {
            self.events.send(Event::Readable(photos));
        }
    }

    pub(super) fn folder_moved(&mut self, from: &Path, to: &Path) {
        // Files that could not be opened may be there now.
        self.failed.clear();
        self.gone.clear();
        self.scanned_again.clear();
        // Another folder may have changed places with it.
        for folder in self.catalog.snapshot().folders.iter() {
            if folder.path == from {
                self.scan_at.insert(folder.id, Instant::now());
            }
        }
        // Photos are still copied to the same disk.
        let library = self.preferences.library.as_ref();
        if let Some(rest) = library.and_then(|path| path.strip_prefix(from).ok()) {
            let mut new = self.preferences.clone();
            new.library = Some(to.join(rest).components().collect());
            self.set_preferences(new.clone());
            self.events.send(Event::Preferences(Box::new(new)));
        }
        self.changed_by_user();
    }

    /// A change that could not be saved. Whether the library itself failed, or the change
    /// cannot be made, such as a name that is taken.
    pub(super) fn unsaved(&mut self, error: Error) {
        if !matches!(error, Error::NotFound | Error::NameTaken) {
            let text = format!("Memories could not save a change. {error}");
            self.events.send(Event::Critical(text));
        }
        match error {
            Error::Database(_) | Error::Closed => {}
            error => self.fault(error),
        }
    }

    pub(super) fn problem(&self, error: impl std::fmt::Display) {
        self.events.send(Event::Problem(error.to_string()));
    }

    /// `asked` if the user waits for an answer.
    pub(super) fn look_for_update(&mut self, asked: bool) {
        // Until there is an answer.
        self.update_at = Instant::now() + UPDATE_INTERVAL;
        if let Some((version, file)) = self.program.clone() {
            let _ = self.submit(
                Work::LookForUpdate(version, file, self.preferences.track, asked),
                Priority::Maintenance,
                0,
            );
        }
    }

    /// None if the user does not want them to be used.
    pub(super) fn known_habits(&self) -> Habits {
        match self.preferences.habits {
            true => self.habits.clone(),
            false => Habits::default(),
        }
    }

    pub(super) fn back_up(&mut self, asked: bool) {
        let work = Work::BackUp(self.preferences.backup.clone(), asked);
        let priority = if asked {
            Priority::Visible
        } else {
            Priority::Maintenance
        };
        self.backing_up = self.submit(work, priority, 0).is_some();
    }

    /// When the next backup is due. Not in the middle of an import, and not of nothing.
    ///
    /// Making thumbnails is also what hashes photos. Whoever goes back to a backup without the
    /// hashes waits for all of that again.
    pub(super) fn next_backup(&self) -> Option<Instant> {
        if self.in_memory
            || self.backing_up
            || !self.is_settled()
            || self.scene.snapshot.photos.id.is_empty()
        {
            return None;
        }
        let arranging = self.layout_needed || self.layout_running;
        let complete = self.missing.is_empty() && self.making.is_empty() && !arranging;
        let patience = if complete {
            Duration::ZERO
        } else {
            BACKUP_PATIENCE
        };
        Some(self.back_up_at + patience)
    }

    /// No photos are on their way from the disk into the catalog.
    pub(super) fn is_settled(&self) -> bool {
        self.scanning.is_empty() && self.file_jobs == 0 && self.files.is_empty()
    }

    pub(super) fn may_greet(&self) -> bool {
        self.is_settled() && !self.scene.snapshot.photos.id.is_empty()
    }

    /// A new day changes what some searches find. Once a day, tells the user about photos of
    /// earlier years.
    pub(super) fn look_at_day(&mut self, now: Instant) {
        if !(self.greeted || self.may_greet()) {
            return;
        }
        // Not the time until midnight: a computer that sleeps does not count it.
        self.day_at = now + DAY_INTERVAL;
        match backup::today() {
            Ok(today) if today != self.today => {
                (self.today, self.greeted) = (today, false);
                self.layout_needed = true;
            }
            Ok(_) => {}
            Err(error) => {
                warn!("the day is not known: {error}");
                return;
            }
        }
        if self.greeted || !self.may_greet() {
            return;
        }
        self.greeted = true;
        let last = self.catalog.setting(GREETED).ok().flatten();
        if last.is_some_and(|day| day == self.today.to_string()) {
            return;
        }
        let snapshot = &self.scene.snapshot;
        let taken = &snapshot.photos.taken;
        let shown = snapshot.shown();
        let shown = shown.iter().map(|row| taken[*row as usize]);
        let found = crate::onthisday::find(shown, self.today);
        let count = found.into_iter().filter(|found| *found).count();
        if count >= crate::onthisday::WORTH {
            self.events.send(Event::OnThisDay(count));
            self.catalog
                .save_setting(GREETED.into(), self.today.to_string());
        }
    }

    pub(super) fn sources_changed(&mut self) {
        self.sources = self.catalog.sources().unwrap_or_default();
        self.sources_due &= !self.sources.is_empty();
        self.look_at = Instant::now();
        let linked = self.sources.iter().filter(|source| source.linked);
        let linked = linked.map(|source| (source.id, source.path.clone()));
        self.events.send(Event::Linked(linked.collect()));
    }

    pub(super) fn lightroom_read(&mut self, all: Vec<(u32, Outcome)>) {
        self.reading_sources = false;
        self.look_at = Instant::now() + LINK_INTERVAL;
        let unread = |(_, outcome): &(u32, Outcome)| {
            matches!(
                outcome,
                Outcome::InUse | Outcome::Missing | Outcome::Failed(_)
            )
        };
        self.sources_missed &= all.iter().any(unread);
        for (id, outcome) in all {
            // The user may have ended the link meanwhile.
            let Some(source) = self.sources.iter().find(|s| s.id == id).cloned() else {
                continue;
            };
            let first = source.stamp.is_empty();
            match outcome {
                Outcome::Unchanged => {}
                Outcome::InUse => {
                    if first && self.told.insert(id) {
                        self.events.send(Event::Lightroom(Lightroom::Waiting));
                    }
                }
                Outcome::Missing if !first => {}
                Outcome::Missing => {
                    self.problem("The Lightroom catalog is not there");
                    self.forget_source(id);
                }
                Outcome::Failed(why) => {
                    if self.told.insert(id) {
                        self.problem(why);
                    }
                    if first {
                        self.forget_source(id);
                    }
                }
                Outcome::Folders(new) => {
                    let names = new.iter().map(|(name, _)| name.clone());
                    let roots = source.roots.iter().cloned().chain(names).collect();
                    if let Err(error) = self.catalog.set_source_roots(id, roots).wait() {
                        self.problem(error);
                        self.forget_source(id);
                        continue;
                    }
                    for (_, folder) in new {
                        self.add(folder, None, Came::Added);
                    }
                    self.sources_changed();
                    self.sources_due = true;
                }
                Outcome::Read(found) => self.take_over(&source, *found),
            }
        }
    }

    pub(super) fn forget_source(&mut self, id: u32) {
        let _ = self.catalog.remove_source(id).wait();
        self.sources_changed();
    }

    pub(super) fn take_over(&mut self, source: &Origin, found: Found) {
        let Found {
            seen,
            given,
            stamp,
            unknown,
            absent,
        } = found;
        let photos = seen.len();
        let all = seen.clone();
        let before = self.catalog.snapshot().fields;
        let applied = self.catalog.apply_source(source.id, seen, given, stamp);
        let changed = match applied.wait() {
            Ok(changed) => changed,
            Err(error) => {
                self.problem(error);
                0
            }
        };
        let after = self.catalog.snapshot().fields;
        let mut about = all;
        if before != after {
            let name = format!("{changed} photos from Lightroom");
            let change = Change::Fields(before, after);
            if !source.stamp.is_empty() {
                about = change.photos();
            }
            self.remember(name, change);
            self.changed_by_user();
        }
        let first = source.stamp.is_empty();
        if first || changed > 0 {
            let news = Event::Lightroom(Lightroom::Done {
                first,
                photos,
                changed,
                unknown,
                absent,
            });
            self.tell_about(news, about, Vec::new());
        }
        if source.linked {
            self.sources_changed();
            self.look_at = Instant::now() + LINK_INTERVAL;
        } else {
            self.forget_source(source.id);
        }
    }

    pub(super) fn after(&mut self, result: Result<(), memories_catalog::Error>) {
        match result {
            Ok(()) => self.changed_by_user(),
            Err(error) => self.unsaved(error),
        }
    }

    /// Shows the result at once instead of waiting for the usual interval.
    pub(super) fn changed_by_user(&mut self) {
        self.layout_needed = true;
        self.last_layout = None;
    }

    pub(super) fn rescan(&mut self) {
        // Give files that failed another chance.
        self.failed.clear();
        self.checked.clear();
        self.gone.clear();
        self.scanned_again.clear();
        self.drives.clear();
        self.drives_at = Instant::now();
        self.progress.failed = 0;
        self.absorb_inner_folders();
        for folder in self.catalog.snapshot().folders.iter() {
            self.scan_at.insert(folder.id, Instant::now());
        }
        self.layout_needed = true;
    }
}
