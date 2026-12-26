//! Pairs of photos that may be the same picture, and what the user said about them.

use crate::{Catalog, Columns, Error, Reply};
use memories_core::PhotoId;
use rusqlite::{params, Connection};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) const SCHEMA: &str = "
CREATE TABLE pair (
    -- The first one has the lower number.
    a INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    b INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    -- In percent, as the search found it.
    likely INTEGER NOT NULL,
    -- What the user said, if anything: 1 for the same picture, 0 for different ones.
    same INTEGER,
    PRIMARY KEY (a, b)
) STRICT, WITHOUT ROWID;
CREATE INDEX pair_b ON pair(b);
";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    /// In percent.
    pub likely: u8,
    /// What the user said.
    pub same: Option<bool>,
}

/// The lower number comes first.
pub type Pairs = Arc<BTreeMap<(PhotoId, PhotoId), Pair>>;

fn ordered(a: PhotoId, b: PhotoId) -> (PhotoId, PhotoId) {
    (a.min(b), a.max(b))
}

impl Columns {
    /// Whether the user said that two photos are the same picture or not.
    pub fn told_same(&self, a: PhotoId, b: PhotoId) -> Option<bool> {
        self.pairs.get(&ordered(a, b))?.same
    }
}

/// Format 22.
pub(crate) fn upgrade(db: &Connection) -> Result<(), Error> {
    db.execute_batch(&format!(
        "BEGIN; {SCHEMA} PRAGMA user_version = 22; COMMIT;"
    ))?;
    Ok(())
}

pub(crate) fn load(db: &Connection, photos: &mut Columns) -> Result<(), Error> {
    let mut select = db.prepare("SELECT a, b, likely, same FROM pair")?;
    let rows = select.query_map([], |row| {
        let photo = |at: usize| Ok::<_, rusqlite::Error>(PhotoId(row.get::<_, i64>(at)? as u64));
        let pair = Pair {
            likely: row.get::<_, i64>(2)?.clamp(0, 100) as u8,
            same: row.get(3)?,
        };
        Ok(((photo(0)?, photo(1)?), pair))
    })?;
    let mut all = BTreeMap::new();
    for row in rows {
        let ((a, b), pair) = row?;
        if photos.position(a).is_some() && photos.position(b).is_some() {
            all.insert((a, b), pair);
        }
    }
    photos.pairs = Arc::new(all);
    Ok(())
}

impl Catalog {
    /// Remembers what a search has found, instead of what earlier ones did. What the user has
    /// said stays.
    pub fn set_possible(&self, found: Vec<(PhotoId, PhotoId, u8)>) -> Reply<()> {
        self.command(move |w| {
            w.db.execute("DELETE FROM pair WHERE same IS NULL", [])?;
            let mut all = (*w.state.photos.pairs).clone();
            all.retain(|_, pair| pair.same.is_some());
            let sql = "INSERT INTO pair (a, b, likely) VALUES (?1, ?2, ?3)";
            let mut insert = w.db.prepare_cached(sql)?;
            for (a, b, likely) in found {
                let photos = &w.state.photos;
                let there = photos.position(a).is_some() && photos.position(b).is_some();
                let (a, b) = ordered(a, b);
                if a == b || !there || all.contains_key(&(a, b)) {
                    continue;
                }
                insert.execute(params![a.0 as i64, b.0 as i64, likely])?;
                all.insert((a, b), Pair { likely, same: None });
            }
            if all != *w.state.photos.pairs {
                Arc::make_mut(&mut w.state.photos).pairs = Arc::new(all);
            }
            Ok(())
        })
    }

    /// Remembers what the user says about a pair that a search has found, or takes it back.
    pub fn tell_same(&self, a: PhotoId, b: PhotoId, same: Option<bool>) -> Reply<()> {
        self.command(move |w| {
            let (a, b) = ordered(a, b);
            let sql = "UPDATE pair SET same = ?3 WHERE a = ?1 AND b = ?2";
            let mut update = w.db.prepare_cached(sql)?;
            update.execute(params![a.0 as i64, b.0 as i64, same])?;
            let known = w.state.photos.pairs.get(&(a, b));
            if known.is_some_and(|pair| pair.same != same) {
                let photos = Arc::make_mut(&mut w.state.photos);
                if let Some(pair) = Arc::make_mut(&mut photos.pairs).get_mut(&(a, b)) {
                    pair.same = same;
                }
            }
            Ok(())
        })
    }
}
