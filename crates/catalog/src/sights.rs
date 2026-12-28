//! What a model has seen in photos, as numbers. It is in files of its own, `sights-*.db`, one
//! for each model: they can be made again, so they need no backups, and all of them can be
//! thrown away at once.

use crate::Error;
use memories_core::PhotoId;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

/// A photo that was looked at: the key of its file, and its numbers.
pub type SeenPhoto = (PhotoId, u64, Vec<i8>);

fn failed(error: std::io::Error) -> Error {
    Error::Database(error.to_string())
}

pub struct Sights {
    db: Mutex<Connection>,
}

impl Sights {
    /// Where the only file was before each model had its own.
    const OLD_FILE: &str = "sights.db";

    /// The file of what a model has seen. Each has its own, so that a change to another
    /// model and back looks at nothing again.
    pub fn file(model: &str) -> String {
        format!("sights-{model}.db")
    }

    /// Opens what this model has seen in the photos of a library.
    pub fn of(library: &Path, model: &str) -> Result<Self, Error> {
        let path = library.join(Self::file(model));
        let old = library.join(Self::OLD_FILE);
        if !path.exists() && old.exists() {
            // To close it brings everything into the one file that is renamed.
            let known = Self::open(&old, None)?.model()?;
            if known.as_deref() == Some(model) {
                std::fs::rename(old, &path).map_err(failed)?;
            }
        }
        Self::open(&path, Some(model))
    }

    fn model(&self) -> Result<Option<String>, Error> {
        let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let known = db.query_row("SELECT id FROM model", [], |r| r.get(0));
        Ok(known.optional()?)
    }

    /// With a `model` that is another one than before, everything is looked at again.
    fn open(path: &Path, model: Option<&str>) -> Result<Self, Error> {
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

    /// Gives each photo that was looked at to `take`, one after the other: together they can
    /// be large.
    pub fn each(&self, mut take: impl FnMut(PhotoId, u64, &[u8])) -> Result<(), Error> {
        let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let mut select = db.prepare("SELECT photo, source_key, numbers FROM sight")?;
        let mut rows = select.query([])?;
        while let Some(row) = rows.next()? {
            let (photo, key) = (row.get::<_, i64>(0)?, row.get::<_, i64>(1)?);
            let numbers = row.get_ref(2)?.as_blob().unwrap_or_default();
            take(PhotoId(photo as u64), key as u64, numbers);
        }
        Ok(())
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

    /// Deletes what all models have seen. None of the files may be open.
    pub fn forget(library: &Path) -> Result<(), Error> {
        for entry in std::fs::read_dir(library).map_err(failed)? {
            let name = entry.map_err(failed)?.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("sights") && name.contains(".db") {
                std::fs::remove_file(library.join(&*name)).map_err(failed)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(store: &Sights) -> Vec<u64> {
        let mut out = Vec::new();
        store.each(|photo, _, _| out.push(photo.0)).unwrap();
        out
    }

    #[test]
    fn each_model_keeps_what_it_saw_until_all_is_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let old = Sights::open(&dir.path().join("sights.db"), Some("one")).unwrap();
        old.put(&(PhotoId(1), 5, vec![1, -2])).unwrap();
        drop(old);
        // Another model leaves the old file alone.
        assert_eq!(seen(&Sights::of(dir.path(), "two").unwrap()), [0; 0]);
        assert_eq!(seen(&Sights::of(dir.path(), "one").unwrap()), [1]);
        assert!(!dir.path().join("sights.db").exists());
        let two = Sights::of(dir.path(), "two").unwrap();
        two.put(&(PhotoId(2), 5, vec![3, 4])).unwrap();
        drop(two);
        assert_eq!(seen(&Sights::of(dir.path(), "one").unwrap()), [1]);
        assert_eq!(seen(&Sights::of(dir.path(), "two").unwrap()), [2]);
        Sights::forget(dir.path()).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
