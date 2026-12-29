//! What goes on in the engine, told as notices and as jobs.

use super::*;

/// Turns the engine's numbers into notices about work and folders.
pub struct Activity {
    /// Reading files and making thumbnails, including short breaks.
    import: Option<Import>,
    /// Photos in the library.
    photos: usize,
    /// Those the user knows about, once the library has been read. Not taken when
    /// an import starts: news arrive in batches, and the first photos may come
    /// together with the news of the start.
    photos_told: Option<usize>,
    /// The library as it is now, and the last photo of it that the user knows about.
    library: Option<Arc<Columns>>,
    last_told: PhotoId,
    thumbs_told: usize,
    pub(super) folders: Arc<Vec<Folder>>,
    /// Folders that the user was told are not connected.
    offline: HashSet<FolderId>,
    /// The first look at the folders has finished. What is known about them
    /// before that is from the last time the app ran.
    pub(super) checked: bool,
    /// Most photos left to compare in the running search for duplicates.
    comparing: usize,
    /// Photos are being copied or moved.
    bringing: bool,
    /// Photos are being exported.
    exporting: bool,
    /// JPEG files are being made.
    converting: bool,
    /// Duplicates are being removed.
    removing: bool,
}

struct Import {
    /// Set by the first update.
    started: Option<f64>,
    idle_since: Option<f64>,
    /// The user waits for the result.
    asked: bool,
    /// Has a card.
    shown: bool,
}

impl Import {
    fn new(asked: bool) -> Self {
        Self {
            started: None,
            idle_since: None,
            asked,
            shown: false,
        }
    }
}

impl Default for Activity {
    fn default() -> Self {
        Self {
            // The engine looks at all folders when it starts.
            import: Some(Import::new(false)),
            photos: 0,
            photos_told: None,
            library: None,
            last_told: PhotoId(0),
            thumbs_told: 0,
            folders: Default::default(),
            offline: HashSet::new(),
            checked: false,
            comparing: 0,
            bringing: false,
            exporting: false,
            converting: false,
            removing: false,
        }
    }
}

impl Activity {
    /// The user started looking for photos.
    pub fn asked(&mut self) {
        let import = self.import.get_or_insert_with(|| Import::new(true));
        import.asked = true;
        // Counts again from now, as the engine may not have started yet.
        import.idle_since = None;
    }

    /// An import goes on, or has ended and was not told yet.
    pub fn is_importing(&self) -> bool {
        self.import.is_some()
    }

    /// Something else is reported instead of an empty result.
    pub fn failed(&mut self) {
        if let Some(import) = &mut self.import {
            import.asked = false;
        }
    }

    pub fn library(&mut self, snapshot: &Snapshot) {
        if self.library.is_none() {
            self.last_told = last_of(&snapshot.photos);
        }
        self.library = Some(snapshot.photos.clone());
        self.count(snapshot.photos.len());
        self.folders = snapshot.folders.clone();
    }

    pub(super) fn count(&mut self, photos: usize) {
        self.photos = photos;
        // Fewer after a folder was removed.
        self.photos_told = Some(self.photos_told.map_or(photos, |told| told.min(photos)));
    }

    pub fn brought(&mut self, how: Bring, result: &Brought, notices: &mut Notices) {
        self.bringing = false;
        let done = if matches!(how, Bring::Move | Bring::Gather) {
            "moved"
        } else {
            "copied"
        };
        let error = result.error.as_deref().unwrap_or_default();
        let what = counted(result.failed, "photo");
        let failed = format!("{what} could not be {done}");
        // An import of which nothing came in needs the user. One photo among many does not.
        // So does a consolidation that has not copied everything.
        if result.failed > 0 && (result.photos == 0 || how == Bring::Gather) {
            let note = error.to_owned();
            let title = &failed;
            return notices.done(Topic::Bring, Kind::Critical, title, note, true, None);
        }
        if result.failed > 0 {
            notices.problem(&format!("{failed}: {error}"));
        }
        let mut notes = Vec::new();
        let title = match (result.photos, result.known) {
            (0, 0) if how == Bring::Gather => "All photos are in the library".to_owned(),
            (0, 0) => "There are no photos in what you added".to_owned(),
            (0, _) => "All photos are in the library already".to_owned(),
            (new, known) => {
                if known > 0 {
                    notes.push(format!("{known} were there already"));
                }
                format!("{} {done} into the library", counted(new, "photo"))
            }
        };
        match result.others {
            0 => {}
            1 => notes.push("1 other file left where it was".into()),
            n => notes.push(format!("{n} other files left where they were")),
        }
        let note = notes.join(", ");
        let kind = match result.photos {
            _ if result.failed > 0 => Kind::Warning,
            0 if how != Bring::Gather => Kind::Info,
            _ => Kind::Success,
        };
        notices.done(Topic::Bring, kind, &title, note, true, None);
    }

