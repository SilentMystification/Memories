//! Finds photos and videos in a folder and reads their metadata. Opens files read-only.

#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod beside;
mod caption;
mod metadata;
mod retime;
mod scan;

pub use beside::Said;
pub use metadata::{read_metadata, Metadata};
pub use retime::{dates, put_back, retimed, time_beside};
pub use scan::{
    compare, is_bin, is_photo, is_video, modified, open, scan, scan_counting, scan_files, Changes,
    FoundFile, Scan,
};
