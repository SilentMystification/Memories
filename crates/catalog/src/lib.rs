//! Photo metadata: SQLite on disk, compact columns in memory.
//!
//! One thread owns the writing connection. Every change is a command sent to it
//! that returns a [`Reply`]. Commands that arrive together share one
//! transaction. After each transaction a new immutable [`Snapshot`] is
//! published; readers keep using the one they have.

#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod backup;
mod clocks;
mod column;
mod columns;
mod created;
mod directories;
mod edits;
mod erase;
mod faces;
mod facts;
pub mod fields;
mod graph;
mod imports;
mod marks;
mod origins;
pub use directories::{directory_key, Directories, DIRECTORY};
pub use origins::FROM_PHONE;
mod pages;
mod pairs;
mod serials;
mod shots;
mod sources;
mod texts;
mod trips;
mod unions;
mod writer;

pub use clocks::{corrected, original, with as with_clock, Clock};
pub use column::Column;
pub use columns::{
    shot_name, Columns, Condition, Device, Folder, Kind, OnVolume, Role, Snapshot, NO_DATE,
    NO_DEVICE, NO_LOCATION,
};
pub use edits::{AllEdited, Edited};
pub use erase::erase_faces;
pub use faces::{Face, FaceNumbers, FaceTold, Faces, FoundFace, Looked, People, Unseen, PERSON};
pub use facts::{Fact, Facts};
pub use fields::{Field, Fields, Value};
pub use graph::{By, Clause, Thing};
pub use imports::{Batch, Came, Import, Imports};
pub use pages::{Pages, ReadPhoto, TextLine};
mod sights;
pub use pairs::{Pair, Pairs};
pub use sights::{SeenPhoto, Sights};
pub use sources::{Given, Source};
pub use texts::{Texts, LONGEST_NOTE};
pub use trips::{Finest, Trip};
pub use unions::{Step, Union};
pub use writer::{
    source_key, Catalog, ContentHash, FileRecord, Found, Known, Located, NewPhoto, Paths, RawFile,
    Relink, Reply, Unlocated,
};

#[derive(Clone, Debug)]
pub enum Error {
    /// Message from SQLite.
    Database(String),
    /// The contents of the file are not what they have to be.
    Damaged(String),
    /// There is no space on its disk.
    Full,
    /// Written by a newer version of the program.
    NewerFormat(i64),
    NotFound,
    /// There is another one with this name.
    NameTaken,
    /// The writer has stopped.
    Closed,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(message) => write!(f, "catalog: {message}"),
            Self::Damaged(message) => write!(f, "the library is damaged: {message}"),
            Self::Full => write!(f, "the disk of the library is full"),
            Self::NewerFormat(v) => write!(f, "catalog has newer format {v}"),
            Self::NotFound => write!(f, "not in the catalog"),
            Self::NameTaken => write!(f, "there is already one with this name"),
            Self::Closed => write!(f, "catalog is closed"),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode as Code;
        let text = error.to_string();
        match (&error, error.sqlite_error_code()) {
            (rusqlite::Error::QueryReturnedNoRows, _) => Self::NotFound,
            (_, Some(Code::DiskFull)) => Self::Full,
            (_, Some(Code::DatabaseCorrupt | Code::NotADatabase)) => Self::Damaged(text),
            _ => Self::Database(text),
        }
    }
}

/// Opens a file whose contents can be made again from the photos. A damaged one begins anew.
pub(crate) fn or_anew<T>(
    path: &std::path::Path,
    open: impl Fn() -> Result<T, Error>,
) -> Result<T, Error> {
    match open() {
        Err(Error::Damaged(why)) => {
            memories_log::warn!("{} begins anew: {why}", path.display());
            backup::remove_all(path)?;
            open()
        }
        other => other,
    }
}

impl From<Error> for memories_faults::Fault {
    fn from(error: Error) -> Self {
        use memories_faults::Kind;
        let kind = match error {
            Error::Damaged(_) => Kind::Damaged,
            Error::Full => Kind::Full,
            _ => Kind::Other,
        };
        Self::new(kind, error)
    }
}