    /// Numbers of photos: corrected, with an unknown lens, and corrected by their file.
    pub fn lenses_corrected(&self, counts: [usize; 3], notices: &mut Notices) {
        let [corrected, unknown, already] = counts;
        let title = match corrected {
            0 => "No lens was corrected".to_owned(),
            _ => format!("Lens corrected in {}", counted(corrected, "photo")),
        };
        let mut note = Vec::new();
        if unknown > 0 {
            note.push(format!(
                "Not known: the lens of {}",
                counted(unknown, "photo")
            ));
        }
        if already > 0 {
            let photos = counted(already, "photo");
            note.push(format!("Done before with numbers from the file: {photos}"));
        }
        let kind = if corrected > 0 {
            Kind::Success
        } else {
            Kind::Info
        };
        notices.done(Topic::Lenses, kind, &title, note.join(" · "), true, None);
    }

    pub fn exported(&mut self, format: ExportFormat, result: &Exported, notices: &mut Notices) {
        self.exporting = false;
        if result.failed > 0 {
            let error = result.error.as_deref().unwrap_or_default();
            let what = counted(result.failed, "photo");
            notices.problem(&format!("{what} could not be exported: {error}"));
        }
        if result.done == 0 {
            return notices.dismiss(Topic::Export);
        }
        let title = format!(
            "{} exported as {}",
            counted(result.done, "photo"),
            format.name()
        );
        let note = result.folder.display().to_string();
        let kind = match result.failed {
            0 => Kind::Success,
            _ => Kind::Warning,
        };
        notices.done(Topic::Export, kind, &title, note, true, None);
    }

    pub fn removed(&mut self, result: &Removed, notices: &mut Notices) {
        self.removing = false;
        if let Some(error) = &result.error {
            notices.critical(&format!("Removing duplicates stopped: {error}"));
        }
        let moved = format!("{} moved to the {BIN}", counted(result.files, "file"));
        let mut notes = Vec::new();
        if result.files > 0 {
            notes.push(bytes(result.bytes));
        }
        if result.interrupted {
            notes.push("Removing duplicates was interrupted and does not go on".into());
        }
        if let Some(why) = result.skipped.first() {
            let stay = counted(result.skipped.len(), "file");
            notes.push(format!("not moved because of doubt: {stay}, first {why}"));
        }
        if result.files + result.skipped.len() == 0 && !result.interrupted {
            return notices.dismiss(Topic::Remove);
        }
        let kind = match result.error.is_some() || result.interrupted || !result.skipped.is_empty()
        {
            true => Kind::Warning,
            false => Kind::Success,
        };
        notices.done(Topic::Remove, kind, &moved, notes.join(" · "), true, None);
    }

    pub fn duplicates_found(&mut self, count: usize, possible: usize, notices: &mut Notices) {
        self.comparing = 0;
        let title = match count {
            0 => "No duplicates found".to_owned(),
            _ => format!("{} with duplicates", counted(count, "picture")),
        };
        let note = match possible {
            0 => String::new(),
            _ => format!(
                "{} may be the same picture. You decide with \"Possible duplicates\" in the settings",
                counted(possible, "pair")
            ),
        };
        let kind = if count > 0 { Kind::Success } else { Kind::Info };
        notices.done(Topic::Duplicates, kind, &title, note, true, None);
    }

    /// When the next update is due without news.
    pub fn due(&self) -> Option<f64> {
        let import = self.import.as_ref()?;
        import.idle_since.map(|since| since + SETTLE)
    }

