//! Finds a folder again whose disk has another drive letter or mount point now.

use memories_catalog::{Folder, OnVolume};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(all(test, not(target_os = "macos")))]
#[path = "volumes/macos.rs"]
mod macos;
#[cfg(windows)]
#[path = "volumes/windows.rs"]
mod system;
#[cfg(any(target_os = "linux", target_os = "android"))]
#[path = "volumes/linux.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "volumes/macos.rs"]
mod system;
#[cfg(target_os = "ios")]
mod system {
    pub fn list() -> Vec<super::Volume> {
        Vec::new()
    }

    pub fn removable() -> Vec<super::Volume> {
        Vec::new()
    }
}

/// A file system that is connected now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    /// Written on the disk when it was formatted. `None` if it has none that can
    /// be relied on, such as a network drive.
    pub id: Option<String>,
    /// Drive letter or mount point.
    pub root: PathBuf,
    /// For people.
    pub name: String,
    /// Such as a memory card or a stick.
    pub removable: bool,
}

/// Asks the system, so not for the UI thread.
pub type ListVolumes = Arc<dyn Fn() -> Vec<Volume> + Send + Sync>;

pub(crate) fn of_this_computer() -> ListVolumes {
    Arc::new(system::list)
}

/// Only those that can be taken away. Does not look at others, which may sleep.
pub(crate) fn removable_ones() -> ListVolumes {
    Arc::new(system::removable)
}

/// The volume that a path is on, and where on it.
pub(crate) fn volume_of(volumes: &[Volume], path: &Path) -> Option<OnVolume> {
    let around = volumes.iter().filter(|v| path.starts_with(&v.root));
    // Of two at one place, the later one covers the other.
    let volume = around.max_by_key(|v| v.root.components().count())?;
    Some(OnVolume {
        id: volume.id.clone()?,
        path: path.strip_prefix(&volume.root).ok()?.to_owned(),
    })
}

/// Where to look for a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// Where it was.
    Same,
    /// Its disk is connected, but somewhere else.
    Moved(PathBuf),
    /// Its disk is not connected. Another one is at its place.
    OtherDisk,
}

/// Only for a folder whose known path leads nowhere, or to other photos.
pub(crate) fn locate(volumes: &[Volume], folder: &Folder) -> Place {
    let Some(known) = &folder.volume else {
        return Place::Same;
    };
    let exists = folder.path.is_dir();
    let here = volume_of(volumes, &folder.path);
    if exists && here.as_ref().is_some_and(|here| here.id == known.id) {
        return Place::Same;
    }
    let roots = volumes
        .iter()
        .filter(|v| v.id.as_ref() == Some(&known.id))
        .map(|v| &v.root);
    let moved = roots
        .map(|root| match known.path.as_os_str().is_empty() {
            // Joining nothing would add a separator.
            true => root.clone(),
            false => root.join(&known.path),
        })
        .find(|path| *path != folder.path && path.is_dir());
    match moved {
        Some(path) => Place::Moved(path),
        // Nothing is known if the system does not list its volumes.
        None if exists && !volumes.is_empty() => Place::OtherDisk,
        None => Place::Same,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_core::FolderId;

    fn volume(id: Option<&str>, root: &Path) -> Volume {
        Volume {
            id: id.map(str::to_owned),
            root: root.to_owned(),
            name: String::new(),
            removable: false,
        }
    }

    #[test]
    fn the_innermost_volume_counts() {
        let volumes = [
            volume(Some("system"), Path::new("/")),
            volume(Some("stick"), Path::new("/media/stick")),
            volume(None, Path::new("/net")),
        ];
        let of = |path: &str| volume_of(&volumes, Path::new(path));
        let on = |id: &str, path: &str| {
            Some(OnVolume {
                id: id.into(),
                path: path.into(),
            })
        };
        assert_eq!(of("/media/stick/a/b"), on("stick", "a/b"));
        assert_eq!(of("/media/stick"), on("stick", ""));
        assert_eq!(of("/media/sticks"), on("system", "media/sticks"));
        assert_eq!(of("/net/photos"), None, "not one of the system's disk");
    }

    #[test]
    fn a_lost_folder_is_looked_for_on_its_disk() {
        let dir = tempfile::tempdir().unwrap();
        let [e, f] = ["e", "f"].map(|name| dir.path().join(name));
        for root in [&e, &f] {
            std::fs::create_dir_all(root.join("DCIM")).unwrap();
        }
        let mut folder = Folder {
            id: FolderId(1),
            path: e.join("DCIM"),
            enabled: true,
            offline: false,
            only: None,
            volume: Some(OnVolume {
                id: "mine".into(),
                path: "DCIM".into(),
            }),
        };
        let at = |e_id, f_id| [volume(e_id, &e), volume(f_id, &f)];
        // Also if a copy of the disk is connected.
        let both = at(Some("mine"), Some("mine"));
        assert_eq!(locate(&both, &folder), Place::Same);
        let swapped = at(Some("other"), Some("mine"));
        assert_eq!(locate(&swapped, &folder), Place::Moved(f.join("DCIM")));
        let gone = at(Some("other"), None);
        assert_eq!(locate(&gone, &folder), Place::OtherDisk);
        assert_eq!(locate(&[], &folder), Place::Same, "nothing is known");
        std::fs::remove_dir(e.join("DCIM")).unwrap();
        assert_eq!(locate(&gone, &folder), Place::Same, "simply not there");
        assert_eq!(locate(&swapped, &folder), Place::Moved(f.join("DCIM")));
        // Connected, but without the folder.
        std::fs::remove_dir(f.join("DCIM")).unwrap();
        assert_eq!(locate(&swapped, &folder), Place::Same);
        folder.volume.as_mut().unwrap().path = PathBuf::new();
        assert_eq!(locate(&swapped, &folder), Place::Moved(f));
        folder.volume = None;
        assert_eq!(locate(&swapped, &folder), Place::Same);
    }

    #[test]
    fn lists_the_volumes_of_this_computer() {
        let volumes = system::list();
        println!("{volumes:?}");
        if cfg!(any(windows, target_os = "linux")) {
            let here = std::env::current_dir().unwrap();
            assert!(volumes.iter().any(|v| here.starts_with(&v.root)));
        }
        if cfg!(windows) {
            let here = volume_of(&volumes, &std::env::current_dir().unwrap());
            assert!(here.is_some(), "a local disk has a serial number");
        }
    }
}
