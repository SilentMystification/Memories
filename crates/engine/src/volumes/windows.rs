//! Drive letters and mounted folders, with the serial number that formatting
//! writes on a disk. The GUID that Windows gives a volume is not used, because for
//! memory cards it can name the slot of the reader instead of the card.

use super::Volume;
use std::path::PathBuf;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    FindFirstVolumeW, FindNextVolumeW, FindVolumeClose, GetDriveTypeW, GetLogicalDrives,
    GetVolumeInformationW, GetVolumePathNamesForVolumeNameW,
};
use windows::Win32::System::Diagnostics::Debug::{
    SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE,
};

/// Where a volume can be reached: `E:\`, or a folder. `name` ends with a zero.
fn roots(name: &[u16]) -> Vec<PathBuf> {
    let name = PCWSTR(name.as_ptr());
    let mut length = 0;
    // SAFETY: the name is terminated. Without a buffer only the length is written.
    // This reports an error, because there was no room.
    let _ = unsafe { GetVolumePathNamesForVolumeNameW(name, None, &mut length) };
    let mut buffer = vec![0; length as usize];
    // SAFETY: as above, and the length of the buffer is passed with it.
    let result = unsafe { GetVolumePathNamesForVolumeNameW(name, Some(&mut buffer), &mut length) };
    if buffer.is_empty() || result.is_err() {
        return Vec::new();
    }
    let names = buffer.split(|&c| c == 0).filter(|name| !name.is_empty());
    names
        .map(|name| String::from_utf16_lossy(name).into())
        .collect()
}

/// `DRIVE_REMOVABLE`, which is in another part of the interface of Windows.
const REMOVABLE: u32 = 2;

fn is_removable(root: &[u16]) -> bool {
    // SAFETY: the name is terminated.
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == REMOVABLE }
}

/// Identifier and name. `None` for a card reader without a card, for example.
fn about(name: &[u16]) -> Option<(String, String)> {
    let mut serial = 0;
    let mut label = [0; 261];
    let mut kind = [0; 32];
    // SAFETY: the name is terminated, and the rest are locals.
    unsafe {
        GetVolumeInformationW(
            PCWSTR(name.as_ptr()),
            Some(&mut label),
            Some(&mut serial),
            None,
            None,
            Some(&mut kind),
        )
    }
    .ok()?;
    let text = |letters: &[u16]| {
        let end = letters.iter().position(|&c| c == 0);
        String::from_utf16_lossy(&letters[..end.unwrap_or(letters.len())])
    };
    let id = format!("{}:{serial:08X}", text(&kind));
    (serial != 0).then(|| (id, text(&label)))
}

fn volume(root: PathBuf, about: Option<(String, String)>, removable: bool) -> Volume {
    let (id, label) = about.unzip();
    let letter = || root.to_string_lossy().trim_end_matches('\\').to_owned();
    Volume {
        id,
        name: label
            .filter(|label| !label.is_empty())
            .unwrap_or_else(letter),
        root,
        removable,
    }
}

fn ended(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Only asks the drives that can be taken away, so that no disk has to wake up.
pub fn removable() -> Vec<Volume> {
    quietly(|| {
        // SAFETY: no conditions.
        let drives = unsafe { GetLogicalDrives() };
        let letters = (0..26u8).filter(|n| drives >> n & 1 == 1);
        let roots = letters.map(|n| format!("{}:\\", char::from(b'A' + n)));
        let roots = roots.filter(|root| is_removable(&ended(root)));
        let all = roots.filter_map(|root| {
            let about = about(&ended(&root))?;
            Some(volume(root.into(), Some(about), true))
        });
        all.collect()
    })
}

/// Otherwise Windows may ask the user to insert a disk.
fn quietly<T>(look: impl FnOnce() -> T) -> T {
    let mut before = THREAD_ERROR_MODE::default();
    // SAFETY: the pointer is to a local. The old mode is restored below.
    let _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&mut before)) };
    let out = look();
    // SAFETY: only sets a flag of this thread.
    let _ = unsafe { SetThreadErrorMode(before, None) };
    out
}

/// Network drives are not among them.
pub fn list() -> Vec<Volume> {
    quietly(list_all)
}

fn list_all() -> Vec<Volume> {
    let mut out = Vec::new();
    // Names like `\\?\Volume{GUID}\` have 49 letters.
    let mut name = [0; 64];
    // SAFETY: the search is closed below, and the buffer has room for a zero.
    if let Ok(search) = unsafe { FindFirstVolumeW(&mut name) } {
        loop {
            let roots = roots(&name);
            // Hidden parts of a disk have no place, and need no look.
            let about = (!roots.is_empty()).then(|| about(&name)).flatten();
            let removable = is_removable(&name);
            let one = |root| volume(root, about.clone(), removable);
            out.extend(roots.into_iter().map(one));
            // SAFETY: the search is open.
            if unsafe { FindNextVolumeW(search, &mut name) }.is_err() {
                break;
            }
        }
        // SAFETY: opened above, and closed only here.
        let _ = unsafe { FindVolumeClose(search) };
    }
    out
}
