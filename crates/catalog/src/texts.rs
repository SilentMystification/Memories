//! Texts about photos: notes of the user, and captions that other programs have written into
//! the files. Nothing of it is ever written into a file.

use crate::{Catalog, Columns, Error, Reply};
use memories_core::PhotoId;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Longest note and caption, in characters.
pub const LONGEST_NOTE: usize = 2000;

pub type Texts = Arc<BTreeMap<PhotoId, Arc<str>>>;

/// Format 24. Photos are looked at again, because their captions were not read before. The
/// user may have made a field with the name of the status already, which stays as it is.
pub(crate) fn upgrade(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "BEGIN;
         CREATE TABLE note (
             photo INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
             text TEXT NOT NULL
         ) STRICT;
         CREATE TABLE caption (
             photo INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
             text TEXT NOT NULL
         ) STRICT;
         -- The lens, if the file does not say it.
         ALTER TABLE fact ADD COLUMN lens INTEGER REFERENCES lens(id);
         INSERT OR IGNORE INTO field (name, exclusive) VALUES ('Status', 1);
         INSERT OR IGNORE INTO thing (field, name)
             SELECT id, 'To edit' FROM field WHERE name = 'Status';
         INSERT OR IGNORE INTO thing (field, name)
             SELECT id, 'Done' FROM field WHERE name = 'Status';
         INSERT OR IGNORE INTO thing (field, name)
             SELECT id, 'Printed' FROM field WHERE name = 'Status';
         UPDATE photo SET located = 0 WHERE duration = 0;
         PRAGMA user_version = 24;
         COMMIT;",
    )?;
    Ok(())
}

pub(crate) fn load(db: &Connection, photos: &mut Columns) -> Result<(), Error> {
    let read = |table: &str, photos: &Columns| -> Result<Texts, Error> {
        let mut select = db.prepare(&format!("SELECT photo, text FROM {table}"))?;
        let mut rows = select.query([])?;
        let mut all = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let photo = PhotoId(row.get::<_, i64>(0)? as u64);
            if photos.position(photo).is_some() {
                all.insert(photo, row.get::<_, String>(1)?.into());
            }
        }
        Ok(Arc::new(all))
    };
    photos.notes = read("note", photos)?;
    photos.captions = read("caption", photos)?;
    photos.origins = crate::origins::load(db)?;
    Ok(())
}

/// Stores what the file says, or that it says nothing any more. `known` is changed along.
pub(crate) fn set_caption(
    db: &Connection,
    known: &mut Texts,
    photo: PhotoId,
    caption: Option<&str>,
) -> Result<(), Error> {
    if known.get(&photo).map(|text| &**text) == caption {
        return Ok(());
    }
    let id = photo.0 as i64;
    match caption {
        Some(text) => {
            db.prepare_cached("INSERT OR REPLACE INTO caption (photo, text) VALUES (?1, ?2)")?
                .execute(params![id, text])?;
            Arc::make_mut(known).insert(photo, text.into());
        }
        None => {
            db.prepare_cached("DELETE FROM caption WHERE photo = ?1")?
                .execute([id])?;
            Arc::make_mut(known).remove(&photo);
        }
    }
    Ok(())
}

impl Catalog {
    /// Replaces the notes of these photos, or takes them away. Those that are gone are skipped.
    pub fn set_notes(&self, notes: Vec<(PhotoId, Option<Arc<str>>)>) -> Reply<()> {
        self.command(move |w| {
            let mut exists = w.db.prepare_cached("SELECT 1 FROM photo WHERE id = ?1")?;
            let mut insert =
                w.db.prepare_cached("INSERT OR REPLACE INTO note (photo, text) VALUES (?1, ?2)")?;
            let mut delete = w.db.prepare_cached("DELETE FROM note WHERE photo = ?1")?;
            let mut done = Vec::with_capacity(notes.len());
            for (photo, text) in notes {
                let id = photo.0 as i64;
                match &text {
                    None => drop(delete.execute([id])?),
                    Some(text) => {
                        if exists.query_row([id], |_| Ok(())).optional()?.is_none() {
                            continue;
                        }
                        insert.execute(params![id, &**text])?;
                    }
                }
                done.push((photo, text));
            }
            let photos = Arc::make_mut(&mut w.state.photos);
            let all = Arc::make_mut(&mut photos.notes);
            for (photo, text) in done {
                match text {
                    Some(text) => all.insert(photo, text),
                    None => all.remove(&photo),
                };
            }
            Ok(())
        })
    }

    /// The number of a lens with this name, which can be a new one.
    pub fn lens(&self, name: String) -> Reply<u32> {
        self.command(move |w| {
            let mut lenses = crate::shots::Lenses::new(&w.state.lenses);
            let id = lenses.number(&w.db, Some(&name))?;
            lenses.publish(&mut w.state.lenses);
            Ok(id)
        })
    }
}
