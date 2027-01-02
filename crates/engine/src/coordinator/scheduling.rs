//! Gives work to the scheduler.

use super::*;

impl Coordinator {
    /// Starts whatever can run now. Import work is submitted in small amounts,
    /// so its order can still change and shutting down is quick.
    pub(super) fn schedule(&mut self) {
        let _scope = scope("engine: schedule");
        self.close_batches();
        let now = Instant::now();
        self.sample(now);
        self.look_at_memory(now);
        self.schedule_bringing();
        self.schedule_export();
        if self.troubles.hold() {
            self.look_for_room(now);
        } else {
            self.begin_work(now);
        }

        let long_ago = self
            .last_layout
            .is_none_or(|at| at.elapsed() >= super::soon(HASH_INTERVAL));
        if self.hashes_new && (self.is_resting() || long_ago) {
            self.hashes_new = false;
            self.layout_needed = true;
        }
        let waited = self
            .last_layout
            .is_none_or(|at| at.elapsed() >= super::soon(LAYOUT_INTERVAL));
        if self.layout_needed && !self.layout_running && waited {
            self.start_layout();
        }

        self.progress = Progress {
            folders_scanning: self.scanning.len(),
            scanning: self.scanning.iter().min_by_key(|folder| folder.0).copied(),
            found: self.found.load(Relaxed),
            planning: self.planning.is_some(),
            consolidating: self.consolidating.is_some()
                || self
                    .bringing
                    .as_ref()
                    .is_some_and(|b| b.how == Bring::Gather)
                || self
                    .to_bring
                    .iter()
                    .any(|(_, how, ..)| *how == Bring::Gather),
            reading: self.files.front().map(|(folder, _)| *folder),
            bringing: match &self.bringing {
                None => match &self.planning {
                    // The next batch of a phone is on its way.
                    Some(Asking { so_far, all, .. }) if *all > 0 => {
                        let done = so_far.photos + so_far.known + so_far.failed;
                        [all.saturating_sub(done).max(1), *all]
                    }
                    planning => [planning.is_some() as usize + self.to_bring.len(); 2],
                },
                Some(b) => {
                    let done = b.result.photos + b.result.known + b.result.failed;
                    [b.photos.saturating_sub(done).max(1), b.photos.max(1)]
                }
            },
            converting: self.converting,
            backing_up: self.backing_up,
            exporting: self.exporting.iter().fold([0; 2], |[left, all], next| {
                let done = next.result.done + next.result.failed;
                [left + next.all - done, all + next.all]
            }),
            removing: match &self.removing {
                None => [0; 2],
                Some(removing) => [removing.left.max(1), removing.all],
            },
            files_left: self
                .files
                .iter()
                .map(|(_, files)| files.len())
                .sum::<usize>()
                + self.files_in_jobs,
            thumbs_left: self.missing.len().saturating_sub(self.ahead.len()) + self.making.len(),
            merging: self.merging,
            lightroom: self.sources_due || self.reading_sources && self.reading_for_user,
            background: self.quiet_work(),
            file: String::new(),
            unreadable: match self.failed.len() == self.progress.unreadable.len() {
                true => std::mem::take(&mut self.progress.unreadable),
                false => self.failed.iter().copied().collect(),
            },
            ..self.progress
        };
        let Progress {
            files_left,
            thumbs_left,
            bringing,
            exporting,
            removing,
            ..
        } = &self.progress;
        if files_left + thumbs_left + bringing[0] + exporting[0] + removing[0] > 0 {
            let file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
            self.progress.file.clone_from(&file);
        }
        if self.last_report.elapsed() >= super::soon(REPORT_INTERVAL) {
            if self.tiny_changed {
                self.last_report = now;
                self.send_tiny();
            }
            if self.progress != self.reported {
                self.last_report = now;
                self.reported = self.progress.clone();
                self.events.send(Event::Progress(self.progress.clone()));
            }
        }
    }

    /// Nothing is read from photos or made of them.
    pub(super) fn is_resting(&self) -> bool {
        self.scanning.is_empty() && self.file_jobs == 0 && self.making.is_empty()
    }

