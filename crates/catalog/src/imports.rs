//! Which photos came into the library together. One request of the user is one import, and
//! so is what a scan finds later in a folder that is known.

use crate::{Catalog, Error, Reply};
use memories_core::FolderId;
use rusqlite::{params, Connection, OptionalExtension};
use std::sync::Arc;

/// How photos came into the library.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Came {
    /// They are shown where they are.
    Added = 1,
    Copied = 2,
    Moved = 3,
    /// They were new in a folder that is known.
    Found = 4,
}

impl Came {
    fn from_number(number: i64) -> Self {
        match number {
            2 => Self::Copied,
            3 => Self::Moved,
            4 => Self::Found,
            _ => Self::Added,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Import {
    /// Counted from 1. Photos from before this was noted have 0.
    pub id: u32,
    /// Seconds since 1970 as the clock of the computer showed them.
    pub at: i64,
    /// When its last photo was there. `None` while it goes on, and for those from before this
    /// was noted.
    pub ended: Option<i64>,
    pub came: Came,
}

/// Photos that are put into the catalog now belong to the import with this number, which is
/// for the caller only. The import itself begins with its first new photo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Batch {
    pub number: u64,
    pub at: i64,
    pub came: Came,
}

pub(crate) const SCHEMA: &str = "
CREATE TABLE import (
    -- Counted without gaps, because people see it.
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    came INTEGER NOT NULL,
    -- The first folder that photos of it are in, while it goes on.
    folder INTEGER,
    done INTEGER NOT NULL DEFAULT 0
) STRICT;
ALTER TABLE photo ADD COLUMN import INTEGER NOT NULL DEFAULT 0;
";

pub(crate) fn upgrade(db: &Connection) -> Result<(), Error> {
    db.execute_batch(&format!(
        "BEGIN; {SCHEMA} PRAGMA user_version = 19; COMMIT;"
    ))?;
    Ok(())
}

pub(crate) fn add_ends(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "BEGIN; ALTER TABLE import ADD COLUMN ended INTEGER; PRAGMA user_version = 29; COMMIT;",
    )?;
    Ok(())
}

pub(crate) fn load(db: &Connection) -> Result<Vec<Import>, Error> {
    let mut select = db.prepare("SELECT id, at, came, ended FROM import ORDER BY id")?;
    let rows = select.query_map([], |r| {
        Ok(Import {
            id: r.get(0)?,
            at: r.get(1)?,
            came: Came::from_number(r.get(2)?),
            ended: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The number for new photos of a batch, and whether it is a new one.
pub(crate) fn begin(
    db: &Connection,
    batch: &Batch,
    folder: FolderId,
) -> Result<(Import, bool), Error> {
    // What the program did not finish when it last ran goes on.
    let sql = "SELECT id, at, came, ended FROM import WHERE done = 0 AND folder = ?1";
    let open = db
        .prepare_cached(sql)?
        .query_row([folder.0], |r| {
            Ok(Import {
                id: r.get(0)?,
                at: r.get(1)?,
                came: Came::from_number(r.get(2)?),
                ended: r.get(3)?,
            })
        })
        .optional()?;
    if let Some(open) = open {
        return Ok((open, false));
    }
    let sql = "INSERT INTO import (at, came, folder) VALUES (?1, ?2, ?3)";
    db.prepare_cached(sql)?
        .execute(params![batch.at, batch.came as i64, folder.0])?;
    let import = Import {
        id: db.last_insert_rowid() as u32,
        at: batch.at,
        came: batch.came,
        ended: None,
    };
    Ok((import, true))
}

impl Catalog {
    /// Nothing is added at the moment, where `now` is the time as in [`Import::at`]. What
    /// comes from now on is another import.
    pub fn finish_imports(&self, now: i64) -> Reply<()> {
        self.command(move |w| {
            w.batches.clear();
            let open = {
                let mut open =
                    w.db.prepare_cached("SELECT id FROM import WHERE done = 0")?;
                let ids = open.query_map([], |r| r.get::<_, u32>(0))?;
                ids.collect::<Result<Vec<_>, _>>()?
            };
            if open.is_empty() {
                return Ok(());
            }
            // The clock can have been set back.
            w.db.execute(
                "UPDATE import SET done = 1, folder = NULL, ended = max(at, ?1) WHERE done = 0",
                [now],
            )?;
            for import in Arc::make_mut(&mut w.state.imports) {
                if open.contains(&import.id) {
                    import.ended = Some(now.max(import.at));
                }
            }
            Ok(())
        })
    }
}

/// For [`crate::Snapshot`].
pub type Imports = Arc<Vec<Import>>;
