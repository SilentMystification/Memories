//! Drive letters and mounted folders, with the serial number that formatting
//! writes on a disk. The GUID that Windows gives a volume is not used, because for
//! memory cards it can name the slot of the reader instead of the card.

use super::Volume;
use std::path::PathBuf;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    FindFirstVolumeW, FindNextVolumeW, FindVolumeClose, GetVolumeInformationW,
    GetVolumePathNamesForVolumeNameW,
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

/// `None` for a card reader without a card, for example.
fn id(name: &[u16]) -> Option<String> {
    let mut serial = 0;
    let mut kind = [0; 32];
    // SAFETY: the name is terminated, and the rest are locals.
    unsafe {
        GetVolumeInformationW(
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut serial),
            None,
            None,
            Some(&mut kind),
        )
    }
    .ok()?;
    let end = kind.iter().position(|&c| c == 0).unwrap_or(kind.len());
    let kind = String::from_utf16_lossy(&kind[..end]);
    (serial != 0).then(|| format!("{kind}:{serial:08X}"))
}

/// Network drives are not among them.
pub fn list() -> Vec<Volume> {
    let mut before = THREAD_ERROR_MODE::default();
    // Otherwise Windows may ask the user to insert a disk.
    // SAFETY: the pointer is to a local. The old mode is restored below.
    let _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&mut before)) };
    let mut out = Vec::new();
    // Names like `\\?\Volume{GUID}\` have 49 letters.
    let mut name = [0; 64];
    // SAFETY: the search is closed below, and the buffer has room for a zero.
    if let Ok(search) = unsafe { FindFirstVolumeW(&mut name) } {
        loop {
            let roots = roots(&name);
            // Hidden parts of a disk have no place, and need no look.
            let id = (!roots.is_empty()).then(|| id(&name)).flatten();
            out.extend(roots.into_iter().map(|root| Volume {
                id: id.clone(),
                root,
            }));
            // SAFETY: the search is open.
            if unsafe { FindNextVolumeW(search, &mut name) }.is_err() {
                break;
            }
        }
        // SAFETY: opened above, and closed only here.
        let _ = unsafe { FindVolumeClose(search) };
    }
    // SAFETY: only sets a flag of this thread.
    let _ = unsafe { SetThreadErrorMode(before, None) };
    out
}
