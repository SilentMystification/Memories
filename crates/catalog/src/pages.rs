//! The text that was read in photos. It is in a file of its own, `texts.db`: it can be read
//! again, so it needs no backups, and all of it can be thrown away at once.

use crate::faces::Unseen;
use crate::{Catalog, Error};
use memories_core::PhotoId;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// A line of text in a photo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextLine {
    /// Four corners in 65535ths of the width and height of the file, clockwise from where one
    /// begins to read.
    pub corners: [[u16; 2]; 4],
    pub text: String,
}

/// A photo that was read: the key of its file, and what it says.
pub type ReadPhoto = (PhotoId, u64, Vec<TextLine>);

pub struct Pages {
    db: Mutex<Connection>,
}

/// More in one line is no line.
const LONGEST: usize = 10_000;

fn packed(lines: &[TextLine]) -> Vec<u8> {
    let mut out = Vec::new();
    for line in lines.iter().filter(|line| line.text.len() <= LONGEST) {
        let corners = line.corners.iter().flatten();
        out.extend(corners.flat_map(|side| side.to_le_bytes()));
        out.extend((line.text.len() as u16).to_le_bytes());
        out.extend(line.text.as_bytes());
    }
    out
}

/// As much of it as makes sense.
fn unpacked(mut data: &[u8]) -> Vec<TextLine> {
    let mut out = Vec::new();
    while let Some((head, rest)) = data.split_at_checked(18) {
        let two = |i: usize| u16::from_le_bytes([head[2 * i], head[2 * i + 1]]);
        let Some((text, rest)) = rest.split_at_checked(two(8) as usize) else {
            break;
        };
        out.push(TextLine {
            corners: std::array::from_fn(|i| [two(2 * i), two(2 * i + 1)]),
            text: String::from_utf8_lossy(text).into_owned(),
        });
        data = rest;
    }
    out
}

impl Pages {
    pub const FILE: &str = "texts.db";

    /// With a `model` that is another one than before, everything is read again.
    pub fn open(path: &Path, model: Option<&str>) -> Result<Self, Error> {
        let db = Connection::open(path)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS model (id TEXT PRIMARY KEY) STRICT, WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS page (
                 photo INTEGER PRIMARY KEY,
                 -- What the file was then.
                 source_key INTEGER NOT NULL,
                 lines BLOB NOT NULL
             ) STRICT;",
        )?;
        let known: Option<String> = db
            .query_row("SELECT id FROM model", [], |r| r.get(0))
            .optional()?;
        if let Some(model) = model.filter(|model| known.as_deref() != Some(model)) {
            db.execute_batch("BEGIN; DELETE FROM model; DELETE FROM page;")?;
            db.execute("INSERT INTO model (id) VALUES (?1)", [model])?;
            db.execute_batch("COMMIT;")?;
        }
        Ok(Self { db: Mutex::new(db) })
    }

    pub fn put(&self, (photo, source_key, lines): &ReadPhoto) -> Result<(), Error> {
        let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let sql = "INSERT OR REPLACE INTO page (photo, source_key, lines) VALUES (?1, ?2, ?3)";
        db.prepare_cached(sql)?.execute(params![
            photo.0 as i64,
            *source_key as i64,
            packed(lines)
        ])?;
        Ok(())
    }

    pub fn all(&self) -> Result<Vec<ReadPhoto>, Error> {
        let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let mut select = db.prepare("SELECT photo, source_key, lines FROM page")?;
        let rows = select.query_map([], |r| {
            let lines = r.get_ref(2)?.as_blob().unwrap_or_default();
            let (photo, key) = (r.get::<_, i64>(0)?, r.get::<_, i64>(1)?);
            Ok((PhotoId(photo as u64), key as u64, unpacked(lines)))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Those of photos that are gone.
    pub fn remove(&self, gone: &HashSet<PhotoId>) -> Result<(), Error> {
        let mut db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let all = db.transaction()?;
        for photo in gone {
            all.prepare_cached("DELETE FROM page WHERE photo = ?1")?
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
        db.execute_batch("DELETE FROM page; VACUUM;")?;
        db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }
}

impl Catalog {
    /// Photos whose files can be read now, by their number.
    pub fn readable(&self, after: PhotoId, limit: u32) -> Result<Vec<Unseen>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached(
                "SELECT photo.id, folder.path, photo.path, photo.source_key FROM photo
                 JOIN folder ON folder.id = photo.folder
                 WHERE photo.id > ?2 AND photo.duration = 0 AND NOT missing
                     AND NOT folder.offline AND folder.enabled
                 ORDER BY photo.id LIMIT ?1",
            )?;
            let rows = select.query_map(params![limit, after.0 as i64], |r| {
                let root = PathBuf::from(r.get::<_, String>(1)?);
                Ok(Unseen {
                    photo: PhotoId(r.get::<_, i64>(0)? as u64),
                    path: root.join(r.get::<_, String>(2)?),
                    source_key: r.get::<_, i64>(3)? as u64,
                })
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_read_stays_until_it_is_thrown_away() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(Pages::FILE);
        let line = |text: &str| TextLine {
            corners: [[1, 2], [3, 4], [u16::MAX, 6], [7, 8]],
            text: text.into(),
        };
        let first = (
            PhotoId(3),
            u64::MAX,
            vec![line("本日の ラーメン"), line("")],
        );
        let second = (PhotoId(9), 5, Vec::new());
        let pages = Pages::open(&path, Some("a")).unwrap();
        pages.put(&first).unwrap();
        pages.put(&second).unwrap();
        drop(pages);
        let pages = Pages::open(&path, None).unwrap();
        assert_eq!(pages.all().unwrap(), [first.clone(), second.clone()]);
        pages.remove(&[PhotoId(9)].into()).unwrap();
        assert_eq!(pages.all().unwrap(), std::slice::from_ref(&first));
        drop(pages);
        assert!(Pages::open(&path, Some("b"))
            .unwrap()
            .all()
            .unwrap()
            .is_empty());
        let pages = Pages::open(&path, Some("b")).unwrap();
        pages.put(&first).unwrap();
        // Also while the file is open.
        Pages::forget(&path).unwrap();
        assert!(pages.all().unwrap().is_empty());
        let left = std::fs::read(&path).unwrap();
        let word = "ラーメン".as_bytes();
        assert!(!left.windows(word.len()).any(|part| part == word));
        Pages::forget(&dir.path().join("nothing")).unwrap();
        // Damage does no harm.
        let data = packed(&first.2);
        (0..data.len()).for_each(|end| drop(unpacked(&data[..end])));
    }
}