    /// Work that nobody waits for, or that fills the library.
    fn begin_work(&mut self, now: Instant) {
        self.check_library(now);
        let due: Vec<FolderId> = self
            .scan_at
            .iter()
            .filter(|(folder, at)| **at <= now && !self.scanning.contains(folder))
            .map(|(folder, _)| *folder)
            .collect();
        // Counted from the beginning by those that start together.
        if !due.is_empty() && !self.is_counting() {
            self.found.store(0, Relaxed);
        }
        for folder in due {
            self.scan_at.remove(&folder);
            let batch = self.batch_of(folder);
            let chosen = self.chosen.contains(&folder);
            if self
                .submit(
                    Work::Scan(folder, [chosen, self.preferences.documents], batch),
                    Priority::Import,
                    0,
                )
                .is_some()
            {
                self.scanning.insert(folder);
                self.chosen.remove(&folder);
            }
        }
        // A folder being scanned must not be due in the past, or this would spin.
        for folder in &self.scanning {
            if let Some(at) = self.scan_at.get_mut(folder) {
                *at = (*at).max(now + super::soon(WATCH_DELAY));
            }
        }

        if self.count_at <= now {
            self.count_at = now + super::soon(COUNT_INTERVAL);
        }
        while self.file_jobs < 2 * PARALLEL_READS {
            let Some((folder, files)) = self.files.pop_front() else {
                break;
            };
            // Metadata goes before thumbnails: it makes photos appear.
            let count = files.len();
            let work = Work::Metadata(folder, files, self.batch_of(folder));
            if self
                .headers
                .submit(Task::new(Priority::Import, work))
                .is_ok()
            {
                self.file_jobs += 1;
                self.files_in_jobs += count;
            }
        }
        if self.next_backup().is_some_and(|at| at <= now) {
            self.back_up(false);
        }

        if self.day_at <= now {
            self.look_at_day(now);
        }

        self.forget_emptied();
        if self.may_find_cameras() && self.cameras_at <= now {
            self.cameras_at = now + super::soon(CAMERA_INTERVAL);
            let work = Work::Cameras(self.cameras.clone());
            self.looking_for_cameras = self.submit(work, Priority::Maintenance, 0).is_some();
            self.looks_due[0] &= !self.looking_for_cameras;
        }
        if self.misses_drives() && self.drives_at <= now {
            let interval = super::soon(DRIVE_INTERVAL);
            let snapshot = &self.scene.snapshot;
            let photos = &snapshot.photos;
            // Of those that were deleted nobody waits for the file, and those of a drive that
            // is away come back with it.
            self.gone.retain(|photo, _| {
                let row = photos.position(*photo);
                row.is_some_and(|row| {
                    let folder = snapshot.folder(photos.folder[row]);
                    !photos.missing[row] && folder.is_some_and(|folder| !folder.offline)
                })
            });
            let mut due = Vec::new();
            for (photo, gone) in &mut self.gone {
                if gone.until <= now && due.len() < RETRIES {
                    due.push(*photo);
                    // Each time later, because a damaged disk can fail for ever.
                    let wait = interval * 2u32.pow(gone.tries.min(8));
                    gone.until = now + wait.min(LONGEST_RETRY);
                    gone.tries += 1;
                }
            }
            let next = self.gone.values().map(|gone| gone.until).min();
            self.drives_at = match self.waits_for_disks()
                || snapshot.folders.iter().any(|folder| folder.offline)
            {
                true => now + interval,
                false => next.unwrap_or(now).max(now + interval),
            };
            let work = Work::Drives(due, self.needed());
            self.looking_for_drives = self.submit(work, Priority::Maintenance, 0).is_some();
            self.looks_due[1] &= !self.looking_for_drives;
        }
        if self.space_at <= now && !self.looking_at_space {
            // More often while something fills the disk.
            let busy = !self.is_settled() || self.bringing.is_some() || !self.exporting.is_empty();
            self.space_at = now + if busy { SPACE_BUSY } else { SPACE_INTERVAL };
            let mut folders = vec![self.data.clone()];
            folders.extend(self.imports.clone());
            let work = Work::Space(folders);
            self.looking_at_space = self.submit(work, Priority::Maintenance, 0).is_some();
        }

        if self.preferences.updates && self.update_at <= now {
            self.look_for_update(false);
        }

        // Its photos have to be here first.
        let due = self.sources_due || self.look_at <= now;
        if due && !self.sources.is_empty() && !self.reading_sources && self.is_settled() {
            let anyway = self.sources_due || self.sources_missed;
            let work = Work::Lightroom(self.sources.clone(), anyway);
            if self.submit(work, Priority::Import, 0).is_some() {
                self.reading_sources = true;
                self.reading_for_user = std::mem::take(&mut self.sources_due);
                self.sources_missed = anyway;
            }
        }
        // A GPU works on many photos at a time.
        let batches = (PARALLEL_BATCHES + 1) * BATCH_PHOTOS;
        let limit = self.import_limit + self.hands.now().usable() as usize * batches;
        let limit = self.shortage.at_once(limit);
        self.make_line();
        while self.making.len() < limit {
            let Some(photo) = self.missing.pop_front() else {
                break;
            };
            if !self.ahead.remove(&photo) {
                self.make(photo, Priority::Import, 1);
            }
        }

        let idle = self.is_resting();
        if let Some(after) = self
            .raw_pass
            .after
            .filter(|_| idle && !self.raw_pass.running)
        {
            let submitted = self.submit(Work::HashRaw(after), Priority::Maintenance, 0);
            self.raw_pass.running = submitted.is_some();
        }
        if self.faces_open {
            // After the thumbnails, because this takes longer and nobody waits for it.
            let quiet = idle && self.missing.is_empty();
            if let Some(after) = self.faces_pass.after.filter(|_| {
                quiet && !self.faces_pass.running && self.to_look.len() < self.most_looking
            }) {
                let work = Work::Recognition(Recognition::FindUnseen(after, self.scene.clone()));
                self.faces_pass.running = self.submit(work, Priority::Maintenance, 1).is_some();
            }
            while quiet && self.looking < self.most_looking {
                let Some(photo) = self.to_look.pop_front() else {
                    break;
                };
                let submitted = self.submit(
                    Work::Recognition(Recognition::Faces(photo)),
                    Priority::Maintenance,
                    1,
                );
                self.looking += submitted.is_some() as usize;
            }
            if self.people_due && !self.guessing_people {
                self.people_due = false;
                let submitted = self.submit(
                    Work::Recognition(Recognition::GuessPeople),
                    Priority::Visible,
                    1,
                );
                self.guessing_people = submitted.is_some();
            }
        }
        if self.texts_open && idle && self.missing.is_empty() {
            if let Some(after) = self
                .texts_pass
                .after
                .filter(|_| self.to_read.len() < self.most_reading && !self.texts_pass.running)
            {
                let work = Work::Recognition(Recognition::FindUnread(after, self.scene.clone()));
                self.texts_pass.running = self.submit(work, Priority::Maintenance, 2).is_some();
            }
            while self.reading < self.most_reading {
                let Some(photo) = self.to_read.pop_front() else {
                    break;
                };
                let submitted = self.submit(
                    Work::Recognition(Recognition::ReadText(photo)),
                    Priority::Maintenance,
                    2,
                );
                self.reading += submitted.is_some() as usize;
            }
        }
        if self.looks_open && idle && self.missing.is_empty() {
            // Each takes one processor for a moment, and the model much memory.
            let most = (self.most_reading / 2).max(1);
            if let Some(after) = self
                .looks_pass
                .after
                .filter(|_| self.to_see.len() < most && !self.looks_pass.running)
            {
                let work = Work::Recognition(Recognition::FindUnsighted(after, self.scene.clone()));
                let submitted = self.submit(work, Priority::Maintenance, 2);
                self.looks_pass.running = submitted.is_some();
            }
            while self.seeing < most {
                let Some(photo) = self.to_see.pop_front() else {
                    break;
                };
                let submitted = self.submit(
                    Work::Recognition(Recognition::LookAt(photo)),
                    Priority::Maintenance,
                    2,
                );
                self.seeing += submitted.is_some() as usize;
            }
        }
        if let Some(after) = self
            .creations_pass
            .after
            .filter(|_| idle && !self.creations_pass.running)
        {
            let submitted = self.submit(Work::Created(after), Priority::Maintenance, 0);
            self.creations_pass.running = submitted.is_some();
        }
        if let Some(after) = self
            .locations_pass
            .after
            .filter(|_| idle && !self.locations_pass.running)
        {
            let submitted = self.submit(Work::Locate(after), Priority::Maintenance, 0);
            self.locations_pass.running = submitted.is_some();
        }

        if idle && !self.checking && !self.to_check.is_empty() {
            let count = self.to_check.len().min(CHECK_BATCH);
            let photos: Vec<PhotoId> = self.to_check.drain(..count).collect();
            self.checked.extend(&photos);
            let submitted = self.submit(Work::Check(photos), Priority::Maintenance, 0);
            self.checking = submitted.is_some();
        }

        self.verify(Instant::now());

        // Quietly, so that every picture is shown once and at its best.
        let rested = |at: Instant| at.elapsed() >= super::soon(SEARCH_INTERVAL);
        if idle && self.search_due && !self.searching && self.last_search.is_none_or(rested) {
            self.search(Priority::Maintenance);
        }
    }

