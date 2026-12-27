//! The directory that a photo came from, for those that the program has copied or moved. For
//! all others it is where they are.

use crate::{Catalog, Error, Folder, Reply, Texts};
use memories_core::PhotoId;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Format 30.
pub(crate) fn upgrade(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "BEGIN;
         CREATE TABLE origin (
             photo INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
             path TEXT NOT NULL
         ) STRICT;
         -- Of files that are copied and not yet in the library, by where they were put.
         CREATE TABLE arrival (path TEXT PRIMARY KEY, origin TEXT NOT NULL) STRICT;
         PRAGMA user_version = 30;
         COMMIT;",
    )?;
    Ok(())
}

/// The origin of a photo from a phone begins with this and the name of the phone.
pub const FROM_PHONE: &str = "phone:/";

pub(crate) fn load(db: &Connection) -> Result<Texts, Error> {
    let mut select = db.prepare("SELECT photo, path FROM origin")?;
    let rows = select.query_map([], |r| {
        Ok((PhotoId(r.get::<_, i64>(0)? as u64), r.get::<_, String>(1)?))
    })?;
    let mut all = BTreeMap::new();
    for row in rows {
        let (photo, path) = row?;
        all.insert(photo, path.into());
    }
    Ok(Arc::new(all))
}

/// Paths are compared with `/` on every system.
fn text(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// The first directory that is known stays.
fn keep(db: &Connection, known: &mut Texts, photo: PhotoId, origin: &str) -> Result<(), Error> {
    if !known.contains_key(&photo) {
        db.prepare_cached("INSERT OR IGNORE INTO origin (photo, path) VALUES (?1, ?2)")?
            .execute(params![photo.0 as i64, origin])?;
        Arc::make_mut(known).insert(photo, origin.into());
    }
    Ok(())
}

/// A photo is new in the library, or in another place.
pub(crate) fn arrived(
    db: &Connection,
    known: &mut Texts,
    folders: &[Folder],
    photo: PhotoId,
    folder: memories_core::FolderId,
    inside: &str,
) -> Result<(), Error> {
    let Some(folder) = folders.iter().find(|f| f.id == folder) else {
        return Ok(());
    };
    let path = format!("{}/{inside}", text(&folder.path).trim_end_matches('/'));
    let sql = "DELETE FROM arrival WHERE path = ?1 RETURNING origin";
    let origin: Option<String> = db
        .prepare_cached(sql)?
        .query_row([path], |r| r.get(0))
        .optional()?;
    match origin {
        Some(origin) => keep(db, known, photo, &origin),
        None => Ok(()),
    }
}

impl Catalog {
    /// Says for files that were copied or moved, each as where it is now and the directory
    /// that it was in.
    pub fn came_from(&self, files: Vec<(PathBuf, PathBuf)>) -> Reply<()> {
        self.command(move |w| {
            let folders = w.state.folders.clone();
            let mut known = w.state.photos.origins.clone();
            for (now, before) in &files {
                let (now, before) = (text(now), text(before));
                // It may have been found already.
                let mut there = None;
                for folder in folders.iter() {
                    let root = format!("{}/", text(&folder.path).trim_end_matches('/'));
                    let Some(inside) = now.strip_prefix(&root) else {
                        continue;
                    };
                    let sql = "SELECT id FROM photo WHERE folder = ?1 AND path = ?2";
                    there =
                        w.db.prepare_cached(sql)?
                            .query_row(params![folder.id.0, inside], |r| r.get::<_, i64>(0))
                            .optional()?;
                    if there.is_some() {
                        break;
                    }
                }
                match there {
                    Some(id) => keep(&w.db, &mut known, PhotoId(id as u64), &before)?,
                    None => {
                        let sql = "INSERT OR REPLACE INTO arrival (path, origin) VALUES (?1, ?2)";
                        w.db.prepare_cached(sql)?.execute([&now, &before])?;
                    }
                }
            }
            if !Arc::ptr_eq(&known, &w.state.photos.origins) {
                Arc::make_mut(&mut w.state.photos).origins = known;
            }
            Ok(())
        })
    }
}
