//! Finds photos in a folder and reads their metadata. Opens files read-only.

mod metadata;
mod scan;

pub use metadata::{read_metadata, Metadata};
pub use scan::{compare, scan, Changes, FoundFile, Scan};
