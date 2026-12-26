//! What is in `/Volumes`, with what `diskutil` says about it. Only for devices that can be
//! taken away: folders on other disks are not followed on this system.

use super::Volume;

/// The text or the answer that follows a key in a property list.
fn value<'a>(list: &'a str, key: &str) -> Option<&'a str> {
    let after = list
        .split_once(&format!("<key>{key}</key>"))?
        .1
        .trim_start();
    match after {
        _ if after.starts_with("<true/>") => Some("true"),
        _ if after.starts_with("<false/>") => Some("false"),
        _ => {
            let text = after.strip_prefix("<string>")?;
            Some(text.split_once("</string>")?.0)
        }
    }
}

fn parse(list: &str, root: &std::path::Path) -> Volume {
    let is = |key| value(list, key) == Some("true");
    let id = ["VolumeUUID", "DiskUUID"]
        .into_iter()
        .find_map(|key| value(list, key));
    let name = root.file_name().unwrap_or_default().to_string_lossy();
    Volume {
        id: id.map(str::to_owned),
        root: root.to_owned(),
        name: name.into_owned(),
        removable: is("RemovableMedia") || is("RemovableMediaOrExternalDevice") || is("Ejectable"),
    }
}

#[cfg(target_os = "macos")]
pub fn list() -> Vec<Volume> {
    Vec::new()
}

/// Asks about each device only once while it is connected.
#[cfg(target_os = "macos")]
pub fn removable() -> Vec<Volume> {
    use std::collections::HashMap;
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;
    use std::sync::{Mutex, PoisonError};
    static KNOWN: Mutex<Option<HashMap<(PathBuf, u64), Volume>>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let before = known.take().unwrap_or_default();
    let mut now = HashMap::new();
    for entry in std::fs::read_dir("/Volumes")
        .into_iter()
        .flatten()
        .flatten()
    {
        let root = entry.path();
        // The link to the disk of the system.
        let link = root.symlink_metadata().is_ok_and(|info| info.is_symlink());
        let Some(info) = root.metadata().ok().filter(|_| !link) else {
            continue;
        };
        let key = (root.clone(), info.dev());
        let volume = before.get(&key).cloned().or_else(|| {
            let mut command = std::process::Command::new("diskutil");
            let out = command.args(["info", "-plist"]).arg(&root).output().ok()?;
            Some(parse(&String::from_utf8_lossy(&out.stdout), &root))
        });
        now.extend(volume.map(|volume| (key, volume)));
    }
    let all = now.values().filter(|v| v.removable).cloned().collect();
    *known = Some(now);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_diskutil_says() {
        let list = "<dict>
	<key>Ejectable</key>
	<true/>
	<key>RemovableMedia</key>
	<false/>
	<key>VolumeUUID</key>
	<string>1A2B-3C</string>
</dict>";
        let volume = parse(list, "/Volumes/SONY CARD".as_ref());
        assert_eq!(volume.id.as_deref(), Some("1A2B-3C"));
        assert!(volume.removable && volume.name == "SONY CARD");
        let nothing = parse("broken <key>Ejectable</key>", "/Volumes/x".as_ref());
        assert!(nothing.id.is_none() && !nothing.removable);
    }
}