    pub fn update(&mut self, now: f64, progress: &Progress, notices: &mut Notices) {
        notices.quiet.clone_from(&progress.background);
        self.update_import(now, progress, notices);
        let named = |rest: String| named(progress, rest);
        // Its parts are told as one job, also those between them.
        let consolidating = "Consolidating the library";
        let [left, all] = progress.bringing;
        let waits = left == 0 && progress.removing[0] == 0;
        if progress.consolidating && waits {
            self.bringing = true;
            let note = "looking for what to move".into();
            notices.working(Topic::Bring, consolidating, note, None);
        } else if left > 0 {
            self.bringing = true;
            let done = 1.0 - left as f32 / all.max(1) as f32;
            let note = if progress.planning {
                match progress.found {
                    0 => "looking through what you added".into(),
                    found => format!("{} found so far", counted(found, "photo")),
                }
            } else {
                named(format!("{} left", counted(left, "photo")))
            };
            let done = (!progress.planning).then_some(done);
            let title = match progress.consolidating {
                true => consolidating,
                false => "Adding to the library",
            };
            notices.working(Topic::Bring, title, note, done);
        } else if std::mem::take(&mut self.bringing) {
            notices.dismiss(Topic::Bring);
        }
        // One photo is made before there is anything to watch.
        let [left, all] = progress.converting;
        if left > 0 && all > 1 {
            self.converting = true;
            let done = (all - left) as f32 / all as f32;
            let note = format!("{} of {}", all - left, counted(all, "photo"));
            notices.working(Topic::Convert, "Making JPEG files", note, Some(done));
        } else if std::mem::take(&mut self.converting) {
            notices.dismiss(Topic::Convert);
        }
        let [left, all] = progress.exporting;
        if left > 0 {
            self.exporting = true;
            let done = 1.0 - left as f32 / all.max(1) as f32;
            let note = named(format!("{} left", counted(left, "photo")));
            notices.working(Topic::Export, "Exporting", note, Some(done));
        } else if std::mem::take(&mut self.exporting) {
            notices.dismiss(Topic::Export);
        }
        let [left, all] = progress.removing;
        if left > 0 {
            self.removing = true;
            let done = 1.0 - left as f32 / all.max(1) as f32;
            let note = named(format!("{} left", counted(left, "file")));
            let title = match progress.consolidating {
                true => "Consolidating: removing duplicates",
                false => "Removing duplicates",
            };
            notices.working(Topic::Remove, title, note, Some(done));
        } else if std::mem::take(&mut self.removing) {
            notices.dismiss(Topic::Remove);
        }
        if progress.comparing > 0 {
            self.comparing = self.comparing.max(progress.comparing);
            let left = progress.comparing;
            // The first number is only a sign that the search has started.
            let known = self.comparing > 1;
            let note = known.then(|| format!("{} left", counted(left, "photo")));
            let done = known.then(|| 1.0 - left as f32 / self.comparing as f32);
            let title = "Looking for duplicates";
            let note = note.unwrap_or_default();
            notices.working(Topic::Duplicates, title, note, done);
        } else if std::mem::take(&mut self.comparing) > 0 {
            notices.dismiss(Topic::Duplicates);
        }
        match progress.backing_up {
            true => notices.working(Topic::Backup, "Making a backup", String::new(), None),
            false => notices.dismiss(Topic::Backup),
        }
        match progress.lightroom {
            true => {
                let title = "Reading the Lightroom catalog";
                notices.working(Topic::Lightroom, title, String::new(), None);
            }
            false => notices.dismiss(Topic::Lightroom),
        }
        match progress.merging {
            0 => notices.dismiss(Topic::Merge),
            count => {
                let note = format!("{} left", counted(count, "picture"));
                notices.working(Topic::Merge, "Merging exposures", note, None);
            }
        }
        if self.checked {
            self.update_folders(notices);
        }
    }

    fn update_import(&mut self, now: f64, progress: &Progress, notices: &mut Notices) {
        let left = progress.files_left + progress.thumbs_left;
        let busy = left + progress.folders_scanning > 0;
        if busy && self.import.is_none() {
            self.import = Some(Import::new(false));
        }
        let Some(import) = &mut self.import else {
            return;
        };
        let started = *import.started.get_or_insert(now);
        if busy {
            import.idle_since = None;
        } else {
            let since = *import.idle_since.get_or_insert(now);
            if now - since >= SETTLE {
                self.finish_import(now, progress, notices);
                return;
            }
        }
        let thumbs = progress.thumbs_done.saturating_sub(self.thumbs_told);
        import.shown |= import.asked || (left > 0 && now - started >= NOTEWORTHY);
        if !import.shown {
            return;
        }
        let named = |rest: String| named(progress, rest);
        let inside = |id: Option<FolderId>| {
            let folder = self.folders.iter().find(|folder| Some(folder.id) == id);
            let name = folder.and_then(|folder| folder.path.file_name());
            name.map_or(String::new(), |name| {
                format!(" in “{}”", name.to_string_lossy())
            })
        };
        let (title, note, done) = if progress.files_left > 0 {
            let left = counted(progress.files_left, "file");
            let note = named(format!("{left} left{}", inside(progress.reading)));
            ("Importing: reading files", note, None)
        } else if progress.folders_scanning > 0 || !busy {
            let place = inside(progress.scanning);
            let note = match progress.found {
                0 => place.trim_start().to_owned(),
                found => format!("{found} found so far{place}"),
            };
            ("Importing: looking for photos", note, None)
        } else {
            let left = progress.thumbs_left;
            let done = thumbs as f32 / (thumbs + left) as f32;
            let note = named(format!("{left} left"));
            ("Importing: making thumbnails", note, Some(done))
        };
        // Keep the last text during short breaks.
        if busy || import.asked && thumbs == 0 {
            notices.working(Topic::Import, title, note, done);
        }
    }

