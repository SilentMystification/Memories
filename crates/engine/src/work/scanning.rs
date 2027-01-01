//! Finding the files of folders, and reading what is in them.

use std::io::ErrorKind;

use super::*;

impl Context {
    pub(super) fn scan(
        &self,
        folder: FolderId,
        chosen: ([bool; 2], Batch),
        cancelled: &dyn Fn() -> bool,
    ) {
        let result = self.try_scan(folder, chosen, cancelled);
        let files = match result {
            Ok(found) => found,
            // The folder was removed while its scan was waiting.
            Err(Error::NotFound) => Default::default(),
            Err(error) => {
                self.out.fault(error);
                Default::default()
            }
        };
        self.done(Command::Scanned { folder, files });
    }

    /// `chosen` if the user has just said that this is the folder. `documents` if PDF files
    /// belong to the photos.
    pub(super) fn try_scan(
        &self,
        folder: FolderId,
        ([chosen, documents], batch): ([bool; 2], Batch),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<FoundFile>, Error> {
        let snapshot = self.catalog.snapshot();
        let mut entry = snapshot.folder(folder).ok_or(Error::NotFound)?.clone();
        let known = self.catalog.files(folder)?;
        let pages: HashSet<&str> = known.iter().map(|file| &file.path[..]).collect();
        let album = self.album.as_ref().filter(|a| a.root() == entry.path);
        let listed = album.map(|album| album.list().unwrap_or_default());
        let look = |entry: &Folder| {
            let mut found = match &entry.only {
                Some(names) => scan_files(&entry.path, names, cancelled),
                None => scan_counting(&entry.path, cancelled, &|count| {
                    self.found.fetch_add(count, Relaxed);
                }),
            };
            // Without the setting, those that are in the library stay there.
            let (ours, others): (Vec<_>, Vec<_>) = std::mem::take(&mut found.documents)
                .into_iter()
                .partition(|file| documents || pages.contains(&file.path[..]));
            if !others.is_empty() && entry.only.is_none() {
                found.ignored.insert("PDF".into(), others.len());
            }
            if !ours.is_empty() {
                found.files.extend(ours);
                found.files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
            }
            found
        };
        // At once, because looking through a large drive takes minutes, and its photos can be
        // opened during all of that.
        if entry.offline && album.is_none() {
            let mut there = drives::has_any(&entry.path, &known);
            if let (false, Place::Moved(path)) = (there, locate(&(self.volumes)(), &entry)) {
                there = drives::has_any(&path, &known) && self.follow(&mut entry, &path)?;
            }
            if there {
                self.catalog.set_folder_offline(folder, false).wait()?;
                entry.offline = false;
                self.done(Command::FolderBack);
            }
        }
        let mut found = match &listed {
            Some(photos) => album_scan(photos),
            None => look(&entry),
        };
        if cancelled() {
            return Ok(Default::default());
        }
        let volumes = match album {
            Some(_) => Vec::new(),
            None => (self.volumes)(),
        };
        // The path counts for as long as it leads to photos of this folder. Only
        // then the disk is looked for.
        let lost = album.is_none() && !shares_a_file(&found, &known);
        if lost && !(chosen && entry.path.is_dir()) {
            let place = locate(&volumes, &entry);
            let moved = match &place {
                Place::Moved(path) => self.follow(&mut entry, path)?,
                _ => false,
            };
            if moved {
                found = look(&entry);
                if cancelled() {
                    return Ok(Default::default());
                }
            } else if place != Place::Same {
                // Another stick can have the same letter and the same folders.
                found = Scan {
                    unreadable: vec![String::new()],
                    ..Default::default()
                };
            }
        }
        // The drive can leave while it is looked through. What was not reached by then is not
        // deleted.
        if album.is_none() && !found.files.is_empty() && !drives::are_there(&entry.path, &found) {
            found = Scan {
                unreadable: vec![String::new()],
                ..Default::default()
            };
        }
        let attached = self.catalog.raw_files(folder)?;
        let ignored = found.ignored.clone();
        let vanished = found.vanished;
        let changes = compare(found, &known, &attached);
        if !changes.offline {
            self.done(Command::Ignored(folder, ignored));
            // One that is away is looked for in any case.
            if vanished {
                self.done(Command::LookAgainAt(folder));
            }
        }
        if changes.offline != entry.offline {
            self.catalog
                .set_folder_offline(folder, changes.offline)
                .wait()?;
        }
        if !changes.gone.is_empty() {
            self.catalog
                .set_missing(folder, changes.gone, true)
                .wait()?;
        }
        if !changes.returned.is_empty() {
            let returned = changes.returned;
            self.catalog.set_missing(folder, returned, false).wait()?;
        }
        if let Some(photos) = listed {
            self.put_album(folder, &photos, &changes.updated, batch)?;
            return Ok(Default::default());
        }
        if !changes.offline {
            let volume = volume_of(&volumes, &entry.path);
            if volume.is_some() && volume != entry.volume {
                self.catalog.set_folder_volume(folder, volume).wait()?;
            }
            let mut watcher = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(watcher) = watcher.as_mut() {
                // Watching is a convenience; some network drives do not support it.
                let mode = match entry.only {
                    Some(_) => RecursiveMode::NonRecursive,
                    None => RecursiveMode::Recursive,
                };
                let _ = watcher.watch(&entry.path, mode);
            }
        }
        Ok(changes.updated)
    }

    /// Photos below a folder that may have the same contents as this shot.
    pub(super) fn in_library(
        &self,
        shot: &Shot,
        into: &Path,
        snapshot: &Snapshot,
        recent: &HashMap<u64, Vec<PhotoId>>,
    ) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let into = real_path(into);
        let inside = |path: &Path| real_path(path).starts_with(&into);
        for file in shot.photo_files() {
            let Ok(info) = file.metadata() else { continue };
            let known = self.catalog.same_size(info.len()).unwrap_or_default();
            let places = known.into_iter().filter_map(|known| {
                let folder = snapshot.folder(known.folder).filter(|f| !f.offline)?;
                let path = folder.path.join(&known.path);
                Some((path, known.hash))
            });
            let places: Vec<(PathBuf, ContentHash)> = places.collect();
            if !places.is_empty() {
                // Some cameras write files that all have one size, so comparing with
                // each of them would take too long.
                let hash = hash_file(file);
                let same = places
                    .into_iter()
                    .filter(|(_, other)| Some(other) == hash.as_ref());
                out.extend(same.map(|(path, _)| path).filter(|path| inside(path)));
            }
            // Their hashes are not known yet. A few of one size are likely.
            let recent = recent.get(&info.len()).into_iter().flatten().take(64);
            let recent = recent.filter_map(|photo| self.catalog.photo_path(*photo).ok());
            out.extend(recent.filter(|path| inside(path)));
        }
        out
    }

