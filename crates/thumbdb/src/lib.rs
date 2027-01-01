//! Packed storage for BC1 thumbnails.
//!
//! Files in the database directory:
//! - `small-N.pack`: sizes 8 to 64 px, about 3 KB per photo. Kept apart so that
//!   zoomed-out views of many photos read little and nearly sequentially.
//! - `large-N.pack`: every size above that.
//! - `index`: one fixed-size record per stored photo, including the 8 px image,
//!   so startup is a single sequential read.
//!
//! Everything is append-only. An index record is written only after the pixels
//! it points to are on disk, so a crash loses at most the last commit. Damage is
//! found by checksums and costs only the photos it touches: they are reported as
//! missing and can be generated again. If the index itself is lost it is rebuilt
//! from the packs.

mod db;
mod files;
mod format;
mod read;
mod table;

pub use db::{Options, Recovery, ThumbDb};
pub use format::{level_len, stored_sizes};
pub use read::{Info, Reader, Thumb};

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// Another process has the database open.
    InUse,
    /// Written by a newer version of the program.
    NewerFormat(u32),
    /// The caller passed thumbnails that do not match their dimensions.
    InvalidInput(&'static str),
    /// A stored thumbnail failed its checksum. Generate it again.
    Corrupt,
    /// An earlier failed write could not be undone. Reopen the database.
    Broken,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "thumbnail storage: {error}"),
            Self::InUse => write!(f, "thumbnail storage is open in another process"),
            Self::NewerFormat(v) => write!(f, "thumbnail storage has newer format {v}"),
            Self::InvalidInput(why) => write!(f, "invalid thumbnail: {why}"),
            Self::Corrupt => write!(f, "stored thumbnail is damaged"),
            Self::Broken => write!(f, "thumbnail storage must be reopened"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<Error> for memories_faults::Fault {
    fn from(error: Error) -> Self {
        use memories_faults::Kind;
        let kind = match &error {
            Error::Io(io) if Kind::of(io) == Kind::Full => Kind::Full,
            // Thumbnails are made again, so nothing is lost.
            _ => Kind::Other,
        };
        Self::new(kind, error)
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
