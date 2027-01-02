//! Phones that connect as a media device, so they have no folders that we could read. What is
//! new on one is first copied into our own folder, and from there it goes the way of a memory
//! card (see [`crate::cameras`]). Nothing on the device is ever changed.

use crate::cameras::{Camera, Copied};
use memories_ingest::is_photo;
use memories_phone::{is_usable, Item, Phone, Phones};
use std::collections::HashMap;
use std::fs::{self, FileTimes, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// In our own folder.
const STAGE: &str = "phones";
const PREFIX: &str = "phone:";
/// Read at once.
const PART: usize = 1 << 20;
/// Copied from a device before they are imported. So a large phone needs little room, and an
/// import that is interrupted has lost little.
const BATCH_FILES: usize = 200;
const BATCH_BYTES: u64 = 1 << 30;
/// So many files that fail one after the other are not the fault of the files.
const MOST_FAILURES: usize = 5;
/// Name of the file that is being copied. An import leaves out what begins with a dot.
const ON_THE_WAY: &str = ".on-the-way.part";

/// Where the files of this device wait.
fn stage(data: &Path, id: &str) -> PathBuf {
    let name = blake3::hash(id.as_bytes()).to_hex();
    data.join(STAGE).join(&name[..24])
}

pub(crate) fn is_phone(camera: &Camera) -> bool {
    camera.id.starts_with(PREFIX)
}

pub(crate) fn camera(data: &Path, phone: &Phone) -> Camera {
    Camera {
        id: format!("{PREFIX}{}", phone.id),
        name: phone.name.clone(),
        folders: vec![stage(data, &phone.id).join("DCIM")],
    }
}

/// What a staged directory was on the phone: `phone:/Name of the phone/DCIM/...`. The catalog
/// gives such photos the name of the phone as their device name.
pub(crate) fn origin(data: &Path, list: &[Phone], folder: &Path) -> Option<PathBuf> {
    list.iter().find_map(|phone| {
        let inside = folder.strip_prefix(stage(data, &phone.id)).ok()?;
        let name = phone.name.replace(['/', '\\'], " ");
        let inside = inside.to_string_lossy().replace('\\', "/");
        Some(format!("{}{name}/{inside}", memories_catalog::FROM_PHONE).into())
    })
}

/// Whether this is a file that waits to be imported, which may be removed once it is.
pub(crate) fn is_staged(data: &Path, file: &Path) -> bool {
    file.starts_with(data.join(STAGE))
}

/// The same by its form, for those who do not know where the library is.
pub(crate) fn is_stage(folder: &Path) -> bool {
    let name = |path: Option<&Path>| Some(path?.file_name()?.to_str()?.to_owned());
    let device = folder.parent();
    name(Some(folder)).is_some_and(|name| name == "DCIM")
        && name(device).is_some_and(|n| n.len() == 24 && n.bytes().all(|b| b.is_ascii_hexdigit()))
        && name(device.and_then(Path::parent)).is_some_and(|name| name == STAGE)
}

fn nanos(item: &Item) -> i64 {
    item.modified.max(0).saturating_mul(1_000_000_000)
}

/// Photos and videos that were not copied before.
fn new_ones(data: &Path, id: &str, items: Vec<Item>) -> Vec<Item> {
    let copied = Copied::read(data, &format!("{PREFIX}{id}"));
    let usable = |item: &Item| {
        let name = item.path.rsplit('/').next().unwrap_or_default();
        item.path.starts_with("DCIM/") && item.path.split('/').all(is_usable) && is_photo(name)
    };
    let mut items: Vec<Item> = items.into_iter().filter(usable).collect();
    items.retain(|item| !copied.contains(&item.path, item.size, nanos(item)));
    items
}

/// How many are new, or `None` while the device shows nothing, such as a locked phone.
pub(crate) fn count_new(
    data: &Path,
    phones: &dyn Phones,
    camera: &Camera,
    go_on: &dyn Fn() -> bool,
) -> Option<usize> {
    let id = camera.id.strip_prefix(PREFIX)?;
    let items = phones.files(id, go_on);
    let items = items.inspect_err(|error| memories_log::warn!("a phone cannot be read: {error}"));
    let items = items.ok().filter(|items| !items.is_empty())?;
    Some(new_ones(data, id, items).len())
}

/// What one call of [`fetch`] has done.
#[derive(Debug, Default)]
pub(crate) struct Fetched {
    /// Files that are still to be copied by the next calls, or when the device is back.
    pub rest: usize,
    /// Files that the device did not give. The others were copied all the same.
    pub failed: usize,
    pub error: Option<String>,
    /// Nothing more comes from the device now, because of `error`.
    pub stopped: bool,
    /// The device is there. Otherwise what has arrived waits until it is back, because only
    /// then it can be noted as copied.
    pub connected: bool,
    /// It was taken away or locked, so the rest waits for it.
    pub gone: bool,
}

/// Whether the phone from which photos wait in this folder is there, and not locked.
pub(crate) fn is_ready(data: &Path, phones: &dyn Phones, folder: &Path) -> bool {
    let mut all = phones.list().into_iter();
    let phone = all.find(|phone| folder.starts_with(stage(data, &phone.id)));
    phone.is_some_and(|phone| phones.shows_photos(&phone.id))
}

/// What is still to be copied from the device with this place. Asking a phone for all of its
/// photos can take minutes, so it is done once for each import.
#[derive(Debug, Default)]
pub(crate) struct Listed(Mutex<Option<(PathBuf, Vec<Item>)>>);

impl Listed {
    fn lock(&self) -> MutexGuard<'_, Option<(PathBuf, Vec<Item>)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A photo, its RAW file and its short film have this in common.
fn shot(path: &str) -> String {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    format!("{folder}/{stem}").to_lowercase()
}

/// How many of these files, which are in the order of their shots, are copied next. Files of
/// one shot stay together, and there is at least one shot.
fn next_batch(items: &[Item]) -> usize {
    let (mut count, mut bytes) = (0, 0u64);
    for shot in items.chunk_by(|a, b| shot(&a.path) == shot(&b.path)) {
        bytes = shot.iter().fold(bytes, |sum, i| sum.saturating_add(i.size));
        if count > 0 && (count + shot.len() > BATCH_FILES || bytes > BATCH_BYTES) {
            break;
        }
        count += shot.len();
    }
    count
}

fn place(to: &Path, item: &Item) -> PathBuf {
    let parts = item.path.split('/');
    parts.fold(to.to_owned(), |path, part| path.join(part))
}

/// Removes from our own folder what is not one of these files, and what is another version
/// of one. A file that is not complete has another name.
fn tidy(to: &Path, items: &[Item]) -> io::Result<()> {
    let known: HashMap<PathBuf, &Item> = items.iter().map(|i| (place(to, i), i)).collect();
    let mut pending = vec![to.to_owned()];
    while let Some(folder) = pending.pop() {
        memories_scheduler::alive();
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            } else if !known
                .get(&entry.path())
                .is_some_and(|item| is_here(&entry.path(), item))
            {
                fs::remove_file(entry.path())?;
            }
        }
    }
    Ok(())
}