    /// What runs in the background, and how far it is.
    pub(super) fn quiet_work(&self) -> Vec<Quiet> {
        let snapshot = self.catalog.snapshot();
        let photos = &snapshot.photos;
        let all = photos.len();
        // They go through all photos in their order.
        let until = |last: Option<PhotoId>| match last {
            None => all,
            Some(last) => photos.position(last).map_or(0, |at| at + 1),
        };
        let waiting = self.to_read.len() + self.reading;
        let read = until(self.texts_pass.after).saturating_sub(waiting);
        let unknown = [0; 2];
        [
            (self.searching, Background::Duplicates, unknown),
            (self.checking, Background::Damage, unknown),
            (self.locations_pass.running, Background::Locations, unknown),
            (self.raw_pass.running, Background::RawFiles, unknown),
            (
                self.looking > 0 || self.faces_pass.running,
                Background::Faces,
                [until(self.faces_pass.after), all],
            ),
            (self.reading > 0, Background::Texts, [read, all]),
            (
                self.seeing > 0,
                Background::Looks,
                [
                    until(self.looks_pass.after).saturating_sub(self.to_see.len() + self.seeing),
                    all,
                ],
            ),
        ]
        .into_iter()
        .filter(|(running, ..)| *running)
        .map(|(_, what, [done, all])| Quiet { what, done, all })
        .collect()
    }

