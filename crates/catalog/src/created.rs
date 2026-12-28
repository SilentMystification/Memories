//! When the file of a photo was made on its disk. Read after the import, for new photos and
//! for those of older libraries, so that no import waits for it. A copy of a file is made
//! anew, so this can be much later than the day the photo was taken.

use crate::writer::Reply;
use crate::{Catalog, Error, NO_DATE};
use memories_core::PhotoId;
use rusqlite::{params, Connection};
use std::path::PathBuf;
use std::sync::Arc;

/// Format 32.
pub(crate) fn upgrade(db: &Connection) -> Result<(), Error> {
    // Without a value nobody has looked yet.
    db.execute_batch(
        "BEGIN; ALTER TABLE photo ADD COLUMN created INTEGER; PRAGMA user_version = 32; COMMIT;",
    )?;
    Ok(())
}

impl Catalog {
    /// Photos after `after` whose files nobody has asked yet, in order. Reads the disk.
    pub fn uncreated(&self, after: PhotoId, limit: u32) -> Result<Vec<(PhotoId, PathBuf)>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached(
                "SELECT photo.id, folder.path, photo.path FROM photo
                 JOIN folder ON folder.id = photo.folder
                 WHERE created IS NULL AND NOT missing AND NOT folder.offline AND photo.id > ?2
                 ORDER BY photo.id LIMIT ?1",
            )?;
            let rows = select.query_map(params![limit, after.0 as i64], |r| {
                let root = PathBuf::from(r.get::<_, String>(1)?);
                let path = root.join(r.get::<_, String>(2)?);
                Ok((PhotoId(r.get::<_, i64>(0)? as u64), path))
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// When files were made, in seconds since 1970 in UTC, or `None` if a file does not
    /// say. Kept as the time of this computer, like the dates of photos.
    pub fn set_created(&self, found: Vec<(PhotoId, Option<i64>)>) -> Reply<()> {
        self.command(move |w| {
            let sql = "UPDATE photo SET created = COALESCE(
                           CAST(strftime('%s', ?1, 'unixepoch', 'localtime') AS INTEGER), ?2)
                       WHERE id = ?3 RETURNING created";
            let mut update = w.db.prepare_cached(sql)?;
            let mut new = Vec::new();
            for (photo, at) in found {
                let mut rows = update.query(params![at, NO_DATE, photo.0 as i64])?;
                if let Some(row) = rows.next()? {
                    new.push((photo, row.get::<_, i64>(0)?));
                }
            }
            drop(update);
            if !new.is_empty() {
                let photos = Arc::make_mut(&mut w.state.photos);
                for (photo, at) in new {
                    if let Some(row) = photos.position(photo) {
                        photos.created.set(row, at);
                    }
                }
                w.changed = true;
            }
            Ok(())
        })
    }
}
