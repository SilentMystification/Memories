//! Does what a command asks for.

use super::paused::{LongTask, Pause};
use super::*;

impl Coordinator {
    pub(super) fn act(&mut self, command: Command) {
        match command {
            Command::AddFolder(path) => self.add(path, None, Came::Added),
            Command::AddFiles(folder, names) => self.add(folder, Some(names), Came::Added),
            Command::Bring(paths, how, into) => {
                let id = self.begin(Asked::Bring(paths.clone(), how, into.clone()));
                let request = Asking {
                    id,
                    ..Default::default()
                };
                self.to_bring.push_back((paths, how, into, request));
            }
            Command::DisksFound(id, needs) => self.unfinished.found(id, needs),
            Command::GoOn(id) => self.go_on(id, &[]),
            Command::DropPaused(id) => self.drop_paused(id),
            Command::Planned(mut planned) => {
                let Some(mut request) = self.planning.take() else {
                    return;
                };
                request.stuck = if planned.stuck { request.stuck + 1 } else { 0 };
                if request.stuck >= super::MOST_STUCK {
                    planned.away.clear();
                    planned.result.error = Some("the phone does not answer".into());
                }
                let mut result = std::mem::take(&mut request.so_far);
                let places = std::mem::take(&mut request.places);
                result.add(planned.result);
                let done = result.photos + result.known + result.failed;
                let coming = planned.shots.iter().map(Shot::photos).sum::<usize>();
                self.bringing = Some(Bringing {
                    how: planned.how,
                    into: planned.into,
                    jobs: 0,
                    photos: done + coming + planned.rest,
                    waiting: planned.shots.into(),
                    result,
                    places,
                    rest: planned.rest,
                    away: planned.away,
                    request,
                });
            }
            Command::Brought(mut result, [new, known, half], away) => {
                if let Some(bringing) = &mut self.bringing {
                    // Copied before a pause, and counted then.
                    let request = &mut bringing.request;
                    let seen = &request.seen;
                    let is_photo = |place: &PathBuf| {
                        let name = place.file_name().and_then(|name| name.to_str());
                        name.is_some_and(crate::is_photo)
                    };
                    let again = |place: &&PathBuf| seen.contains(*place) && is_photo(place);
                    let again = new.iter().chain(&known).filter(again).count();
                    result.known = result.known.saturating_sub(again);
                    let places = new.iter().chain(&known);
                    let places = places.filter(|place| !seen.contains(*place));
                    let places: Vec<PathBuf> = places.cloned().collect();
                    request.half.extend(half);
                    // Those that were made only now are counted as new already.
                    new.iter().for_each(|place| {
                        request.half.remove(place);
                    });
                    let late = known.iter().filter(|place| !seen.contains(*place));
                    let late = late.filter(|place| request.half.remove(*place) && is_photo(place));
                    result.were_half(late.count());
                    bringing.places.extend(places);
                    bringing.jobs -= 1;
                    bringing.result.add(result);
                    if away.iter().any(|need| need.target) {
                        bringing.waiting.clear();
                    }
                    paused::add_needs(&mut bringing.away, away);
                }
            }
            Command::Export(photos, format, folder) => {
                let ExportChoices {
                    quality,
                    longest,
                    plain,
                    ..
                } = self.preferences.export;
                let how = Export {
                    format,
                    folder,
                    quality,
                    longest,
                    plain,
                    again: false,
                };
                let id = self.begin(Asked::Export(photos.clone(), how.clone()));
                self.export(photos, how, id);
            }
            Command::Converting(left) => self.converting = left,
            Command::Exported(photo, result, away) => {
                if let Some(running) = self.exporting.front_mut() {
                    if let Some(at) = running.running.iter().position(|p| *p == photo) {
                        running.running.swap_remove(at);
                    }
                    if !away.is_empty() {
                        running.rest.push_back(photo);
                        if away.iter().any(|need| need.target) {
                            running.rest.append(&mut running.waiting);
                        }
                        return paused::add_needs(&mut running.away, away);
                    }
                    match result.is_ok() {
                        true => running.about.done.push(photo),
                        false => running.about.failed.push(photo),
                    }
                    running.result.add(result);
                }
            }
            Command::MoveFolder(folder, path) => {
                self.stop_watching(folder);
                let result = self.catalog.move_folder(folder, path).wait();
                self.failed.clear();
                self.scan_at.insert(folder, Instant::now());
                self.after(result);
            }
            Command::RemoveFolder(folder) => {
                self.stop_working_on(folder);
                let result = self.catalog.remove_folder(folder).wait();
                self.after(result);
            }
            Command::EnableFolder(folder, enabled) => {
                let before = self.catalog.snapshot().folder(folder).map(|f| f.enabled);
                let result = self.catalog.set_folder_enabled(folder, enabled).wait();
                if let (true, Some(before)) = (result.is_ok(), before.filter(|b| *b != enabled)) {
                    let name = if enabled {
                        "Folder shown"
                    } else {
                        "Folder hidden"
                    };
                    self.remember(name.into(), Change::Folder(folder, [before, enabled]));
                }
                self.after(result);
            }
            Command::Lightroom(path, linked) => {
                match self.catalog.add_source(path, linked).wait() {
                    Ok(id) => {
                        self.told.remove(&id);
                        self.sources_changed();
                        self.sources_due = true;
                    }
                    Err(error) => self.unsaved(error),
                }
            }
            Command::Unlink(source) => {
                let _ = self.catalog.remove_source(source).wait();
                self.sources_changed();
            }
            Command::LightroomRead(all) => self.lightroom_read(all),
            Command::Rescan => {
                self.forgive();
                self.rescan();
            }
            Command::Fault(fault) => self.fault(fault),
            Command::Room(found) => self.room(found),
            Command::LibraryGood => self.library_is_good(),
            Command::PretendFull(full) => self.pretend_full(full),
            Command::Behind(behind) => self.journal.set_behind(behind),
            Command::ThumbWaits(photo) => {
                self.making.remove(&photo);
            }
            Command::FindDuplicates => {
                (self.show_found, self.search_wide) = (true, true);
                // One that runs already may have missed the latest photos.
                self.search_due |= self.searching;
                if !self.searching {
                    self.search(Priority::Import);
                }
                self.progress.comparing = 1;
            }
            Command::Comparing(left) => {
                if self.show_found {
                    self.progress.comparing = left.max(1);
                }
            }
            Command::DuplicatesFound(found) => {
                self.searching = false;
                if found.is_some() {
                    self.catalog
                        .save_setting(SEARCHED.into(), SEARCH_VERSION.into());
                }
                let consolidating = matches!(self.consolidating, Some((_, Stage::Search)));
                if (self.show_found || consolidating) && self.search_due {
                    return self.search(Priority::Import);
                }
                self.progress.comparing = 0;
                self.layout_needed = true;
                if consolidating {
                    let work = Work::ChooseRemovals;
                    if self
                        .headers
                        .submit(Task::new(Priority::Import, work))
                        .is_err()
                    {
                        self.consolidating = None;
                    }
                }
                if !std::mem::take(&mut self.show_found) {
                    return;
                }
                if let Some(sets) = &found {
                    let pairs = self.catalog.snapshot().photos.pairs.clone();
                    let open = pairs.iter().filter(|(_, pair)| pair.same.is_none());
                    let open: Vec<_> = open.map(|((a, b), _)| [*a, *b]).collect();
                    let news = Event::DuplicatesFound(sets.len(), open.len());
                    let first = sets.iter().filter_map(|set| set.photos.first().copied());
                    self.tell_about(news, first.collect(), open.concat());
                }
                match found {
                    Some(sets) if sets.is_empty() => {}
                    Some(sets) => {
                        self.duplicates = Some(Arc::new(sets));
                        self.changed_by_user();
                    }
                    None => {}
                }
            }
            Command::Compare(photos) => {
                let work = Work::Compare(photos);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::TellSame([a, b], same) => {
                let before = self.catalog.snapshot().photos.told_same(a, b);
                if let Err(error) = self.catalog.tell_same(a, b, same).wait() {
                    self.fault(error);
                }
                self.layout_needed = true;
                if before != same && (before == Some(true) || same == Some(true)) {
                    // Which photos are copies follows from it.
                    (self.search_due, self.last_search) = (true, None);
                }
            }
            Command::Review(only) => {
                let work = Work::Review(only);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::CamerasFound(found) => {
                self.looking_for_cameras = false;
                self.cameras_found(found);
            }
            Command::FindDevices => {
                let work = Work::Devices;
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::ListFolder(folder) => {
                let work = Work::ListFolder(folder);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::World => {
                let _ = self
                    .headers
                    .submit(Task::new(Priority::Visible, Work::World));
            }
            Command::Pins(view, scene) => {
                let work = Work::Pins(view, scene);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::RemoveDuplicates(files, identical) => self.remove(files, identical),
            Command::StopRemoving => {
                // Nobody means only the part that is not waiting.
                let all = self.paused.iter().map(|own| own.news());
                let waits =
                    |own: &Pause| own.what == LongTask::RemoveDuplicates && own.away.is_some();
                let waiting: Vec<u32> = all.filter(waits).map(|own| own.id).collect();
                waiting.into_iter().for_each(|id| self.drop_paused(id));
                if let Some(removing) = &mut self.removing {
                    removing.result.stopped = true;
                    // One that has not begun never will.
                    if removing.ticket.cancel() {
                        self.finish_removing(None);
                    }
                }
            }
            Command::RemovalPlanned(steps, refused) => self.removal_planned(steps, refused),
            Command::Removed(index, moved, later) => self.removed(index, moved, later),
            Command::RemovalDone(error, away) => {
                if let Some(removing) = &mut self.removing {
                    removing.away = away;
                }
                self.finish_removing(error);
            }
            Command::ShowAllPhotos => {
                self.duplicates = None;
                self.changed_by_user();
            }
            Command::OpenView(id, view) => {
                self.views.push((id, Arc::new(view)));
                self.changed_by_user();
            }
            Command::CloseView(id) => {
                self.views.retain(|(other, _)| *other != id);
                self.shapes.remove(&id);
            }
            Command::ShapeGrid(id, shape) => {
                let before = self.shapes.insert(id, shape);
                if self.preferences.in_rows() && before != Some(shape) {
                    self.changed_by_user();
                }
            }
            Command::Edit(photos, change) => self.edit(photos, change),
            Command::Note(photos, text) => self.note(photos, &text),
            Command::FindOriginal(photo) => {
                let work = Work::FindOriginal(photo);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::FoldersSearched(found) => self.folders_searched(found),
            Command::Program(version, file) => {
                self.program = Some((version, file));
                self.update_at = Instant::now() + UPDATE_FIRST;
            }
            Command::FetchFaceModel(id) => {
                if self.fetching_model.is_none() {
                    let stop = Arc::new(AtomicBool::new(false));
                    let work = Work::Recognition(Recognition::FetchFaceModel(id, stop.clone()));
                    if self.submit(work, Priority::Visible, 0).is_some() {
                        self.fetching_model = Some(stop);
                    }
                }
            }
            Command::StopFaceModel => {
                if let Some(stop) = &self.fetching_model {
                    stop.store(true, Relaxed);
                }
            }
            Command::FaceModelFetched(id, news) => {
                self.fetching_model = None;
                let ready = news == FaceModelNews::Ready;
                if ready && self.preferences.people && self.preferences.face_model == id {
                    // Told once it can be used.
                    self.open_faces();
                } else {
                    self.events.send(Event::FaceModel(news));
                }
            }
            Command::FacesOpened(result) => {
                self.faces_open = result.is_ok() && self.preferences.people;
                self.faces_pass.restart();
                self.to_look.clear();
                self.people_due = true;
                self.events.send(Event::FaceModel(match result {
                    Ok(_) => FaceModelNews::Ready,
                    Err(news) => news,
                }));
            }
            Command::UnseenFound(photos, after) => {
                if self.faces_pass.ended(after) && self.faces_open {
                    self.to_look.extend(photos);
                }
                // This answer can come after the last photo was done.
                self.show_faces();
            }
            Command::FacesLooked(new) => {
                self.looking = self.looking.saturating_sub(1);
                self.faces_new += new as usize;
                self.show_faces();
            }
            Command::TellFaces(faces, about) => self.tell_faces(&faces, &about),
            Command::GuessPeople => self.people_due = true,
            Command::PeopleGuessed(found) => {
                self.guessing_people = false;
                if let Some(found) = found {
                    self.events.send(Event::People(found));
                }
            }
            Command::TextsOpened(result) => {
                self.opening_texts = false;
                if self.texts_wish {
                    return self.open_texts();
                }
                self.texts_open = result.is_ok() && self.preferences.texts;
                self.texts_pass.restart();
                self.layout_needed = true;
                self.events.send(Event::TextModel(match result {
                    Ok(()) => FaceModelNews::Ready,
                    Err(news) => news,
                }));
            }
            Command::UnreadFound(photos, after) => {
                if self.texts_pass.ended(after) && self.texts_open {
                    self.to_read.extend(photos);
                }
                // This answer can come after the last photo was done.
                self.show_texts();
            }
            Command::TextRead => {
                self.reading -= 1;
                self.texts_new += 1;
                self.show_texts();
            }
            Command::ForgetTexts => {
                // Or they would be read again at once.
                let mut new = self.preferences.clone();
                if std::mem::take(&mut new.texts) {
                    self.set_preferences(new.clone());
                    self.events.send(Event::Preferences(Box::new(new)));
                }
                let _ = self.submit(
                    Work::Recognition(Recognition::ForgetTexts),
                    Priority::Visible,
                    0,
                );
            }
            Command::TextsForgotten(result) => self.after(result),
            Command::FetchLookModel => {
                if self.fetching_look.is_none() {
                    let stop = Arc::new(AtomicBool::new(false));
                    let id = self.preferences.look_model.clone();
                    let work = Work::Recognition(Recognition::FetchLookModel(id, stop.clone()));
                    if self.submit(work, Priority::Visible, 0).is_some() {
                        self.fetching_look = Some(stop);
                    }
                }
            }
            Command::StopLookModel => {
                if let Some(stop) = &self.fetching_look {
                    stop.store(true, Relaxed);
                }
            }
            Command::LookModelFetched(news) => {
                self.fetching_look = None;
                if news == FaceModelNews::Ready && self.preferences.looks {
                    // Told once it can be used.
                    self.open_looks();
                } else {
                    self.events.send(Event::LookModel(news));
                }
            }
            Command::LooksOpened(result) => {
                self.opening_looks = false;
                if self.looks_wish {
                    return self.open_looks();
                }
                self.looks_open = result.is_ok() && self.preferences.looks;
                self.looks_pass.restart();
                self.layout_needed = true;
                self.events.send(Event::LookModel(match result {
                    Ok(()) => FaceModelNews::Ready,
                    Err(news) => news,
                }));
            }
            Command::UnsightedFound(photos, after) => {
                if self.looks_pass.ended(after) && self.looks_open {
                    self.to_see.extend(photos);
                }
                // This answer can come after the last photo was done.
                self.show_looks();
            }
            Command::PhotoSeen => {
                self.seeing -= 1;
                self.seen_new += 1;
                self.show_looks();
            }
            Command::ForgetLooks => {
                // Or they would be looked at again at once.
                let mut new = self.preferences.clone();
                if std::mem::take(&mut new.looks) {
                    self.set_preferences(new.clone());
                    self.events.send(Event::Preferences(Box::new(new)));
                }
                let _ = self.submit(
                    Work::Recognition(Recognition::ForgetLooks),
                    Priority::Visible,
                    0,
                );
            }
            Command::LooksForgotten(result) => {
                self.layout_needed = true;
                self.after(result)
            }
            Command::ForgetFaces => {
                // Or they would be found again at once.
                let mut new = self.preferences.clone();
                if std::mem::take(&mut new.people) {
                    self.set_preferences(new.clone());
                    self.events.send(Event::Preferences(Box::new(new)));
                }
                let _ = self.submit(
                    Work::Recognition(Recognition::ForgetFaces),
                    Priority::Visible,
                    0,
                );
            }
            Command::FacesForgotten(result) => {
                self.events.send(Event::People(Arc::default()));
                self.after(result);
            }
            Command::StartOver => {
                let own = &self.preferences;
                let on = [own.people, own.texts, own.looks];
                let work = Work::Recognition(Recognition::StartOver(on));
                let _ = self.submit(work, Priority::Visible, 0);
            }
            Command::StartedOver(result) => {
                self.faces_pass.restart();
                self.to_look.clear();
                // What they had loaded is gone, and all begins when they are open again.
                if self.preferences.texts {
                    self.open_texts();
                }
                if self.preferences.looks {
                    self.open_looks();
                }
                self.layout_needed = true;
                self.after(result);
            }
            Command::LookForUpdate => self.look_for_update(true),
            Command::LookedForUpdate(answered) => {
                let wait = if answered {
                    UPDATE_INTERVAL
                } else {
                    UPDATE_AGAIN
                };
                self.update_at = Instant::now() + wait;
            }
            Command::InstallUpdate(release) => {
                let Some((this, file)) = self.program.clone().filter(|_| self.updating.is_none())
                else {
                    return;
                };
                let stop = Arc::new(AtomicBool::new(false));
                let work = Work::InstallUpdate(release, this, file, stop.clone());
                if self.submit(work, Priority::Visible, 0).is_some() {
                    self.updating = Some(stop);
                }
            }
            Command::StopUpdate => {
                if let Some(stop) = &self.updating {
                    stop.store(true, Relaxed);
                }
            }
            Command::UpdateDone => self.updating = None,
            Command::SuggestSearches => {
                let work = Work::Examples(
                    Box::new(self.catalog.snapshot()),
                    self.today,
                    self.known_habits(),
                );
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::KeepNotices(text) => {
                self.catalog.save_setting(NOTICES.into(), text);
            }
            Command::KeepTyping(text) => {
                self.catalog.save_setting(TYPING.into(), text);
            }
            Command::Searched(_) if !self.preferences.habits => {}
            Command::Searched(text) => {
                self.habits.add(&text, seconds_now());
                self.catalog.save_setting(HABITS.into(), self.habits.text());
            }
            Command::ForgetSearches(what) => {
                let now = seconds_now();
                let since = match what {
                    Forget::Session => self.began,
                    Forget::Hour => now.saturating_sub(60 * 60),
                    Forget::Day => now.saturating_sub(24 * 60 * 60),
                    Forget::Month => now.saturating_sub(30 * 24 * 60 * 60),
                    Forget::Year => now.saturating_sub(365 * 24 * 60 * 60),
                    Forget::All => 0,
                };
                self.habits.forget(since);
                self.catalog.save_setting(HABITS.into(), self.habits.text());
            }
            Command::DrivesSeen(seen, readable, back) => {
                self.looking_for_drives = false;
                self.disks_are_back(back);
                for (folder, now) in &seen {
                    // Scanned once for each change, because something else can be at its place,
                    // and for as long as its files are there.
                    let new = now.is_reachable() && self.drives.get(folder) != Some(now);
                    if (now.ready || new) && !self.scanning.contains(folder) {
                        self.scan_at.insert(*folder, Instant::now());
                        // What could not be made while it was away can be made now.
                        self.try_again(*folder);
                    }
                }
                self.drives = seen;
                self.read_again(readable);
            }
            Command::FolderBack => self.layout_needed = true,
            Command::DrivesStuck => {
                self.looking_for_drives = false;
                self.drives_at = Instant::now() + super::soon(STUCK_DRIVES);
            }
            Command::FileRead(photo) => {
                self.gone.remove(&photo);
                let snapshot = &self.scene.snapshot;
                let row = snapshot.photos.position(photo);
                let folder = row.and_then(|row| snapshot.folder(snapshot.photos.folder[row]));
                if folder.is_some_and(|folder| folder.offline) {
                    self.drives_at = Instant::now();
                }
            }
            Command::Lens(photo) => {
                let work = Work::Lenses(vec![photo], true);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::CorrectLenses(photos) => {
                let work = Work::Lenses(photos, false);
                let _ = self.headers.submit(Task::new(Priority::Import, work));
            }
            Command::LensesFound(found) => self.correct_lenses(&found),
            Command::Merge(photos) => {
                for photo in photos {
                    let Some(series) = self.scene.brackets.get(&photo).cloned() else {
                        continue;
                    };
                    let work = Work::Merge(photo, series);
                    if self.submit(work, Priority::Import, 0).is_some() {
                        self.merging += 1;
                    }
                }
            }
            Command::Merged(photo, result) => {
                self.merging = self.merging.saturating_sub(1);
                match result {
                    Ok(()) => self.edit(vec![photo], EditChange::Merged(true)),
                    Err(why) => {
                        let text = format!("The exposures were not merged: {why}");
                        self.events.send(Event::PhotoProblem(text, photo, false));
                    }
                }
            }
            Command::Tell(photos, telling) => self.tell(photos, telling),
            Command::WriteTimes(photos) => {
                let scene = &self.scene;
                let known = &scene.snapshot.photos;
                let file = |photo: PhotoId| {
                    let row = known.position(photo)?;
                    let taken = known.taken[row];
                    (taken != memories_catalog::NO_DATE).then_some((photo, taken))
                };
                let all: Vec<_> = photos.into_iter().filter_map(file).collect();
                let task = Asked::Times(all);
                let id = self.begin(task.clone());
                self.write(id, task, None);
            }
            Command::Written(id, did, rest, away) => self.written(id, did, rest, away),
            Command::WriteSideFiles(photos, add) => {
                let said = crate::side_files::said(&self.scene, photos.as_deref());
                let all = said.iter().map(|(photo, _)| *photo).collect();
                let task = Asked::SideFiles(all, add);
                let id = self.begin(task.clone());
                self.write(id, task, Some(said));
            }
            Command::SecondDisk(folder, files) => {
                let stop = Arc::new(AtomicBool::new(false));
                let old = std::mem::replace(&mut self.second_disk, stop.clone());
                old.store(true, Relaxed);
                if let Some(files) = files {
                    let task = Asked::Copy(folder, files);
                    let id = self.begin(task.clone());
                    return self.write(id, task, None);
                }
                let work = Work::SecondDisk(folder, stop);
                let _ = self.submit(work, Priority::Visible, 0);
            }
            Command::BestShot(shots) => {
                let _ = self.submit(Work::BestShot(shots), Priority::Visible, 0);
            }
            Command::CleanUp(begin) => {
                let stop = Arc::new(AtomicBool::new(false));
                let old = std::mem::replace(&mut self.cleanup, stop.clone());
                old.store(true, Relaxed);
                if begin {
                    let work = Work::CleanUp(self.scene.clone(), stop);
                    let _ = self.submit(work, Priority::Visible, 0);
                }
            }
            Command::StopSecondDisk => self.second_disk.store(true, Relaxed),
            Command::UndoSideFiles => {
                let id = self.begin(Asked::NoSideFiles);
                self.write(id, Asked::NoSideFiles, None);
            }
            Command::Ignored(folder, found) => drop(self.ignored.insert(folder, found)),
            Command::RestoreTimes => {
                let id = self.begin(Asked::OldTimes);
                self.write(id, Asked::OldTimes, None);
            }
            Command::Plain(photo, px) => {
                let work = Work::Plain(photo, px);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::AddCategory(name) => {
                let result = self.catalog.add_field(&name).wait();
                self.after(result.map(drop));
            }
            Command::Assign(photos, field, value) => {
                // Who is in a photo says something about its faces.
                self.people_due |= field == crate::PEOPLE_FIELD;
                let photos = self.all_versions(photos);
                // Such as "Conventions/Magfest".
                let names: Vec<&str> = value.split('/').map(str::trim).collect();
                let fields = self.catalog.snapshot().fields;
                let whole = fields.with_name(fields::GROUP, &value).is_some();
                let nested = field == "Group"
                    && !whole
                    && (2..=crate::nest::DEEPEST).contains(&names.len())
                    && names.iter().all(|name| !name.is_empty());
                let name = if nested {
                    names[names.len() - 1]
                } else {
                    &value
                };
                let result = self.catalog.assign(photos, &field, name).wait();
                if let (true, Ok(mut inner)) = (nested, &result) {
                    for outer in names.iter().rev().skip(1) {
                        self.nest(inner, Some(outer));
                        let fields = self.catalog.snapshot().fields;
                        match fields.with_name(fields::GROUP, outer) {
                            Some(value) => inner = value.id,
                            None => break,
                        }
                    }
                }
                self.after(result.map(drop));
            }
            Command::Tag(thing, keyword) => {
                let result = self.catalog.tag(thing, fields::KEYWORD, &keyword).wait();
                self.after(result.map(drop));
            }
            Command::Search(text) => {
                if self.search_text != text {
                    self.search_text = text;
                    self.changed_by_user();
                }
            }
            Command::SaveSearch(text, group) => {
                let thing = Thing::Search(text.trim().to_owned());
                let result = self.catalog.tag(thing, "Group", &group).wait();
                self.after(result.map(drop));
            }
            Command::Untag(thing, value) => {
                let result = self.catalog.untag(thing, value).wait();
                self.after(result);
            }
            Command::Unassign(photos, value) => {
                self.people_due = true;
                let photos = self.all_versions(photos);
                let newest = photos.iter().max().copied();
                let result = self.catalog.unassign(photos, value).wait();
                self.after(result);
                // The program does not ask whether they belong to it.
                let fields = self.catalog.snapshot().fields;
                let trip = fields.value(value).and_then(|value| value.trip.clone());
                if let Some(mut trip) = trip {
                    if trip.asked < newest {
                        trip.asked = newest;
                        let result = self.catalog.set_trip(value, Some(trip)).wait();
                        self.after(result);
                    }
                }
            }
            Command::Clear(photos, field) => {
                let photos = self.all_versions(photos);
                let result = self.catalog.clear(photos, field).wait();
                self.after(result);
            }
            Command::RenameValue(value, name, merge) => {
                let result = self.catalog.rename_value(value, &name, merge).wait();
                self.after(result);
            }
            Command::SaveMerges(steps) => {
                let _ = self.submit(Work::BackUpForMerges(steps), Priority::Visible, 0);
            }
            Command::ChangeMerges(steps) => {
                use memories_catalog::Step as MergeStep;
                let whole = steps.into_iter().map(|step| match step {
                    MergeStep::Attribute(value, photos, from) => {
                        MergeStep::Attribute(value, self.all_versions(photos), from)
                    }
                    MergeStep::Take(value, photos) => {
                        MergeStep::Take(value, self.all_versions(photos))
                    }
                    step => step,
                });
                match self.catalog.change_merges(whole.collect()).wait() {
                    Ok(()) => self.changed_by_user(),
                    Err(error) => self.events.send(Event::MergesRefused(error.to_string())),
                }
            }
            Command::ColorValue(value, color) => {
                let result = self.catalog.color_value(value, color).wait();
                self.after(result);
            }
            Command::EmblemValue(value, emblem) => {
                let result = self.catalog.emblem_value(value, emblem).wait();
                self.after(result);
            }
            Command::SetTrip(value, trip) => {
                let result = self.catalog.set_trip(value, trip).wait();
                self.after(result);
            }
            Command::AddToTrip(photos, name) => {
                if !photos.is_empty() {
                    self.act(Command::Assign(photos, "Group".into(), name.clone()));
                }
                let snapshot = self.catalog.snapshot();
                // As for a group: the last part of "Travel/Rome".
                let fields = &snapshot.fields;
                let last = || name.rsplit('/').next().map(str::trim);
                let known = fields
                    .with_name(fields::GROUP, &name)
                    .or_else(|| fields.with_name(fields::GROUP, last()?));
                let Some(value) = known.filter(|value| value.trip.is_none()) else {
                    return;
                };
                let trip = memories_catalog::Trip {
                    finest: Some(memories_catalog::Finest::City),
                    // Those that are there already can be seen beside the trip.
                    asked: snapshot.photos.id.last().copied(),
                    ..Default::default()
                };
                self.act(Command::SetTrip(value.id, Some(trip)));
            }
            Command::TripClock(value, device, by) => {
                let snapshot = self.catalog.snapshot();
                if let Some(clock) = crate::travel::clock(&snapshot, value, device, by) {
                    self.set_clock(clock);
                }
            }
            Command::Nest(value, outer) => self.nest(value, outer.as_deref()),
            Command::RemoveValue(value) => {
                // Groups inside of it go one step out.
                let fields = self.catalog.snapshot().fields;
                if let Some(field) = fields.value(value).map(|value| value.field) {
                    let around = nest::around(&fields, field);
                    let outer = around.get(&value).and_then(|outer| fields.value(*outer));
                    for (inner, _) in around.iter().filter(|(_, outer)| **outer == value) {
                        self.nest(*inner, outer.map(|outer| outer.name.as_str()));
                    }
                }
                let result = self.catalog.remove_value(value).wait();
                self.after(result);
            }
            Command::WatchSpace(library) => {
                self.imports = Some(library);
                self.space_at = Instant::now();
            }
            Command::SpaceFound(low) => {
                self.looking_at_space = false;
                for disk in &low {
                    if !self.low.iter().any(|known| known.total == disk.total) {
                        self.events.send(Event::LowSpace(disk.clone()));
                    }
                }
                self.low = low;
            }
            Command::LookOutside(into) => {
                let work = Work::Spread(into, false);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::Consolidate(into, unique) => {
                if self.consolidating.is_some() {
                    return;
                }
                self.consolidating = Some((into, Stage::Search));
                if unique && CAN_REMOVE {
                    // The latest photos may not have been compared yet.
                    self.search_due |= self.searching;
                    if !self.searching {
                        self.search(Priority::Import);
                    }
                    self.progress.comparing = 1;
                } else {
                    self.gather();
                }
            }
            Command::RemovalsChosen(files) => {
                if !matches!(self.consolidating, Some((_, Stage::Search))) {
                    return;
                }
                if files.is_empty() || self.removing.is_some() {
                    return self.gather();
                }
                if let Some((_, step)) = &mut self.consolidating {
                    *step = Stage::Remove;
                }
                self.remove(files, false);
                if self.removing.is_none() {
                    self.gather();
                }
            }
            Command::GatherPlanned(sources, into, fits) => {
                self.consolidating = None;
                if !fits {
                    let text = "There is not enough free space to consolidate the library";
                    self.events.send(Event::Warning(text.into()));
                } else if sources.is_empty() {
                    // Whoever asked for it is told that it is done.
                    let nothing = Brought::default();
                    self.events.send(Event::Brought(Bring::Gather, nothing));
                } else {
                    self.act(Command::Bring(sources, Bring::Gather, into));
                }
            }
            Command::CorrectClock(photo, taken, only_day) => {
                self.correct_clock(photo, taken, only_day);
            }
            Command::ResetClock(device) => self.set_clock(Clock::always(device, 0)),
            Command::Locate(photo) => {
                if let Ok(path) = self.catalog.photo_path(photo) {
                    let has_raw = self.catalog.has_raw(photo).unwrap_or(false);
                    self.events.send(Event::Located(photo, path, has_raw));
                }
            }
            Command::Files(view, photos) => {
                let live = photos.iter().filter_map(|photo| self.scene.live.get(photo));
                let live: Vec<PhotoId> = live.copied().collect();
                let photos = photos.into_iter().chain(live).collect();
                let work = Work::Files(view, photos);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::AsJpeg(view, photos) => {
                let how = Export {
                    format: ExportFormat::Jpeg,
                    folder: export::for_clipboard(),
                    quality: self.preferences.export.quality,
                    longest: 0,
                    plain: false,
                    again: false,
                };
                let _ = self.submit(Work::AsJpeg(view, photos, how), Priority::Visible, 0);
            }
            Command::OpenVideo(video) => {
                // Of a Live Photo, the video beside it.
                let file = self.scene.live.get(&video).copied().unwrap_or(video);
                self.submit(Work::OpenVideo(video, file), Priority::Visible, 0);
            }
            Command::Stereo(files) => {
                self.submit(Work::Stereo(files), Priority::Visible, 0);
            }
            Command::SetPreferences(new) => {
                let (old, new) = (self.preferences.clone(), *new);
                if old != new {
                    if old.track != new.track {
                        // If at all, then now.
                        self.update_at = Instant::now();
                    }
                    // What was used last is no choice of the user, so nobody wants to undo it.
                    if !new.differs_only_in_last_used(&old) {
                        let name = name_of_change(&old, &new).to_owned();
                        self.remember(name, Change::Preferences(Box::new([old, new.clone()])));
                    }
                }
                self.set_preferences(new);
            }
            Command::Step(undo) => self.step(undo),
            Command::Want(wants) => self.set_wanted(wants),
            Command::SaveProfile => {
                memories_profile::stop();
                self.submit(Work::SaveProfile, Priority::Visible, 0);
            }
            Command::TakeBack(scene) => drop(scene),
            Command::PretendMemory(memory) => {
                self.pretended = Some(memory);
                self.memory_at = None;
            }
            Command::PretendHeld(held) => self.held = held,
            Command::VerifyNow => self.verify_now(),
            Command::Verified(last, changed) => self.verified(last, changed),
            Command::TellWhenDone(number) => {
                self.questions.push(number);
                self.looks_due = [true; 2];
                (self.cameras_at, self.drives_at) = (Instant::now(), Instant::now());
            }
            Command::BackUp => {
                if self.backing_up {
                    self.backup_asked = true;
                } else {
                    self.back_up(true);
                }
            }
            Command::BackedUp(done) => {
                self.backing_up = false;
                let wait = if done { BACKUP_INTERVAL } else { BACKUP_AGAIN };
                self.back_up_at = Instant::now() + wait;
                if std::mem::take(&mut self.backup_asked) {
                    self.back_up(true);
                }
            }
            Command::WatchStats(false) => self.watch = None,
            Command::WatchStats(true) => {
                self.watch.get_or_insert_with(|| Watch {
                    sampler: Default::default(),
                    next: Instant::now(),
                    busy: false,
                });
            }
            Command::Sampled(mut stats) => {
                // Nobody looks any more if it is off.
                let Some(watch) = &mut self.watch else {
                    return;
                };
                for lane in [self.work.stats(), self.headers.stats(), self.reads.stats()] {
                    stats.jobs_running += lane.running;
                    stats.jobs_waiting += lane.queued.iter().sum::<usize>();
                }
                // The job that measured may still count as running.
                stats.jobs_running = stats.jobs_running.saturating_sub(1);
                let last = self.last_original.lock();
                stats.last_original = *last.unwrap_or_else(PoisonError::into_inner);
                watch.next = Instant::now() + STATS_INTERVAL;
                watch.busy = false;
                self.events.send(Event::Stats(stats));
            }
            Command::Quit => unreachable!("handled by the loop"),
            Command::Checked(changed) => {
                self.checking = false;
                self.layout_needed |= changed;
                if changed {
                    // Damage explains why a photo differs from its copies.
                    (self.search_due, self.last_search) = (true, None);
                }
            }
            Command::Suspects(photos) => {
                let new = photos.into_iter().filter(|p| !self.checked.contains(p));
                self.to_check.extend(new);
            }
            Command::DamageFound => self.layout_needed = true,
            Command::FileGone(photo) => {
                let snapshot = &self.scene.snapshot;
                let row = snapshot.photos.position(photo);
                let folder = row.and_then(|row| snapshot.folder(snapshot.photos.folder[row]));
                let folder = folder.filter(|folder| !folder.offline).map(|f| f.id);
                // Once only: the scan may find it where it cannot be read.
                if let Some(folder) = folder.filter(|_| !self.gone.contains_key(&photo)) {
                    let gone = Gone {
                        tries: 0,
                        until: Instant::now(),
                    };
                    self.gone.insert(photo, gone);
                    let soon = Instant::now() + super::soon(super::DRIVE_INTERVAL);
                    self.drives_at = self.drives_at.min(soon);
                    self.scan_at.insert(folder, Instant::now());
                }
            }
            Command::LookAgainAt(folder) => {
                let times = self.scanned_again.entry(folder).or_default();
                *times += 1;
                if *times <= super::SCANS_AGAIN {
                    let wait = super::soon(super::DRIVE_INTERVAL) * (*times - 1);
                    self.scan_at.insert(folder, Instant::now() + wait);
                }
            }
            Command::FolderMoved(from, to) => self.folder_moved(&from, &to),
            Command::RawHashed(last) => {
                self.raw_pass.ended(last);
            }
            Command::CreatedRead(last) => {
                self.creations_pass.ended(last);
                self.layout_needed |= last.is_none();
            }
            Command::LocationsRead(last, found) => {
                self.locations_pass.ended(last);
                // Shown together with the next hashes, not after every few photos.
                self.hashes_new |= found;
            }
            Command::Failed(failed) => {
                let path = failed.photo.and_then(|p| self.catalog.photo_path(p).ok());
                let name = path.as_ref().and_then(|path| path.file_name());
                let name = name.map(|name| name.to_string_lossy());
                let text = failed.text(name.as_deref());
                match failed.photo {
                    Some(photo) => {
                        let event = Event::PhotoProblem(text, photo, failed.can_try_again());
                        self.events.send(event);
                    }
                    None => self.problem(text),
                }
            }
            Command::PhotosOf(view, files) => {
                let work = Work::PhotosOf(view, files);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::FindFile(view, name) => {
                let work = Work::FindFile(view, name);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            // What was done already is found to be done, and left out.
            Command::TryAgain => {
                self.faces_pass.restart();
                self.to_look.clear();
                self.texts_pass.restart();
                self.looks_pass.restart();
                self.to_see.clear();
            }
            Command::LayoutFailed => self.layout_running = false,
            Command::TryHeic(photo) => {
                let _ = self.submit(Work::TryHeic(photo), Priority::Maintenance, 0);
            }
            Command::Scanned { folder, files } => {
                debug!("folder {}: {} new or changed files", folder.0, files.len());
                self.scanning.remove(&folder);
                if self.scanning.is_empty() {
                    self.tell_ignored();
                }
                self.raw_pass.restart();
                self.locations_pass.restart();
                self.creations_pass.restart();
                self.faces_pass.restart();
                self.to_look.clear();
                self.texts_pass.restart();
                self.looks_pass.restart();
                self.to_see.clear();
                for chunk in files.chunks(METADATA_BATCH) {
                    self.files.push_back((folder, chunk.to_vec()));
                }
                // The scan may have marked photos as missing or returned.
                self.layout_needed = true;
            }
            Command::MetadataRead(files, failed) => {
                self.file_jobs -= 1;
                self.files_in_jobs -= files;
                self.progress.failed += failed;
                self.layout_needed = true;
                // They may be in a linked catalog that has not changed.
                self.sources_due |= files > failed && !self.sources.is_empty();
            }
            Command::LayoutReady {
                scene,
                views,
                kept,
                missing,
                unchecked,
            } => {
                self.layout_ready(scene, kept, missing);
                // Photos the user has opened may be waiting as well.
                let known: HashSet<PhotoId> = unchecked.iter().copied().collect();
                self.to_check.retain(|photo| !known.contains(photo));
                let new = unchecked.into_iter();
                let new = new.filter(|photo| !self.checked.contains(photo));
                self.to_check.extend(new);
                for (id, scene) in views {
                    self.events.send(Event::Scene(id, scene));
                }
                self.send_tiny();
            }
            Command::ThumbStored(photo) => {
                self.making.remove(&photo);
                self.again.remove(&photo);
                self.leave_line(photo);
                if self.layout_running {
                    self.made.insert(photo);
                }
                self.progress.thumbs_done += 1;
                self.hashes_new = true;
                self.search_due = true;
                let photos = &self.scene.snapshot.photos;
                if let Some(slot) = photos.position(photo) {
                    self.tiny.renew(slot);
                    self.tiny_changed = true;
                }
                let waiting: Vec<Want> = self
                    .wanted
                    .values()
                    .filter(|want| want.photo == photo)
                    .copied()
                    .collect();
                waiting.into_iter().for_each(|want| self.load(want));
            }
            Command::Renewed(photos) => {
                for photo in photos {
                    self.gone.remove(&photo);
                    if self.failed.remove(&photo) {
                        self.progress.failed = self.progress.failed.saturating_sub(1);
                    }
                    if self.making.contains_key(&photo) {
                        self.again.insert(photo);
                    }
                }
                self.layout_needed = true;
            }
            Command::ThumbFailed(photo) => {
                self.making.remove(&photo);
                if self.again.remove(&photo) {
                    // The next layout finds that it is missing.
                    self.layout_needed = true;
                    return;
                }
                self.failed.insert(photo);
                self.progress.failed += 1;
                // The old ones have to do.
                let waiting = self.wanted.values().filter(|want| want.photo == photo);
                let waiting: Vec<Want> = waiting.copied().collect();
                waiting.into_iter().for_each(|want| self.load(want));
            }
            Command::GpuDeclined(photo, priority) => {
                debug!("the processor has to do photo {}", photo.0);
                self.making.remove(&photo);
                self.make_with(photo, priority, 0, true);
            }
            Command::ThumbRead(photo, size, found) => {
                let key = (photo, Source::Thumb(size));
                self.loading.remove(&key);
                if found {
                    self.wanted.remove(&key);
                } else if let Some(want) = self.wanted.get(&key).copied() {
                    // Damaged or not made yet. Make it, ahead of the import.
                    self.bump(photo, &want);
                }
            }
            Command::OriginalDone(photo, px, of) => {
                let key = (photo, Source::Original(px));
                let own = self.loading.get(&key).and_then(|own| own.stop.as_ref());
                if !own.is_some_and(|own| Arc::ptr_eq(own, &of)) {
                    // It was cancelled too late. If it was asked for again since, the new one is
                    // still on its way, and if it will be, it has to come again.
                    return;
                }
                self.loading.remove(&key);
                self.wanted.remove(&key);
                self.answered.insert(key);
                // The user looks at it, so it is worth knowing.
                let photos = &self.scene.snapshot.photos;
                let row = photos.position(photo);
                let unknown = row.is_some_and(|i| photos.condition[i] == Condition::Unknown);
                if unknown && !self.checked.contains(&photo) {
                    self.to_check.push_front(photo);
                }
            }
            Command::DiskChanged(paths) => {
                let snapshot = self.catalog.snapshot();
                for folder in snapshot.folders.iter() {
                    if paths.iter().any(|path| path.starts_with(&folder.path)) {
                        self.scan_at
                            .insert(folder.id, Instant::now() + super::soon(WATCH_DELAY));
                    }
                }
            }
        }
    }
}
