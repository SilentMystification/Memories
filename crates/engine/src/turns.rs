//! Whole files one after the other on disks with moving parts.
//!
//! Solid drives are several times as fast with many files at once. A hard disk has to move its
//! head between them, and then spends most of its time on that. So whoever reads or copies a
//! whole file in the background waits here for a turn, which only such disks have. What the
//! user waits for, such as a photo that is opened, never waits here.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Then a disk hangs, or copies something very large. The others go on without a turn.
const PATIENCE: Duration = Duration::from_secs(120);
/// A letter or a mount point can get another disk.
const KNOWN_FOR: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Gate {
    busy: Mutex<bool>,
    free: Condvar,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Gate {
    /// Whether it is free within this time.
    fn enter(&self, patience: Duration) -> bool {
        let begun = Instant::now();
        let mut busy = lock(&self.busy);
        while *busy {
            if begun.elapsed() >= patience {
                return false;
            }
            memories_scheduler::alive();
            let wait = self.free.wait_timeout(busy, Duration::from_secs(1));
            busy = wait.unwrap_or_else(PoisonError::into_inner).0;
        }
        *busy = true;
        true
    }
}

/// Until it is dropped, no other whole file is read from or written to these disks.
pub(crate) struct Turn(Vec<Arc<Gate>>);

impl Drop for Turn {
    fn drop(&mut self) {
        for gate in &self.0 {
            *lock(&gate.busy) = false;
            gate.free.notify_one();
        }
    }
}

/// Always in the same order, so that no two wait for each other.
fn enter(mut gates: Vec<(u64, Arc<Gate>)>, patience: Duration) -> Turn {
    gates.sort_by_key(|(disk, _)| *disk);
    gates.dedup_by_key(|(disk, _)| *disk);
    let gates = gates.into_iter().map(|(_, gate)| gate);
    Turn(gates.filter(|gate| gate.enter(patience)).collect())
}

/// Waits until these files may be read or written. They do not have to exist yet, only their
/// folders.
pub(crate) fn turn(files: &[&Path]) -> Turn {
    static GATES: LazyLock<Mutex<HashMap<u64, Arc<Gate>>>> = LazyLock::new(Default::default);
    let gate = |file: &&Path| {
        let disk = disk_with_moving_parts(file)?;
        Some((disk, lock(&GATES).entry(disk).or_default().clone()))
    };
    enter(files.iter().filter_map(gate).collect(), PATIENCE)
}

/// Whether this is on such a disk.
pub(crate) fn has_moving_parts(path: &Path) -> bool {
    disk_with_moving_parts(path).is_some()
}

/// A number for the disk, if it has such parts and says so.
fn disk_with_moving_parts(file: &Path) -> Option<u64> {
    type Known = HashMap<u64, (Instant, Option<u64>)>;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);
    let place = system::place(file)?;
    if let Some((at, disk)) = lock(&KNOWN).get(&place) {
        if at.elapsed() < KNOWN_FOR {
            return *disk;
        }
    }
    let disk = system::disk_with_moving_parts(place);
    lock(&KNOWN).insert(place, (Instant::now(), disk));
    disk
}

#[cfg(windows)]
mod system {
    use std::ffi::c_void;
    use std::fs::File;
    use std::mem::size_of;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::{Component, Path, Prefix};
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Ioctl::{
        PropertyStandardQuery, StorageDeviceSeekPenaltyProperty, DEVICE_SEEK_PENALTY_DESCRIPTOR,
        IOCTL_STORAGE_GET_DEVICE_NUMBER, IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_DEVICE_NUMBER,
        STORAGE_PROPERTY_QUERY,
    };
    use windows::Win32::System::IO::DeviceIoControl;