    /// Gives memory back if the computer has little left.
    pub(super) fn look_at_memory(&mut self, now: Instant) {
        if self.memory_at.is_some_and(|at| now < at + MEMORY_INTERVAL) {
            return;
        }
        self.memory_at = Some(now);
        let Some(memory) = self.pretended.or_else(stats::memory) else {
            return;
        };
        let level = self.shortage.next(memory);
        if level != self.shortage {
            info!("memory: {level:?}, {} MB left", memory.available >> 20);
            self.shortage = level;
            self.history.set_limit(level.history());
            self.send_history();
            self.events.send(Event::Shortage(level));
        }
    }

    /// Has a worker measure, if the debug overlay is shown and it is time.
    pub(super) fn sample(&mut self, now: Instant) {
        let due = self.watch.as_ref().filter(|w| !w.busy && w.next <= now);
        let Some(sampler) = due.map(|w| w.sampler.clone()) else {
            return;
        };
        let busy = self
            .submit(Work::Sample(sampler), Priority::Visible, 0)
            .is_some();
        if let Some(watch) = &mut self.watch {
            watch.busy = busy;
        }
    }

    /// Adds a folder, or some files directly in it.
    pub(super) fn add(&mut self, path: PathBuf, names: Option<Vec<String>>, came: Came) {
        let path = self.as_known(path);
        // Every photo would be there twice if a folder around it is known.
        let snapshot = self.catalog.snapshot();
        let around = |f: &&memories_catalog::Folder| {
            f.only.is_none() && f.enabled && path != f.path && path.starts_with(&f.path)
        };
        let known = snapshot.folders.iter().find(around).map(|f| f.id);
        let folder = match (known, names) {
            (Some(folder), _) => Ok(folder),
            (None, None) => self.catalog.add_folder(path).wait(),
            (None, Some(names)) => self.catalog.add_files(path, names).wait(),
        };
        match folder {
            Ok(folder) => {
                self.chosen.insert(folder);
                let batch = self.batch(came);
                self.batches.insert(folder, batch);
                self.scan_at.insert(folder, Instant::now());
                self.absorb_inner_folders();
                self.changed_by_user();
            }
            Err(error) => self.unsaved(error),
        }
    }

    /// Everything of one kind that comes until nothing is on its way is one import, such as
    /// several folders that were dropped together.
    pub(super) fn batch(&mut self, came: Came) -> Batch {
        if let Some(open) = self.open_batches.iter().find(|open| open.came == came) {
            return *open;
        }
        self.last_batch += 1;
        let batch = Batch {
            number: self.last_batch,
            at: backup::now().unwrap_or(self.today * 24 * 60 * 60),
            came,
        };
        self.open_batches.push(batch);
        batch
    }

    pub(super) fn batch_of(&mut self, folder: FolderId) -> Batch {
        match self.batches.get(&folder) {
            Some(batch) => *batch,
            None => self.batch(Came::Found),
        }
    }

