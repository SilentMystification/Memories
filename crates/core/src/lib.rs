//! Types shared by every Memories crate. No I/O, threads or GPU code here.

pub mod boxes;
pub mod date;
pub mod edit;
pub mod job;
pub mod settings;
pub mod shot;
pub mod thumb;

pub use edit::{unturned, Edit, Flip, KnownLens, Lens, Light, WHOLE};
pub use job::Priority;
pub use settings::Settings;
pub use shot::Shot;
pub use thumb::{PhotoSource, ThumbSize};

/// Identifies a photo in the catalog. Stable across restarts and never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PhotoId(pub u64);

/// Identifies an imported root folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FolderId(pub u32);