    /// The letter of the drive. Network drives with a name have none.
    pub fn place(file: &Path) -> Option<u64> {
        match file.components().next()? {
            Component::Prefix(prefix) => match prefix.kind() {
                Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                    Some(letter.to_ascii_uppercase().into())
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn ask<Q, A: Default>(drive: &File, code: u32, question: Option<&Q>) -> Option<A> {
        let mut answer = A::default();
        let mut length = 0;
        let asked = question.map(|question| (question as *const Q).cast::<c_void>());
        // SAFETY: both point to values of these sizes that live until it returns.
        unsafe {
            DeviceIoControl(
                HANDLE(drive.as_raw_handle()),
                code,
                asked,
                asked.map_or(0, |_| size_of::<Q>() as u32),
                Some((&raw mut answer).cast()),
                size_of::<A>() as u32,
                Some(&mut length),
                None,
            )
        }
        .ok()?;
        (length as usize >= size_of::<A>()).then_some(answer)
    }

    pub fn disk_with_moving_parts(letter: u64) -> Option<u64> {
        let name = format!(r"\\.\{}:", char::from(letter as u8));
        // Without any rights, which everybody may have. That does not wake it up.
        let drive = File::options().access_mode(0).open(name).ok()?;
        let question = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceSeekPenaltyProperty,
            QueryType: PropertyStandardQuery,
            ..Default::default()
        };
        let code = IOCTL_STORAGE_QUERY_PROPERTY;
        let found: DEVICE_SEEK_PENALTY_DESCRIPTOR = ask(&drive, code, Some(&question))?;
        if !found.IncursSeekPenalty {
            return None;
        }
        // Two parts of one disk have one head.
        let code = IOCTL_STORAGE_GET_DEVICE_NUMBER;
        let number = ask::<(), STORAGE_DEVICE_NUMBER>(&drive, code, None);
        Some(number.map_or(1000 + letter, |number| number.DeviceNumber.into()))
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
mod system {
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    /// The number of the device.
    pub fn place(file: &Path) -> Option<u64> {
        let info = fs::metadata(file).or_else(|_| fs::metadata(file.parent().unwrap_or(file)));
        Some(info.ok()?.dev())
    }

    pub fn disk_with_moving_parts(device: u64) -> Option<u64> {
        let (major, minor) = (libc::major(device), libc::minor(device));
        let part = fs::canonicalize(format!("/sys/dev/block/{major}:{minor}")).ok()?;
        // A part of a disk is in the folder of the disk.
        let mut disks = [Some(part.as_path()), part.parent()].into_iter().flatten();
        let disk = disks.find(|disk| disk.join("queue/rotational").exists())?;
        let turns = fs::read_to_string(disk.join("queue/rotational")).ok()?;
        let number = fs::read_to_string(disk.join("dev")).ok()?;
        let (major, minor) = number.trim().split_once(':')?;
        let number = major.parse::<u64>().ok()? << 32 | minor.parse::<u64>().ok()?;
        (turns.trim() == "1").then_some(number)
    }
}

/// Nearly all of these have none, and it takes much to ask.
#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
mod system {
    pub fn place(_: &std::path::Path) -> Option<u64> {
        None
    }

    pub fn disk_with_moving_parts(_: u64) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_file_at_a_time_on_each_disk() {
        let [a, b] = [(); 2].map(|()| Arc::new(Gate::default()));
        let none = Duration::ZERO;
        // From a disk to itself is one turn.
        let same = enter(vec![(1, a.clone()), (1, a.clone())], none);
        assert_eq!(same.0.len(), 1);
        let other = enter(vec![(2, b.clone()), (1, a.clone())], none);
        assert_eq!(
            other.0.len(),
            1,
            "the first one is busy, and nobody waits for ever"
        );
        drop(same);
        assert!(!b.enter(none));
        drop(other);
        assert_eq!(enter(vec![(2, b), (1, a)], none).0.len(), 2);
    }

    #[test]
    fn this_computer_answers() {
        // Whatever it says, it is the same for a file that does not exist yet.
        let dir = tempfile::tempdir().unwrap();
        let disk = disk_with_moving_parts(dir.path());
        assert_eq!(disk_with_moving_parts(&dir.path().join("new")), disk);
        println!("moving parts: {disk:?}");
    }
}