fn time_of(item: &Item) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(item.modified.max(0) as u64)
}

/// Whether it was copied before, by an import that was interrupted.
fn is_here(path: &Path, item: &Item) -> bool {
    path.metadata().is_ok_and(|info| {
        (item.size == 0 || info.len() == item.size) && info.modified().ok() == Some(time_of(item))
    })
}

/// Copies some of what is new on the device whose place this is, so that it can be imported.
/// To be called again as long as there is a rest. What is here already is not copied again.
pub(crate) fn fetch(
    data: &Path,
    phones: &dyn Phones,
    folder: &Path,
    listed: &Listed,
    go_on: &dyn Fn() -> bool,
) -> Fetched {
    let before = listed.lock().take().filter(|(of, _)| of == folder);
    let is_it = |phone: &Phone| folder.starts_with(stage(data, &phone.id));
    let find = || phones.list().into_iter().find(is_it);
    let mut out = Fetched::default();
    let Some(phone) = find() else {
        (out.stopped, out.error) = (true, Some("the phone is not connected".into()));
        out.gone = true;
        return out;
    };
    let id = &phone.id;
    let mut items = match before {
        Some((_, items)) => items,
        None => match phones.files(id, go_on) {
            // Locked, and not without photos. What has arrived stays until it can be compared.
            Ok(items) if items.is_empty() && !phones.shows_photos(id) => {
                (out.stopped, out.error) = (true, Some("the phone is locked".into()));
                out.gone = true;
                return out;
            }
            Ok(items) => {
                let mut items = new_ones(data, id, items);
                items.sort_by_cached_key(|item| shot(&item.path));
                items
            }
            Err(error) => {
                (out.stopped, out.error) = (true, Some(error));
                out.gone = go_on() && !phones.shows_photos(id);
                return out;
            }
        },
    };
    let to = stage(data, id);
    let ready = fs::create_dir_all(to.join("DCIM")).and_then(|()| tidy(&to, &items));
    if let Err(error) = ready {
        (out.stopped, out.error) = (true, Some(error.to_string()));
        return out;
    }
    let later = items.split_off(next_batch(&items));
    let batch = items.len();
    items.retain(|item| !is_here(&place(&to, item), item));
    let missing = items.len();
    let mut arrived = 0;
    // A connection that broke does not come back, even if the phone does. So the second time
    // is with a new one.
    for last in [false, true] {
        let (mut given, mut in_a_row) = (0, 0);
        let result = phones.fetch(id, &items, &mut |item, contents| {
            given += 1;
            match keep(&to, item, contents, go_on) {
                Ok(()) => {
                    arrived += 1;
                    in_a_row = 0;
                }
                Err(_) if !go_on() => return false,
                Err(error) => {
                    in_a_row += 1;
                    out.failed += 1;
                    let error = format!("{}: {error}", item.path);
                    out.error.get_or_insert(error);
                }
            }
            // Then it is not the file.
            in_a_row < MOST_FAILURES && go_on()
        });
        if !go_on() || result.is_ok() && in_a_row == 0 {
            break;
        }
        out.gone = !phones.shows_photos(id);
        if last && !out.gone {
            out.stopped = result.is_err() || in_a_row >= MOST_FAILURES;
            if let Err(error) = result {
                out.error = Some(error);
            }
            break;
        }
        // These are asked for again, so nothing is known about them yet.
        out.failed -= in_a_row;
        if out.failed == 0 {
            out.error = None;
        }
        if out.gone {
            break;
        }
        items.drain(..given - in_a_row);
    }
    out.connected = find().is_some();
    out.gone |= !out.connected && go_on();
    if out.gone {
        out.stopped = true;
        out.error.get_or_insert("the phone was taken away".into());
        // What has arrived is imported now only if it can be noted.
        let here = batch - missing + arrived;
        out.rest = batch + later.len() - if out.connected { here } else { 0 };
    }
    out.stopped |= !out.connected;
    if !out.stopped && !later.is_empty() && go_on() {
        out.rest = later.len();
        *listed.lock() = Some((folder.to_owned(), later));
    }
    out
}