    /// What comes from now on is another import.
    pub(super) fn close_batches(&mut self) {
        let coming =
            self.bringing.is_some() || self.planning.is_some() || !self.to_bring.is_empty();
        if self.open_batches.is_empty() || coming || !self.is_settled() || !self.scan_at.is_empty()
        {
            return;
        }
        self.open_batches.clear();
        self.batches.clear();
        let now = backup::now().unwrap_or(self.today * 24 * 60 * 60);
        self.catalog.finish_imports(now);
    }

    /// The same place in the words of a folder that is known, because it can have
    /// several names: through a link, or in other letters on Windows.
    pub(super) fn as_known(&self, path: PathBuf) -> PathBuf {
        let real = real_path(&path);
        let snapshot = self.catalog.snapshot();
        let around = snapshot.folders.iter().filter(|f| !f.offline);
        let around = around.filter_map(|folder| {
            let rest = real.strip_prefix(real_path(&folder.path)).ok()?;
            Some((rest.components().count(), folder.path.join(rest)))
        });
        let closest = around.min_by_key(|(steps, _)| *steps);
        // Without a separator at the end.
        closest
            .map_or(path, |(_, path)| path)
            .components()
            .collect()
    }

    /// Copies and moves files. One request follows the other, so that all of them
    /// see which names are taken.
    pub(super) fn schedule_bringing(&mut self) {
        if self.bringing.is_none() && self.planning.is_none() {
            let Some((paths, how, into, mut request)) = self.to_bring.pop_front() else {
                return;
            };
            request.paths.clone_from(&paths);
            let by = (how, self.preferences.folders);
            let needs = self.unfinished.places(request.id);
            let work = Work::Plan(paths, by, into, request.before, needs);
            let task = Task::new(Priority::Import, work);
            if self.headers.submit(task).is_ok() {
                self.planning = Some(request);
            }
        }
        let Some(bringing) = &mut self.bringing else {
            return;
        };
        while bringing.jobs < PARALLEL_COPIES && !bringing.waiting.is_empty() {
            let count = bringing.waiting.len().min(SHOTS_IN_JOB);
            let shots = bringing.waiting.drain(..count).collect();
            let needs = self.unfinished.places(bringing.request.id);
            let work = Work::Bring(shots, bringing.how, bringing.into.clone(), needs);
            let task = Task::new(Priority::Import, work);
            if self.headers.submit(task).is_err() {
                return;
            }
            bringing.jobs += 1;
        }
        if bringing.jobs > 0 {
            return;
        }
        let Some(mut done) = self.bringing.take() else {
            return;
        };
        if !done.away.is_empty() {
            return self.pause_bringing(done);
        }
        let request = Asking {
            so_far: done.result,
            places: done.places,
            all: done.photos,
            ..done.request
        };
        if done.rest > 0 {
            let mut request = request;
            let paths = std::mem::take(&mut request.paths);
            done.waiting.clear();
            self.to_bring
                .push_front((paths, done.how, done.into, request));
            return self.schedule_bringing();
        }
        self.finish_bringing(done.how, done.into, request);
        if !self.to_bring.is_empty() {
            self.schedule_bringing();
        }
    }

    /// The rest is planned anew when the disk is back, as after a crash: what was copied or
    /// moved meanwhile is recognized.
    fn pause_bringing(&mut self, done: Bringing) {
        let all = done.result.photos + done.result.known + done.result.failed;
        let target = done.away.iter().any(|need| need.target);
        let mut request = done.request;
        let mut paths = std::mem::take(&mut request.paths);
        let before = paths.len();
        if !target {
            // The others are done.
            paths.retain(|path| done.away.iter().any(|need| need.path == *path));
        }
        let all_again = paths.len() == before;
        let task = Asked::Bring(paths.clone(), done.how, done.into.clone());
        self.unfinished.change(request.id, task);
        request.seen.extend(done.places.iter().cloned());
        request.left = done.photos.saturating_sub(all);
        request.before = Some(std::process::id());
        (request.so_far, request.places) = (done.result, done.places);
        if all_again {
            // So are those that failed.
            (request.so_far.failed, request.so_far.error) = (0, None);
        }
        // They are looked at again.
        request.so_far.others = 0;
        if !target && request.so_far.photos > 0 {
            self.show_what_came(done.how, done.into.clone());
        }
        // Without the target, the sources say nothing yet.
        let away = done.away.into_iter().filter(|need| !target || need.target);
        let held = paused::Held::Bring(paths, done.how, done.into, request.clone());
        self.pause(request.id, away.collect(), held);
    }

