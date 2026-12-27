//! What a model has seen in photos, as numbers. It is in a file of its own, `sights.db`: it
//! can be made again, so it needs no backups, and all of it can be thrown away at once.

use crate::Error;
use memories_core::PhotoId;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

/// A photo that was looked at: the key of its file, and its numbers.
pub type SeenPhoto = (PhotoId, u64, Vec<i8>);

pub struct Sights {
    db: Mutex<Connection>,
}

impl Sights {
    pub const FILE: &str = "sights.db";

    /// With a `model` that is another one than before, everything is looked at again.
    pub fn open(path: &Path, model: Option<&str>) -> Result<Self, Error> {
        let db = Connection::open(path)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS model (id TEXT PRIMARY KEY) STRICT, WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS sight (
                 photo INTEGER PRIMARY KEY,
                 -- What the file was then.
                 source_key INTEGER NOT NULL,
                 numbers BLOB NOT NULL
             ) STRICT;",
        )?;
        let known: Option<String> = db
            .query_row("SELECT id FROM model", [], |r| r.get(0))
            .optional()?;
        if let Some(model) = model.filter(|model| known.as_deref() != Some(model)) {
            db.execute_batch("BEGIN; DELETE FROM model; DELETE FROM sight;")?;
            db.execute("INSERT INTO model (id) VALUES (?1)", [model])?;
            db.execute_batch("COMMIT;")?;
        }
        Ok(Self { db: Mutex::new(db) })
    }

    pub fn put(&self, (photo, source_key, numbers): &SeenPhoto) -> Result<(), Error> {
        let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let numbers: Vec<u8> = numbers.iter().map(|&n| n as u8).collect();
        let sql = "INSERT OR REPLACE INTO sight (photo, source_key, numbers) VALUES (?1, ?2, ?3)";
        db.prepare_cached(sql)?
            .execute(params![photo.0 as i64, *source_key as i64, numbers])?;
        Ok(())
    }

    pub fn all(&self) -> Result<Vec<SeenPhoto>, Error> {
        let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let mut select = db.prepare("SELECT photo, source_key, numbers FROM sight")?;
        let rows = select.query_map([], |r| {
            let numbers = r.get_ref(2)?.as_blob().unwrap_or_default();
            let numbers = numbers.iter().map(|&n| n as i8).collect();
            let (photo, key) = (r.get::<_, i64>(0)?, r.get::<_, i64>(1)?);
            Ok((PhotoId(photo as u64), key as u64, numbers))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Those of photos that are gone.
    pub fn remove(&self, gone: &HashSet<PhotoId>) -> Result<(), Error> {
        let mut db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let all = db.transaction()?;
        for photo in gone {
            all.prepare_cached("DELETE FROM sight WHERE photo = ?1")?
                .execute([photo.0 as i64])?;
        }
        Ok(all.commit()?)
    }

    /// Takes everything out of the file, also out of its unused parts.
    pub fn forget(path: &Path) -> Result<(), Error> {
        if !path.exists() {
            return Ok(());
        }
        let own = Self::open(path, None)?;
        let db = own.db.lock().unwrap_or_else(PoisonError::into_inner);
        db.execute_batch("DELETE FROM sight; VACUUM;")?;
        db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }
}
