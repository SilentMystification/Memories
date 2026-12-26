//! Finds photos and videos in a folder and reads their metadata. Opens files read-only.

mod metadata;
mod scan;

pub use metadata::{read_metadata, Metadata};
pub use scan::{
    compare, is_photo, is_video, scan, scan_counting, scan_files, Changes, FoundFile, Scan,
};