    /// Continues with a folder where its disk is now, unless that place belongs to
    /// another folder.
    pub(super) fn follow(&self, entry: &mut Folder, path: &Path) -> Result<bool, Error> {
        let follow = self.catalog.follow_volume(entry.id, path.to_owned());
        if !follow.wait()? {
            return Ok(false);
        }
        let old = std::mem::replace(&mut entry.path, path.to_owned());
        let mut watcher = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(watcher) = watcher.as_mut() {
            // Fails if it was never watched.
            let _ = watcher.unwatch(&old);
        }
        drop(watcher);
        self.done(Command::FolderMoved(old, path.to_owned()));
        Ok(true)
    }

    /// The folder of a photo, where it was, whether it is still there, and the new places of all
    /// missing folders that were found.
    pub(super) fn find_folders(
        &self,
        photo: PhotoId,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Searched> {
        let snapshot = self.catalog.snapshot();
        let row = snapshot.photos.position(photo)?;
        let own = snapshot.folder(snapshot.photos.folder[row])?;
        let volumes = (self.volumes)();
        let files = |folder: &Folder| self.catalog.files(folder.id).unwrap_or_default();
        let is_there = |folder: &Folder| {
            let moved = matches!(locate(&volumes, folder), Place::Moved(_));
            moved || folder.path.is_dir() && drives::has_files(&folder.path, &files(folder))
        };
        let mut out = Searched {
            folder: own.id,
            path: own.path.clone(),
            back: is_there(own),
            moved: Vec::new(),
        };
        let mut taken: HashSet<PathBuf> = snapshot.folders.iter().map(|f| f.path.clone()).collect();
        // The one that was asked for comes first, because the search can be stopped.
        let mut away: Vec<&Folder> = snapshot.folders.iter().filter(|f| f.offline).collect();
        away.sort_by_key(|folder| folder.id != own.id);
        for folder in away {
            if cancelled()
                || folder.id != own.id && is_there(folder)
                || folder.id == own.id && out.back
            {
                continue;
            }
            let found = drives::find(folder, &files(folder), &volumes, &taken, cancelled);
            if let Some(place) = found {
                taken.insert(place.clone());
                out.moved.push((folder.id, place));
            }
        }
        Some(out)
    }

    /// The list says all there is to know, so no file has to be read.
    pub(super) fn put_album(
        &self,
        folder: FolderId,
        photos: &[AlbumPhoto],
        updated: &[FoundFile],
        batch: Batch,
    ) -> Result<(), Error> {
        let known: HashMap<&str, &AlbumPhoto> = photos
            .iter()
            .map(|photo| (photo.id.as_str(), photo))
            .collect();
        for chunk in updated.chunks(1000) {
            let new = chunk.iter().filter_map(|file| {
                let photo = known.get(file.path.as_str())?;
                Some(NewPhoto {
                    serial: None,
                    path: file.path.clone(),
                    raw: None,
                    file_size: file.file_size,
                    modified: file.modified,
                    taken: photo.taken,
                    device: None,
                    location: photo.location,
                    shot: Default::default(),
                    lens: None,
                    caption: None,
                    width: photo.width,
                    height: photo.height,
                    duration: 0,
                })
            });
            self.catalog
                .import_photos(folder, new.collect(), batch)
                .wait()?;
        }
        Ok(())
    }

    /// Returns how many files could not be read.
    pub(super) fn metadata(
        &self,
        folder: FolderId,
        files: &[FoundFile],
        batch: Batch,
        cancelled: &dyn Fn() -> bool,
    ) -> usize {
        let snapshot = self.catalog.snapshot();
        let Some(root) = snapshot.folder(folder).map(|f| f.path.clone()) else {
            return 0;
        };
        let mut photos = Vec::with_capacity(files.len());
        let mut unreadable = Vec::new();
        let vanished = std::cell::Cell::new(0);
        let mut moved = 0;
        // Identical files must not all claim the same photo.
        let mut claimed = HashSet::new();
        let mut pending: Vec<&FoundFile> = files.iter().collect();
        while !pending.is_empty() {
            let mut links = Vec::new();
            for file in std::mem::take(&mut pending) {
                if cancelled() {
                    return 0;
                }
                self.begins(Path::new(&file.path));
                if file.is_raw && self.attach_raw(&snapshot, folder, &root, file) {
                    // A photo has got its RAW file back.
                    moved += 1;
                    continue;
                }
                let looking = scope("metadata: known already?");
                let known = self.recognize(&snapshot, folder, &root, file, &claimed);
                drop(looking);
                if let Some(known) = known {
                    claimed.insert(known.id);
                    links.push((file, known));
                    continue;
                }
                let _scope = scope("metadata: read a file");
                let whole = root.join(&file.path);
                let inside = self.journal.enter("details", &whole);
                let read = || match read_metadata(inside.as_ref().map(|_| &whole)?) {
                    Ok(metadata) => Some(metadata),
                    Err(error) => {
                        // Not only that its contents are of no use.
                        let gone = error.kind() == ErrorKind::NotFound;
                        vanished.set(vanished.get() + gone as usize);
                        None
                    }
                };
                match guarded(read) {
                    Some(metadata) => photos.push(new_photo(file, metadata)),
                    None => {
                        warn!("not a readable photo: {}", root.join(&file.path).display());
                        unreadable.push(file.path.as_str());
                    }
                }
            }
            let found = links.len();
            // Another job may have been faster. Those files get another look, in
            // which the photos claimed so far no longer count.
            pending = self.relink(folder, links);
            moved += found - pending.len();
        }
        let failed = files.len() - photos.len() - moved - vanished.get();
        self.broken_since(folder, &unreadable);
        // If its drive has left, they are found again when it returns.
        if vanished.get() > 0 || unreadable.iter().any(|path| !root.join(path).exists()) {
            self.done(Command::LookAgainAt(folder));
        }
        match self.catalog.import_photos(folder, photos, batch).wait() {
            Ok(ids) => self.done(Command::Renewed(ids)),
            Err(error) => self.out.fault(error),
        }
        failed
    }

    /// Files whose headers cannot be read never become photos, but some may have
    /// been good before.
    pub(super) fn broken_since(&self, folder: FolderId, paths: &[&str]) {
        if paths.is_empty() {
            return;
        }
        let known = self.catalog.files(folder).unwrap_or_default();
        let broken = known.iter().filter(|f| paths.contains(&f.path.as_str()));
        // It may only have been locked for a moment. Then it is good.
        let broken: Vec<PhotoId> = broken.map(|file| file.id).collect();
        if self.check(&broken, &|| false) {
            self.done(Command::DamageFound);
        }
    }

    /// Recognizes the RAW file of a photo that was moved away from it. Returns
    /// false if this is not one.
    pub(super) fn attach_raw(
        &self,
        snapshot: &Snapshot,
        folder: FolderId,
        root: &Path,
        file: &FoundFile,
    ) -> bool {
        let mut candidates = self
            .catalog
            .same_raw_size(file.file_size)
            .unwrap_or_default();
        candidates.retain(|known| {
            let old = snapshot
                .folder(known.folder)
                .map(|f| f.path.join(&known.path));
            !old.is_some_and(|old| matches!(old.try_exists(), Ok(true)))
        });
        if candidates.is_empty() {
            return false;
        }
        let Some(bytes) = read_once(&root.join(&file.path)) else {
            return false;
        };
        let hash = content_hash(&bytes);
        let raw = RawFile {
            path: file.path.clone(),
            file_size: file.file_size,
            modified: file.modified,
        };
        let same = candidates.iter().filter(|known| known.hash == hash);
        let found: Vec<_> = same
            .map(|known| (known.id, hash, folder, raw.clone()))
            .collect();
        let attached = self.catalog.attach_raw(found).wait().unwrap_or_default();
        attached.contains(&true)
    }

    /// Returns the last photo it worked on, or `None` if there are no more.
    pub(super) fn hash_raw_files(
        &self,
        after: PhotoId,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<PhotoId> {
        const BATCH: u32 = 8;
        let files = self.catalog.unhashed_raw_files(after, BATCH).ok()?;
        let last = files.last()?.0;
        for (photo, path, raw) in files {
            if cancelled() {
                return None;
            }
            // One that cannot be read is skipped until the next scan.
            if let Some(bytes) = read_once(&path) {
                let hash = content_hash(&bytes);
                self.catalog.set_raw_hash(photo, raw, hash).wait().ok()?;
            }
        }
        Some(last)
    }

    /// Asks files when they were made. Returns the last photo it looked at, or `None` if
    /// there are no more.
    pub(super) fn find_created(
        &self,
        after: PhotoId,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<PhotoId> {
        const BATCH: u32 = 512;
        let photos = self.catalog.uncreated(after, BATCH).ok()?;
        let last = photos.last()?.0;
        let mut found = Vec::new();
        for (photo, path) in photos {
            if cancelled() {
                break;
            }
            memories_scheduler::alive();
            // One that cannot be read now is asked again after the next scan.
            let Ok(info) = std::fs::metadata(&path) else {
                continue;
            };
            let at = info.created().ok();
            let at = at.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
            found.push((photo, at.map(|at| at.as_secs() as i64)));
        }
        self.catalog.set_created(found).wait().ok()?;
        (!cancelled()).then_some(last)
    }

    /// For photos that were imported before locations were read. Returns the last one
    /// it looked at, or `None` if there are no more.
    pub(super) fn find_locations(
        &self,
        after: PhotoId,
        found: &mut bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<PhotoId> {
        const BATCH: u32 = 64;
        let photos = self.catalog.unlocated(after, BATCH).ok()?;
        let last = photos.last()?.photo;
        let mut known = Vec::new();
        for photo in photos {
            if cancelled() {
                break;
            }
            let (location, size, shot, lens, caption) =
                if album::find(&self.album, &photo.path).is_some() {
                    (None, None, Default::default(), None, None)
                } else {
                    // One that cannot be read now is tried again after the next scan.
                    let read = || {
                        let _inside = self.journal.enter("details", &photo.path)?;
                        memories_ingest::read_metadata(&photo.path).ok()
                    };
                    let Some(metadata) = guarded(read) else {
                        continue;
                    };
                    let size = Some((metadata.width, metadata.height));
                    let Metadata {
                        location,
                        shot,
                        lens,
                        caption,
                        ..
                    } = metadata;
                    (location, size, shot, lens, caption)
                };
            *found = true;
            known.push(Located {
                photo: photo.photo,
                source_key: photo.source_key,
                location,
                size,
                shot,
                lens,
                caption,
            });
        }
        self.catalog.set_located(known).wait().ok()?;
        (!cancelled()).then_some(last)
    }

    /// The photo whose file this is, if it was moved, renamed or only touched.
    /// Reads the file only if a photo of the same size is a candidate.
    pub(super) fn recognize(
        &self,
        snapshot: &Snapshot,
        folder: FolderId,
        root: &Path,
        file: &FoundFile,
        claimed: &HashSet<PhotoId>,
    ) -> Option<Known> {
        let mut candidates = self.catalog.same_size(file.file_size).ok()?;
        candidates.retain(|known| {
            if claimed.contains(&known.id) {
                return false;
            }
            if (known.folder, &known.path) == (folder, &file.path) {
                return true;
            }
            // A photo that can still be reached was copied, not moved.
            let old = snapshot
                .folder(known.folder)
                .map(|f| f.path.join(&known.path));
            old.is_some_and(|old| !matches!(old.try_exists(), Ok(true)))
        });
        if candidates.is_empty() {
            return None;
        }
        let hash = hash_file(&root.join(&file.path))?;
        candidates.into_iter().find(|known| known.hash == hash)
    }

    /// A file that moves is recognized by its contents, so they have to be known before. A
    /// folder can be moved right after it was added.
    pub(super) fn note_contents(&self, shot: &Shot, snapshot: &Snapshot) {
        for file in shot.all_photo_files() {
            for folder in snapshot.folders.iter() {
                let Ok(path) = file.strip_prefix(&folder.path) else {
                    continue;
                };
                let names: Vec<&str> = path.iter().filter_map(|name| name.to_str()).collect();
                let known = self.catalog.unhashed_at(folder.id, &names.join("/"));
                let Ok(Some((photo, size, modified))) = known else {
                    continue;
                };
                let same = std::fs::metadata(file).is_ok_and(|info| {
                    info.len() == size && memories_ingest::modified(&info) == modified
                });
                if let Some(hash) = same.then(|| hash_file(file)).flatten() {
                    let key = memories_catalog::source_key(size, modified);
                    let _ = self.catalog.set_hashes(vec![(photo, key, hash)]).wait();
                }
            }
        }
    }

    /// Returns the files that did not get the photo they were recognized as.
    pub(super) fn relink<'a>(
        &self,
        folder: FolderId,
        moved: Vec<(&'a FoundFile, Known)>,
    ) -> Vec<&'a FoundFile> {
        if moved.is_empty() {
            return Vec::new();
        }
        let links = moved.iter().map(|(file, known)| Relink {
            known: known.clone(),
            folder,
            path: file.path.clone(),
            raw: file.raw.clone(),
            modified: file.modified,
        });
        let done = match self.catalog.relink(links.collect()).wait() {
            Ok(done) => done,
            Err(error) => {
                self.out.fault(error);
                vec![false; moved.len()]
            }
        };
        let linked = moved.iter().zip(&done).filter(|(_, done)| **done);
        let linked = linked.map(|((_, known), _)| known.id).collect();
        self.done(Command::Renewed(linked));
        let pairs = moved.into_iter().zip(done);
        pairs
            .filter(|(_, done)| !done)
            .map(|((file, _), _)| file)
            .collect()
    }
}
