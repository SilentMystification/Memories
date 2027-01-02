//! Photos on phones and cameras that connect as a media device (MTP or PTP), and so have no
//! drive letter. Only Windows so far. The device is only read: nothing on it is ever changed.

use std::io::Read;
use std::sync::Arc;

#[cfg(windows)]
mod windows_portable;

/// A connected device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phone {
    /// Of the system, the same each time it is connected.
    pub id: String,
    /// As the system shows it, such as "Andrew's iPhone".
    pub name: String,
}

/// A photo or video on a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// What the device calls it.
    pub object: String,
    /// Where it is, such as `DCIM/100APPLE/IMG_0001.HEIC`, with `/` between folders. It
    /// begins with `DCIM/`, and no part of it is empty, `.` or `..`.
    pub path: String,
    pub size: u64,
    /// Seconds since 1970 in the time of the device, or 0.
    pub modified: i64,
}

/// Where devices come from. Calls may take seconds, so not for the UI thread.
pub trait Phones: Send + Sync {
    fn list(&self) -> Vec<Phone>;

    /// Whether the device is there and lets us see its photos. A locked phone does not. Much
    /// quicker than `files`.
    fn shows_photos(&self, id: &str) -> bool;

    /// The photos and videos of one device. Empty while a phone is locked. `go_on` is asked
    /// in between and stops the search. Fails if the device leaves meanwhile: a part of them
    /// is never given as all.
    fn files(&self, id: &str, go_on: &dyn Fn() -> bool) -> Result<Vec<Item>, String>;

    /// Hands the contents of each of them to `take`, until it returns `false`. Reading one that
    /// the device does not give fails, and the others follow.
    fn fetch(
        &self,
        id: &str,
        items: &[Item],
        take: &mut dyn FnMut(&Item, &mut dyn Read) -> bool,
    ) -> Result<(), String>;
}

struct NoPhones;

impl Phones for NoPhones {
    fn list(&self) -> Vec<Phone> {
        Vec::new()
    }

    fn shows_photos(&self, _: &str) -> bool {
        false
    }

    fn files(&self, _: &str, _: &dyn Fn() -> bool) -> Result<Vec<Item>, String> {
        Ok(Vec::new())
    }

    fn fetch(
        &self,
        _: &str,
        _: &[Item],
        _: &mut dyn FnMut(&Item, &mut dyn Read) -> bool,
    ) -> Result<(), String> {
        Ok(())
    }
}

/// No devices, for tests and for other uses without them.
pub fn none() -> Arc<dyn Phones> {
    Arc::new(NoPhones)
}

/// Those of this computer.
pub fn of_this_computer() -> Arc<dyn Phones> {
    #[cfg(windows)]
    return Arc::new(windows_portable::Portable);
    #[cfg(not(windows))]
    none()
}

/// Whether a name from a device can be a part of a path on this computer.
pub fn is_usable(name: &str) -> bool {
    let banned = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    !name.is_empty() && name.len() <= 200 && !name.ends_with(['.', ' ']) && !name.contains(banned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_a_device_cannot_leave_their_folder() {
        for bad in ["", ".", "..", "a/b", "a\\b", "c:", "x.", "y "] {
            assert!(!is_usable(bad), "{bad:?}");
        }
        assert!(is_usable("IMG_0001.HEIC") && is_usable("202301__"));
    }
}