/// It gets its name once it is complete.
fn keep(
    to: &Path,
    item: &Item,
    contents: &mut dyn Read,
    go_on: &dyn Fn() -> bool,
) -> io::Result<()> {
    let path = place(to, item);
    let folder = path.parent().unwrap_or(to);
    fs::create_dir_all(folder)?;
    let on_the_way = folder.join(ON_THE_WAY);
    let copied = copy(&on_the_way, item, contents, go_on);
    // Never over another one with the same name.
    let whole = copied.and_then(|()| match path.exists() {
        true => Err(io::ErrorKind::AlreadyExists.into()),
        false => fs::rename(&on_the_way, &path),
    });
    if whole.is_err() {
        // Made just now, by this.
        let _ = fs::remove_file(&on_the_way);
    }
    whole
}

fn copy(
    path: &Path,
    item: &Item,
    contents: &mut dyn Read,
    go_on: &dyn Fn() -> bool,
) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let mut part = vec![0; PART];
    let mut length = 0;
    loop {
        memories_scheduler::alive();
        if !go_on() {
            return Err(io::Error::other("it was stopped"));
        }
        let count = contents.read(&mut part)?;
        if count == 0 {
            break;
        }
        length += count as u64;
        file.write_all(&part[..count])?;
    }
    if item.size != 0 && length != item.size {
        return Err(io::Error::other("it did not arrive as a whole"));
    }
    // As on the device, so that it is known again.
    file.set_times(FileTimes::new().set_modified(time_of(item)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

    /// Gives files of three bytes.
    struct Pretend {
        items: Vec<Item>,
        broken: Vec<usize>,
        /// It is unplugged after so many files.
        lasts: usize,
        given: AtomicUsize,
        listed: AtomicUsize,
        gone: AtomicBool,
        locked: AtomicBool,
        /// The cable is loose: once, all files fail from this one on, until it is opened again.
        loose: AtomicUsize,
    }

    impl Pretend {
        fn new(names: &[String]) -> Self {
            let item = |name: &String| Item {
                object: name.clone(),
                path: format!("DCIM/1/{name}"),
                size: 3,
                modified: 1_700_000_000,
            };
            Self {
                items: names.iter().map(item).collect(),
                broken: Vec::new(),
                lasts: usize::MAX,
                given: AtomicUsize::new(0),
                listed: AtomicUsize::new(0),
                gone: AtomicBool::new(false),
                locked: AtomicBool::new(false),
                loose: AtomicUsize::new(usize::MAX),
            }
        }

        fn many(count: usize) -> Self {
            Self::new(
                &(0..count)
                    .map(|i| format!("{i:04}.jpg"))
                    .collect::<Vec<_>>(),
            )
        }
    }

    impl Phones for Pretend {
        fn list(&self) -> Vec<Phone> {
            let phone = Phone {
                id: "usb#1".into(),
                name: "One".into(),
            };
            let there = !self.gone.load(SeqCst);
            there.then_some(phone).into_iter().collect()
        }

        fn shows_photos(&self, _: &str) -> bool {
            !self.gone.load(SeqCst) && !self.locked.load(SeqCst)
        }

        fn files(&self, _: &str, _: &dyn Fn() -> bool) -> Result<Vec<Item>, String> {
            if self.locked.load(SeqCst) {
                return Ok(Vec::new());
            }
            self.listed.fetch_add(1, SeqCst);
            Ok(self.items.clone())
        }

        fn fetch(
            &self,
            _: &str,
            items: &[Item],
            take: &mut dyn FnMut(&Item, &mut dyn Read) -> bool,
        ) -> Result<(), String> {
            let mut broke = false;
            for item in items {
                broke |= self.given.load(SeqCst) == self.loose.load(SeqCst);
                if broke {
                    self.loose.store(usize::MAX, SeqCst);
                    if !take(item, &mut &b""[..]) {
                        break;
                    }
                    continue;
                }
                if self.given.load(SeqCst) == self.lasts {
                    self.gone.store(true, SeqCst);
                    return Err("it was unplugged".into());
                }
                self.given.fetch_add(1, SeqCst);
                let index = self.items.iter().position(|i| i == item).unwrap();
                // One that is broken ends too early.
                let mut contents = if self.broken.contains(&index) {
                    &b"ab"[..]
                } else {
                    b"abc"
                };
                if !take(item, &mut contents) {
                    break;
                }
            }
            Ok(())
        }
    }

    fn folder(data: &Path) -> PathBuf {
        stage(data, "usb#1").join("DCIM")
    }

    fn staged(data: &Path) -> usize {
        let files = fs::read_dir(folder(data).join("1"));
        files.map_or(0, |files| files.count())
    }

    #[test]
    fn a_large_phone_comes_in_batches_and_is_listed_once() {
        let dir = tempfile::tempdir().unwrap();
        let (data, listed) = (dir.path(), Listed::default());
        let phone = Pretend::many(2 * BATCH_FILES + 5);
        for (rest, here) in [(BATCH_FILES + 5, BATCH_FILES), (5, BATCH_FILES), (0, 5)] {
            let done = fetch(data, &phone, &folder(data), &listed, &|| true);
            assert_eq!((done.rest, done.failed, done.stopped), (rest, 0, false));
            assert_eq!(staged(data), here, "those before are imported by now");
        }
        assert_eq!(phone.listed.load(SeqCst), 1);
        assert_eq!(phone.given.load(SeqCst), 2 * BATCH_FILES + 5);
    }

    #[test]
    fn what_has_arrived_is_not_copied_again() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let phone = Pretend::many(10);
        // The program ends in the middle.
        let asked = Cell::new(0);
        let go_on = || {
            asked.set(asked.get() + 1);
            asked.get() < 14
        };
        let done = fetch(data, &phone, &folder(data), &Listed::default(), &go_on);
        assert_eq!((done.rest, done.failed), (0, 0));
        let before = staged(data);
        assert!(before > 0 && before < 10, "{before}");
        // One was only half there, and one is of no use any more.
        let place = folder(data).join("1");
        fs::write(place.join(ON_THE_WAY), "a").unwrap();
        fs::write(place.join("old.jpg"), "abc").unwrap();
        phone.given.store(0, SeqCst);
        let done = fetch(data, &phone, &folder(data), &Listed::default(), &|| true);
        assert!(done.error.is_none() && done.connected);
        assert_eq!(phone.given.load(SeqCst), 10 - before);
        assert_eq!(staged(data), 10);
        assert!(!place.join("old.jpg").exists());
    }

    #[test]
    fn a_broken_photo_does_not_stop_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let mut phone = Pretend::many(12);
        phone.broken = vec![0, 5, 6];
        let done = fetch(data, &phone, &folder(data), &Listed::default(), &|| true);
        assert_eq!((done.failed, done.stopped, staged(data)), (3, false, 9));
        assert!(done.error.unwrap().contains("0000.jpg"));
        // But if nothing arrives any more, it ends.
        phone.broken = (0..12).collect();
        phone.given.store(0, SeqCst);
        fs::remove_dir_all(folder(data)).unwrap();
        let done = fetch(data, &phone, &folder(data), &Listed::default(), &|| true);
        assert!(done.stopped && phone.given.load(SeqCst) == 2 * MOST_FAILURES);
        assert_eq!(done.failed, MOST_FAILURES, "each counts once");
    }

    #[test]
    fn what_came_before_it_was_unplugged_waits_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let mut phone = Pretend::many(10);
        phone.lasts = 4;
        let done = fetch(data, &phone, &folder(data), &Listed::default(), &|| true);
        assert!(done.stopped && !done.connected && done.error.is_some());
        assert_eq!(staged(data), 4);
        // Still away.
        let done = fetch(data, &phone, &folder(data), &Listed::default(), &|| true);
        assert!(done.stopped && !done.connected && staged(data) == 4);
        phone.lasts = usize::MAX;
        phone.gone.store(false, SeqCst);
        let done = fetch(data, &phone, &folder(data), &Listed::default(), &|| true);
        assert!(!done.stopped && staged(data) == 10);
        assert_eq!(phone.given.load(SeqCst), 10);
    }

    #[test]
    fn a_loose_cable_and_a_lock_are_not_broken_photos() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let phone = Pretend::many(20);
        let get = || fetch(data, &phone, &folder(data), &Listed::default(), &|| true);
        for loose in [17, 4] {
            // Near the end, so that fewer fail than stop it, and in the middle.
            phone.loose.store(loose, SeqCst);
            phone.given.store(0, SeqCst);
            let done = get();
            assert_eq!((done.failed, done.stopped, staged(data)), (0, false, 20));
            assert_eq!(phone.given.load(SeqCst), 20);
            fs::remove_dir_all(folder(data)).unwrap();
        }
        phone.given.store(0, SeqCst);
        get();
        phone.locked.store(true, SeqCst);
        let done = get();
        assert!(done.gone && done.failed == 0);
        assert_eq!(staged(data), 20, "what has arrived stays");
        assert!(!is_ready(data, &phone, &folder(data)) && is_stage(&folder(data)));
        phone.locked.store(false, SeqCst);
        assert!(is_ready(data, &phone, &folder(data)) && !get().gone);
        assert_eq!(phone.given.load(SeqCst), 20);
    }

    #[test]
    fn files_of_one_shot_stay_together() {
        let mut names: Vec<String> = (0..BATCH_FILES - 1)
            .map(|i| format!("{i:04}.jpg"))
            .collect();
        names.extend(["9000.heic".into(), "9000.mov".into(), "9001.jpg".into()]);
        let mut items = Pretend::new(&names).items;
        assert_eq!(next_batch(&items), BATCH_FILES - 1);
        assert_eq!(next_batch(&items[1..]), BATCH_FILES);
        // One that is very large comes alone.
        items[0].size = 2 * BATCH_BYTES;
        assert_eq!(next_batch(&items), 1);
        assert_eq!(next_batch(&[]), 0);
    }
}