    fn show_what_came(&mut self, how: Bring, into: PathBuf) {
        let came = match how {
            Bring::Copy | Bring::Camera => Came::Copied,
            _ => Came::Moved,
        };
        self.add(into, None, came);
        // The places they came from have changed as well.
        if how.removes() {
            for folder in self.catalog.snapshot().folders.iter() {
                self.scan_at.insert(folder.id, Instant::now());
            }
        }
    }

    /// Nothing more of it comes.
    pub(super) fn finish_bringing(&mut self, how: Bring, into: PathBuf, request: Asking) {
        let Asking {
            id,
            before,
            so_far: result,
            places,
            ..
        } = request;
        let again = before.is_some();
        let nothing = result == Brought::default();
        // It may have stopped after the last photo and before this.
        if how != Bring::Reference && (result.photos + result.known > 0 || again && into.is_dir()) {
            self.show_what_came(how, into);
            if how == Bring::Gather {
                let folders = &self.catalog.snapshot().folders;
                self.emptied = folders.iter().map(|folder| folder.id).collect();
            }
        }
        self.unfinished.done(id);
        let news = how != Bring::Reference && !(again && nothing);
        if news || result.failed > 0 {
            self.tell_about_files(Event::Brought(how, result), places);
        }
    }

    /// One request after the other, a few photos at a time.
    pub(super) fn schedule_export(&mut self) {
        while let Some(running) = self.exporting.front_mut() {
            let needs = self.unfinished.places(running.id);
            while running.running.len() < PARALLEL_EXPORTS {
                let Some(photo) = running.waiting.pop_front() else {
                    break;
                };
                let work = Work::Export(photo, running.how.clone(), needs.clone());
                let task = Task::new(Priority::Import, work);
                if self.headers.submit(task).is_err() {
                    running.waiting.push_front(photo);
                    return;
                }
                running.running.push(photo);
            }
            if !running.running.is_empty() {
                if self.left_told.elapsed() >= LEFT_INTERVAL {
                    let left = running.running.iter().chain(&running.waiting);
                    let left = left.chain(&running.rest);
                    self.unfinished.left(running.id, left.copied().collect());
                    self.left_told = Instant::now();
                }
                return;
            }
            let Some(mut done) = self.exporting.pop_front() else {
                return;
            };
            if done.rest.is_empty() {
                self.finish_export(done);
                continue;
            }
            done.waiting = std::mem::take(&mut done.rest);
            let left = done.waiting.iter().copied().collect();
            self.unfinished.left(done.id, left);
            let away = std::mem::take(&mut done.away);
            self.pause(done.id, away, paused::Held::Export(done));
        }
    }

    pub(super) fn finish_export(&mut self, done: Exporting) {
        self.unfinished.done(done.id);
        let event = Event::Exported(done.how.format, done.result);
        self.tell_about(event, done.about.done, done.about.failed);
    }

    /// Looks for copies of the same picture.
    pub(super) fn search(&mut self, priority: Priority) {
        let work = Work::Duplicates(self.catalog.snapshot(), self.search_wide);
        self.searching = self.submit(work, priority, 0).is_some();
        self.search_due = false;
        self.last_search = Some(Instant::now());
    }