    fn finish_import(&mut self, now: f64, progress: &Progress, notices: &mut Notices) {
        self.checked = true;
        let Some(import) = self.import.take() else {
            return;
        };
        let added = self.photos - self.photos_told.unwrap_or(self.photos);
        self.photos_told = self.photos_told.map(|_| self.photos);
        let thumbs = progress.thumbs_done > self.thumbs_told;
        self.thumbs_told = progress.thumbs_done;
        let lasted = now - import.started.unwrap_or(now);
        let title = if added > 0 {
            format!("{} added", counted(added, "photo"))
        } else if import.asked {
            "No new photos found".into()
        } else if import.shown && thumbs && (lasted >= LONG || progress.failed > 0) {
            // Not for the one photo that the user has just changed and looks at.
            "Thumbnails are ready".into()
        } else {
            return notices.dismiss(Topic::Import);
        };
        let note = match progress.failed {
            0 => String::new(),
            failed => format!("{} could not be read", counted(failed, "file")),
        };
        let mut about = AboutPhotos {
            failed: progress.unreadable.to_vec(),
            ..Default::default()
        };
        if let Some(photos) = &self.library {
            let new = photos.id.iter().zip(&photos.missing);
            let new = new.filter(|(id, missing)| **id > self.last_told && !**missing);
            about.done = new.map(|(id, _)| *id).collect();
            self.last_told = last_of(photos);
        }
        let important = import.asked || lasted >= LONG;
        let name = (!import.asked).then_some(IMPORTS);
        let kind = match added {
            _ if progress.failed > 0 => Kind::Warning,
            0 => Kind::Info,
            _ => Kind::Success,
        };
        notices.begin_news();
        notices.done(Topic::Import, kind, &title, note, important, name);
        notices.about(&about);
    }

    fn update_folders(&mut self, notices: &mut Notices) {
        let offline: HashSet<FolderId> = {
            let folders = self.folders.iter().filter(|folder| folder.offline);
            folders.map(|folder| folder.id).collect()
        };
        if offline == self.offline {
            return;
        }
        let new = offline.iter().any(|id| !self.offline.contains(id));
        let old = std::mem::replace(&mut self.offline, offline);
        let name = |ids: &HashSet<FolderId>| {
            let folder = self.folders.iter().find(|folder| ids.contains(&folder.id));
            let path = folder.map(|folder| &folder.path)?;
            let name = path.file_name().unwrap_or(path.as_os_str());
            Some(name.to_string_lossy().into_owned())
        };
        let photos_in = |ids: &HashSet<FolderId>| {
            let mut about = AboutPhotos::default();
            if let Some(photos) = &self.library {
                let rows = (0..photos.len()).filter(|row| ids.contains(&photos.folder[*row]));
                about.done = rows.map(|row| photos.id[row]).collect();
            }
            about
        };
        let back: HashSet<FolderId> = old.difference(&self.offline).copied().collect();
        // It can also have been removed from the library.
        if let Some(name) = name(&back) {
            let known = |id: &&FolderId| self.folders.iter().any(|folder| folder.id == **id);
            let title = match back.iter().filter(known).count() {
                1 => format!("“{name}” has returned"),
                count => format!("{count} folders have returned"),
            };
            let note = "Its photos can be opened again".to_owned();
            notices.begin_news();
            notices.done(
                Topic::Returned,
                Kind::Success,
                &title,
                note,
                true,
                Some(FOLDERS),
            );
            notices.about(&photos_in(&back));
        }
        // One drive can hold many folders, so they share a card.
        match self.offline.len() {
            0 => notices.close_topic(Topic::Folders),
            count if !notices.is_silenced(FOLDERS) => {
                let title = match name(&self.offline) {
                    Some(name) if count == 1 => format!("“{name}” is not connected"),
                    _ => format!("{count} folders are not connected"),
                };
                let note = "Their photos stay visible. If a folder was moved, find it again \
                            in the settings.";
                if new {
                    notices.tell_system(&title, note);
                    let names = [FOLDERS.to_owned()];
                    notices.begin_news();
                    notices.show(Topic::Folders, Kind::Critical, &title, note.into(), &names);
                    notices.about(&photos_in(&self.offline));
                }
            }
            _ => {}
        }
    }
}

/// Later photos have higher numbers.
fn last_of(photos: &Columns) -> PhotoId {
    photos.id.iter().copied().max().unwrap_or(PhotoId(0))
}

/// With the name of the file that is worked on before the rest.
fn named(progress: &Progress, rest: String) -> String {
    match &*progress.file {
        "" => rest,
        file => format!("{file}, {rest}"),
    }
}
