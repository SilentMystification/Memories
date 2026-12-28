//! The directory that each photo is in, for grouping by folder. Worked out from the paths
//! when they are read or change, and not stored.

use crate::Columns;
use memories_core::FolderId;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Set in every key of a directory, so that none is taken for the number of a folder of the
/// library, which is how folders were told apart before.
pub const DIRECTORY: i64 = 1 << 62;

/// The folder of the library and the way from there, by the key of each directory. Names of
/// directories that no photo is in any more may stay.
#[derive(Clone, Debug, Default)]
pub struct Directories(Arc<BTreeMap<i64, (FolderId, Box<str>)>>);

impl Directories {
    pub fn get(&self, key: i64) -> Option<(FolderId, &str)> {
        let (folder, directory) = self.0.get(&key)?;
        Some((*folder, directory))
    }
}

/// A key is made from the folder and the name, so [`Columns::directory`] tells everything:
/// which names are still around makes no difference.
impl PartialEq for Directories {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Directories {}

/// The same for a directory each time, on every computer, so that what the user says of a
/// group stays with it.
pub fn directory_key(folder: FolderId, directory: &str) -> i64 {
    // FNV-1a.
    let bytes = folder.0.to_le_bytes().into_iter().chain(directory.bytes());
    let hash = bytes.fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    });
    (hash as i64 & (DIRECTORY - 1)) | DIRECTORY
}

/// The part of a path inside a folder of the library that names its directory.
pub(crate) fn directory_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(directory, _)| directory)
}

impl Columns {
    pub(crate) fn place(&mut self, row: usize, folder: FolderId, directory: &str) {
        let key = directory_key(folder, directory);
        if !self.directories.0.contains_key(&key) {
            let name = (folder, directory.into());
            Arc::make_mut(&mut self.directories.0).insert(key, name);
        }
        self.directory.set(row, key);
    }
}