    pub(super) fn start_layout(&mut self) {
        if std::mem::take(&mut self.slots_changed) {
            // They are read again.
            self.slots.clear();
        }
        let snapshot = self.catalog.snapshot();
        let (old, new) = (&self.scene.snapshot.photos.id, &snapshot.photos.id);
        // Rows are only ever appended, except when a folder is removed.
        let appended = match old.last() {
            None => true,
            Some(last) => new.get(old.len() - 1) == Some(last),
        };
        if !appended {
            self.epoch += 1;
        }
        // A field may have gone with its last value.
        let exists = |criterion: &&Criterion| match criterion {
            Criterion::Field(id) => snapshot.fields.field(*id).is_some(),
            _ => true,
        };
        let criteria = self.preferences.criteria.iter().filter(exists);
        // Whoever searches for "group:" sees all groups, and in them what is usual.
        let asked = match self.duplicates {
            None => search::asked(&snapshot.fields, &self.search_text),
            Some(_) => Vec::new(),
        };
        let mut wanted: Vec<Criterion> = asked.into_iter().map(Criterion::Field).collect();
        for criterion in criteria {
            if !wanted.contains(criterion) {
                wanted.push(*criterion);
            }
        }
        wanted.truncate(MOST_CRITERIA);
        let criteria = match self.preferences.calendar {
            Some(period) if self.duplicates.is_none() => scene::by_date(period, &wanted),
            _ => wanted,
        };
        let criteria = nest::expanded(&criteria, &snapshot.fields);
        let spacing = self.preferences.spacing;
        let slots = self.slots.get(&layout_name(&criteria)).cloned();
        let places = self.places.get(&work::places_name(&criteria, spacing));
        let shown = self.scene.spacing;
        let other = self.places.get(&work::places_name(&criteria, shown));
        let other = other.filter(|_| shown != spacing && self.scene.criteria == criteria);
        let (places, other) = (places.cloned(), other.map(|other| (other.clone(), shown)));
        let request = Request {
            snapshot,
            criteria,
            spacing,
            grid: self.preferences.in_rows(),
            calendar: self.preferences.calendar,
            shapes: self.shapes.clone(),
            epoch: self.epoch,
            max: self.preferences.settings.max_thumb,
            duplicates: self.duplicates.clone(),
            views: self.views.clone(),
            search: self.search_text.clone(),
            today: self.today,
            bursts: self.preferences.bursts,
            live: self.preferences.live,
            last: self.last_arranged.clone(),
            before: Some(self.scene.clone()),
            words: self.desk.words(self.gallery.looks()),
        };
        let work = Work::Layout {
            request,
            slots,
            places,
            other,
        };
        if self.submit(work, Priority::Visible, 0).is_some() {
            self.layout_running = true;
            self.layout_needed = false;
            self.last_layout = Some(Instant::now());
        }
    }

    /// Sends what was found for faces to the windows, if it is time.
    pub(super) fn show_faces(&mut self) {
        let waiting = self.looking + self.to_look.len();
        let done = waiting == 0 && self.faces_pass.after.is_none();
        if is_due(self.faces_new, FACES_NEW, done) {
            self.faces_new = 0;
            self.people_due = true;
            // Windows get the faces with the next scene.
            self.layout_needed = true;
        }
    }

    pub(super) fn show_texts(&mut self) {
        let waiting = self.reading + self.to_read.len();
        let done = waiting == 0 && self.texts_pass.after.is_none();
        if is_due(self.texts_new, TEXTS_NEW, done) {
            self.texts_new = 0;
            self.layout_needed = true;
        }
    }

    pub(super) fn show_looks(&mut self) {
        let waiting = self.seeing + self.to_see.len();
        let done = waiting == 0 && self.looks_pass.after.is_none();
        if is_due(self.seen_new, TEXTS_NEW, done) {
            self.seen_new = 0;
            self.layout_needed = true;
        }
    }

    pub(super) fn submit(&self, work: Work, priority: Priority, rank: u32) -> Option<Ticket> {
        // Everything submitted here is limited well below the capacity, so this
        // fails only while shutting down.
        let task = Task::new(priority, work).rank(rank);
        self.work.submit(task).ok()
    }

    /// Makes a photo's thumbnails unless that is already happening.
    pub(super) fn make(&mut self, photo: PhotoId, priority: Priority, rank: u32) {
        self.make_with(photo, priority, rank, false);
    }

    pub(super) fn make_with(
        &mut self,
        photo: PhotoId,
        priority: Priority,
        rank: u32,
        cpu_only: bool,
    ) {
        let photos = &self.scene.snapshot.photos;
        let Some(row) = photos.position(photo) else {
            return;
        };
        if self.failed.contains(&photo) {
            return;
        }
        if self.making.contains_key(&photo) {
            return;
        }
        let max = self.preferences.settings.max_thumb;
        let work = Work::Thumbnail {
            photo,
            source_key: photos.source_key[row],
            edit: photos.edit(photo),
            max,
            cpu_only,
        };
        self.leave_line(photo);
        if let Some(ticket) = self.submit(work, priority, rank) {
            self.making.insert(photo, Making { ticket, priority });
        }
    }

    /// Moves a photo to the front of the line. Those asked for last come first, and
    /// among them the lower ranks. Nothing is taken out: what the user looked at before
    /// is next.
    pub(super) fn bump(&mut self, photo: PhotoId, want: &Want) {
        if self.failed.contains(&photo) {
            return;
        }
        if let Some(making) = self.making.get(&photo) {
            // It is handed to the workers already. If it still waits there, it is moved
            // forward among them.
            if making.priority == Priority::Import && making.ticket.withdraw() {
                self.making.remove(&photo);
                self.make(photo, priority(want), want.rank);
            }
            return;
        }
        let place = (Reverse(self.asked), want.near, want.rank);
        if let Some(old) = self.places_in_line.insert(photo, place) {
            self.line.remove(&(old, photo));
        }
        self.line.insert((place, photo));
    }

