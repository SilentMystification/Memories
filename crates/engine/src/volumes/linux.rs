//! From the list of mounts, and the links that udev makes for each UUID.

use super::Volume;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

/// Spaces and a few other characters are written as `\040`.
fn unescape(text: &str) -> PathBuf {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let code = (bytes[i] == b'\\')
            .then(|| text.get(i + 1..i + 4))
            .flatten()
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        out.push(code.unwrap_or(bytes[i]));
        i += if code.is_some() { 4 } else { 1 };
    }
    OsString::from_vec(out).into()
}

fn parse(mounts: &str, uuids: &HashMap<PathBuf, String>) -> Vec<Volume> {
    let volume = |line: &str| {
        let (mount, about) = line.split_once(" - ")?;
        let mut mount = mount.split(' ').skip(3);
        let (inside, root) = (mount.next()?, mount.next()?);
        let source = unescape(about.split(' ').nth(1)?);
        let source = fs::canonicalize(&source).unwrap_or(source);
        // One disk can have several parts mounted, which are different places.
        let id = uuids.get(&source).map(|uuid| match inside {
            "/" => uuid.clone(),
            _ => format!("{uuid}{inside}"),
        });
        let root = unescape(root);
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        Some(Volume {
            id,
            removable: is_removable(&source, &root),
            name: name.into_owned(),
            root,
        })
    };
    mounts.lines().filter_map(volume).collect()
}

/// Desktops mount what is plugged in there. The slot for memory cards of a laptop does not call
/// itself removable.
fn is_removable(device: &Path, root: &Path) -> bool {
    let places = ["/media", "/run/media"];
    let name = device.file_name().unwrap_or_default().to_string_lossy();
    let disk = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let says = fs::read_to_string(format!("/sys/class/block/{disk}/removable"));
    let mounted = places.iter().any(|place| root.starts_with(place));
    mounted || root != Path::new("/") && says.is_ok_and(|text| text.trim() == "1")
}

pub fn removable() -> Vec<Volume> {
    let mut all = list();
    all.retain(|volume| volume.removable);
    all
}

pub fn list() -> Vec<Volume> {
    let links = fs::read_dir("/dev/disk/by-uuid").into_iter().flatten();
    let uuids = links
        .flatten()
        .filter_map(|link| {
            let device = fs::canonicalize(link.path()).ok()?;
            Some((device, link.file_name().into_string().ok()?))
        })
        .collect();
    let mounts = fs::read_to_string(Path::new("/proc/self/mountinfo"));
    parse(&mounts.unwrap_or_default(), &uuids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list_of_mounts() {
        let mounts = "\
22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/none1 rw
40 22 8:17 / /media/me/My\\040Stick rw shared:9 - vfat /dev/none2 rw
41 22 0:50 /@home /home rw - btrfs /dev/none1 rw
42 22 0:51 / /net rw - nfs server:/photos rw
broken";
        let uuids = [("/dev/none1", "AAAA"), ("/dev/none2", "1234-ABCD")];
        let uuids = uuids.map(|(device, uuid)| (device.into(), uuid.into()));
        let expected = [
            (Some("AAAA"), "/", ""),
            (Some("1234-ABCD"), "/media/me/My Stick", "My Stick"),
            (Some("AAAA/@home"), "/home", "home"),
            (None, "/net", "net"),
        ];
        let expected = expected.map(|(id, root, name)| Volume {
            id: id.map(str::to_owned),
            root: root.into(),
            name: name.into(),
            removable: name == "My Stick",
        });
        assert_eq!(parse(mounts, &uuids.into()), expected);
    }
}
