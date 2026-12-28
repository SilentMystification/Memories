//! Phones that connect as a media device, so they have no folders that we could read. What is
//! new on one is first copied into our own folder, and from there it goes the way of a memory
//! card (see [`crate::cameras`]). Nothing on the device is ever changed.

use crate::cameras::{Camera, Copied};
use memories_ingest::is_photo;
use memories_phone::{is_usable, Item, Phone, Phones};
use std::fs::{self, FileTimes, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

/// In our own folder.
const STAGE: &str = "phones";
const PREFIX: &str = "phone:";
/// Read at once.
const PART: usize = 1 << 20;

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

/// Copies what is new on the device whose place this is, so that it can be imported.
pub(crate) fn fetch(
    data: &Path,
    phones: &dyn Phones,
    folder: &Path,
    go_on: &dyn Fn() -> bool,
) -> Result<(), String> {
    let list = phones.list();
    let phone = list
        .iter()
        .find(|phone| folder.starts_with(stage(data, &phone.id)))
        .ok_or("the phone is not connected")?;
    let to = stage(data, &phone.id);
    // What an earlier try has left in our folder.
    match fs::remove_dir_all(&to) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.to_string()),
        _ => {}
    }
    let items = new_ones(data, &phone.id, phones.files(&phone.id, go_on)?);
    fs::create_dir_all(to.join("DCIM")).map_err(|error| error.to_string())?;
    let mut failed = None;
    phones.fetch(&phone.id, &items, &mut |item, contents| {
        if let Err(error) = keep(&to, item, contents) {
            failed = Some(format!("{}: {error}", item.path));
        }
        failed.is_none() && go_on()
    })?;
    failed.map_or(Ok(()), Err)
}

fn keep(to: &Path, item: &Item, contents: &mut dyn Read) -> io::Result<()> {
    let path = item
        .path
        .split('/')
        .fold(to.to_owned(), |path, part| path.join(part));
    fs::create_dir_all(path.parent().unwrap_or(to))?;
    // Never over another one with the same name.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    let mut part = vec![0; PART];
    let mut length = 0;
    let copied = loop {
        memories_scheduler::alive();
        match contents.read(&mut part) {
            Ok(0) => break Ok(()),
            Ok(count) => {
                length += count as u64;
                if let Err(error) = file.write_all(&part[..count]) {
                    break Err(error);
                }
            }
            Err(error) => break Err(error),
        }
    };
    let whole = copied.and_then(|()| match item.size == 0 || length == item.size {
        true => Ok(()),
        false => Err(io::Error::other("it did not arrive as a whole")),
    });
    if whole.is_ok() {
        // As on the device, so that it is known again.
        let time = UNIX_EPOCH + Duration::from_secs(item.modified.max(0) as u64);
        file.set_times(FileTimes::new().set_modified(time))?;
    } else {
        drop(file);
        // Made just now, by this.
        let _ = fs::remove_file(&path);
    }
    whole
}