    pub(super) fn leave_line(&mut self, photo: PhotoId) {
        if let Some(place) = self.places_in_line.remove(&photo) {
            self.line.remove(&(place, photo));
        }
    }

    /// Hands what the user looks at to the workers, not much more than they can do at
    /// once, so that what is asked for next does not have to wait for it.
    pub(super) fn make_line(&mut self) {
        let making = self.making.values();
        let mut busy = making.filter(|m| m.priority > Priority::Import).count();
        while let Some(&((_, near, rank), photo)) = self.line.first() {
            // The photo that the user points at does not wait at all.
            if busy > self.import_limit / 2 && rank > 0 {
                break;
            }
            self.leave_line(photo);
            self.ahead.insert(photo);
            let priority = if near {
                Priority::NearViewport
            } else {
                Priority::Visible
            };
            self.make(photo, priority, rank);
            busy += 1;
        }
    }

    pub(super) fn set_wanted(&mut self, wants: Vec<Want>) {
        self.wanted = wants
            .into_iter()
            .map(|want| ((want.photo, want.source), want))
            .collect();
        self.loading.retain(|key, loading| {
            let keep = self.wanted.contains_key(key);
            if !keep {
                loading.cancel();
            }
            keep
        });
        self.answered.retain(|key| self.wanted.contains_key(key));
        self.asked += 1;
        let wants: Vec<Want> = self.wanted.values().copied().collect();
        wants.into_iter().for_each(|want| self.load(want));
    }

    /// Whether the user changed the photo after its thumbnails were made. They are still good
    /// if there cannot be new ones.
    pub(super) fn is_outdated(&self, photo: PhotoId) -> bool {
        let photos = &self.scene.snapshot.photos;
        let Some(row) = photos.position(photo) else {
            return false;
        };
        let now = photos.picture_key(row);
        let info = self.reader.info(photo);
        let old = info.is_some_and(|info| info.source_key != now);
        let folder = self.scene.snapshot.folder(photos.folder[row]);
        old && !self.failed.contains(&photo) && folder.is_some_and(|folder| !folder.offline)
    }

    pub(super) fn load(&mut self, want: Want) {
        let key = (want.photo, want.source);
        if self.loading.contains_key(&key) || self.answered.contains(&key) {
            return;
        }
        let loading = match want.source {
            Source::Thumb(size) => {
                let waiting = self.places_in_line.contains_key(&want.photo);
                if waiting || self.making.contains_key(&want.photo) {
                    self.bump(want.photo, &want);
                    // Loaded when finished.
                    return;
                }
                if self.is_outdated(want.photo) {
                    self.bump(want.photo, &want);
                    return;
                }
                let task = Task::new(priority(&want), (want.photo, size)).rank(want.rank);
                self.reads
                    .submit(task)
                    .ok()
                    .map(|ticket| Loading { ticket, stop: None })
            }
            Source::Original(px) => {
                let stop = Arc::new(AtomicBool::new(false));
                let others = self.scene.versions.get(&want.photo);
                let others = others.map_or(&[][..], |all| &all[1..]);
                let work = Work::Original {
                    photo: want.photo,
                    others: others.to_vec(),
                    px,
                    cancelled: stop.clone(),
                };
                self.submit(work, priority(&want), want.rank)
                    .map(|ticket| Loading {
                        ticket,
                        stop: Some(stop),
                    })
            }
        };
        if let Some(loading) = loading {
            self.loading.insert(key, loading);
        }
    }
}

/// New results are told now and then while the work goes on, and at its end.
fn is_due(new: usize, most: usize, done: bool) -> bool {
    new >= most || done && new > 0
}

#[cfg(test)]
mod tests {
    use super::is_due;

    #[test]
    fn what_is_new_is_told_at_the_end_in_any_order() {
        // The last photo was done, but it was not known yet that no more come.
        assert!(!is_due(1, 100, false));
        // Then that answer arrives: it has to be told now, as no other photo will come.
        assert!(is_due(1, 100, true));
        assert!(!is_due(0, 100, true));
        assert!(is_due(100, 100, false));
    }
}
