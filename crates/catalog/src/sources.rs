//! Other programs that say something about photos, such as Lightroom, and what each has
//! said. Without that, a change there could not be told from one that the user made here.

use crate::fields::cleaned;
use crate::writer::{Catalog, Reply, Writer};
use crate::Error;
use memories_core::PhotoId;
use rusqlite::{params, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub(crate) const SCHEMA: &str = "
CREATE TABLE source (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL UNIQUE,
    -- Followed until the user ends that. Otherwise it goes after it was read once.
    linked INTEGER NOT NULL,
    -- Folders it has named so far, one per line.
    roots TEXT NOT NULL DEFAULT '',
    -- Of the file when it was read. Empty before that.
    stamp TEXT NOT NULL DEFAULT ''
) STRICT;
-- Names and not values, because the user may rename or delete those.
CREATE TABLE given (
    id INTEGER PRIMARY KEY,
    source INTEGER NOT NULL REFERENCES source(id) ON DELETE CASCADE,
    field TEXT NOT NULL COLLATE NOCASE,
    value TEXT NOT NULL COLLATE NOCASE,
    UNIQUE (source, field, value)
) STRICT;
CREATE TABLE given_photo (
    given INTEGER NOT NULL REFERENCES given(id) ON DELETE CASCADE,
    photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    PRIMARY KEY (given, photo)
) STRICT, WITHOUT ROWID;
CREATE INDEX given_photo_photo ON given_photo(photo);
";

/// A catalog of another program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: u32,
    pub path: PathBuf,
    pub linked: bool,
    /// Folders it has named so far.
    pub roots: Vec<String>,
    /// Of the file when it was read. Empty before that.
    pub stamp: String,
}

/// A value and the photos that have it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Given {
    pub field: String,
    pub value: String,
    pub photos: Vec<PhotoId>,
}

/// Names as the database compares them.
type Key = (String, String);

fn key(field: &str, value: &str) -> Key {
    (field.to_ascii_lowercase(), value.to_ascii_lowercase())
}

impl Catalog {
    pub fn sources(&self) -> Result<Vec<Source>, Error> {
        self.query(|db| {
            let sql = "SELECT id, path, linked, roots, stamp FROM source ORDER BY id";
            let mut select = db.prepare_cached(sql)?;
            let rows = select.query_map([], |r| {
                let lines = |text: String| text.lines().map(str::to_owned).collect();
                Ok(Source {
                    id: r.get(0)?,
                    path: r.get::<_, String>(1)?.into(),
                    linked: r.get(2)?,
                    roots: lines(r.get(3)?),
                    stamp: r.get(4)?,
                })
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// Adds one, or has one that is known read again.
    pub fn add_source(&self, path: PathBuf, linked: bool) -> Reply<u32> {
        self.command(move |w| {
            let path = crate::writer::unicode(&path)?;
            let sql = "INSERT INTO source (path, linked) VALUES (?1, ?2)
                       ON CONFLICT (path) DO UPDATE SET linked = ?2, stamp = '' RETURNING id";
            Ok(w.db.query_row(sql, params![path, linked], |r| r.get(0))?)
        })
    }

    /// Forgets one. What it has given stays.
    pub fn remove_source(&self, id: u32) -> Reply<()> {
        self.command(move |w| {
            w.db.execute("DELETE FROM source WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    pub fn set_source_roots(&self, id: u32, roots: Vec<String>) -> Reply<()> {
        self.command(move |w| {
            let sql = "UPDATE source SET roots = ?1 WHERE id = ?2";
            w.db.execute(sql, params![roots.join("\n"), id])?;
            Ok(())
        })
    }

    /// Takes over what is new in a source since the last time, and takes away what is gone
    /// from it. `seen` are the photos that it knows. Others stay as they are.
    ///
    /// What the user has done here is kept: a value that was taken away does not come
    /// back, and stars that were given here are not replaced. Returns how many photos
    /// have changed.
    pub fn apply_source(
        &self,
        id: u32,
        seen: Vec<PhotoId>,
        given: Vec<Given>,
        stamp: String,
    ) -> Reply<usize> {
        self.command(move |w| {
            let sql = "SELECT id FROM source WHERE id = ?1";
            let known: Option<u32> = w.db.query_row(sql, [id], |r| r.get(0)).optional()?;
            known.ok_or(Error::NotFound)?;
            w.or_as_before(|w| {
                let changed = w.apply_source(id, &seen.into_iter().collect(), given)?;
                let sql = "UPDATE source SET stamp = ?1 WHERE id = ?2";
                w.db.execute(sql, params![stamp, id])?;
                Ok(changed)
            })
        })
    }
}

impl Writer {
    /// What a source has given so far, by name.
    fn given(&self, source: u32) -> Result<HashMap<Key, (i64, HashSet<PhotoId>)>, Error> {
        let sql = "SELECT id, field, value FROM given WHERE source = ?1";
        let mut select = self.db.prepare_cached(sql)?;
        let mut rows = select.query([source])?;
        let mut out = HashMap::new();
        let mut numbers = HashMap::new();
        while let Some(r) = rows.next()? {
            let (id, field, value): (i64, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
            let key = key(&field, &value);
            numbers.insert(id, key.clone());
            out.insert(key, (id, HashSet::new()));
        }
        let sql = "SELECT given, photo FROM given_photo
                   WHERE given IN (SELECT id FROM given WHERE source = ?1)";
        let mut select = self.db.prepare_cached(sql)?;
        let mut rows = select.query([source])?;
        while let Some(r) = rows.next()? {
            let known = numbers.get(&r.get(0)?).and_then(|key| out.get_mut(key));
            if let Some((_, photos)) = known {
                photos.insert(PhotoId(r.get::<_, i64>(1)? as u64));
            }
        }
        Ok(out)
    }

    fn apply_source(
        &mut self,
        source: u32,
        seen: &HashSet<PhotoId>,
        given: Vec<Given>,
    ) -> Result<usize, Error> {
        let old = self.given(source)?;
        // Names that are the same here can be different ones there.
        let mut new: HashMap<Key, (String, String, HashSet<PhotoId>)> = HashMap::new();
        for Given {
            field,
            value,
            photos,
        } in given
        {
            let Some((field, value)) = cleaned(&field).zip(cleaned(&value)) else {
                continue;
            };
            let entry = new.entry(key(&field, &value));
            let entry = entry.or_insert((field, value, HashSet::new()));
            entry.2.extend(photos);
        }
        let mut changed: HashSet<PhotoId> = HashSet::new();

        // First what is gone. That makes room for other stars.
        for (name, (id, photos)) in &old {
            let kept = new.get(name).map(|(_, _, photos)| photos);
            let gone = photos.iter().filter(|photo| seen.contains(photo));
            let mut gone: Vec<PhotoId> = gone
                .filter(|photo| !kept.is_some_and(|kept| kept.contains(photo)))
                .copied()
                .collect();
            gone.sort_unstable();
            if gone.is_empty() {
                continue;
            }
            let fields = &self.state.fields;
            let field = fields
                .fields
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case(&name.0));
            if let Some(value) = field.and_then(|field| fields.with_name(field.id, &name.1)) {
                let has = |photo: &&PhotoId| value.photos.binary_search(photo).is_ok();
                changed.extend(gone.iter().filter(has));
                let value = value.id;
                self.unassign(&gone, value)?;
            }
            let sql = "DELETE FROM given_photo WHERE given = ?1 AND photo = ?2";
            let mut forget = self.db.prepare_cached(sql)?;
            for photo in gone {
                forget.execute(params![id, photo.0 as i64])?;
            }
        }

        let mut names: Vec<Key> = new.keys().cloned().collect();
        // New groups and keywords get their numbers in the order of their names.
        names.sort_unstable();
        for name in names {
            let Some((field, value, photos)) = new.remove(&name) else {
                continue;
            };
            let known = old.get(&name);
            let is_known = |photo: &PhotoId| known.is_some_and(|(_, old)| old.contains(photo));
            let mut photos: Vec<PhotoId> = photos
                .into_iter()
                .filter(|photo| !is_known(photo))
                .collect();
            if photos.is_empty() {
                continue;
            }
            photos.sort_unstable();
            let sql = "INSERT OR IGNORE INTO given (source, field, value) VALUES (?1, ?2, ?3)";
            self.db.execute(sql, params![source, field, value])?;
            let sql = "SELECT id FROM given WHERE source = ?1 AND field = ?2 AND value = ?3";
            let names = params![source, field, value];
            let id: i64 = self.db.query_row(sql, names, |r| r.get(0))?;
            let mut note = self.db.prepare_cached(
                "INSERT OR IGNORE INTO given_photo (given, photo)
                 SELECT ?1, id FROM photo WHERE id = ?2",
            )?;
            for photo in &photos {
                note.execute(params![id, photo.0 as i64])?;
            }
            drop(note);

            // The user's own stars stay, and so does what has it already.
            let fields = &self.state.fields;
            let all = fields.fields.iter();
            let here = all.clone().find(|f| f.name.eq_ignore_ascii_case(&field));
            if let Some(here) = here {
                let same = |name: &str| name.eq_ignore_ascii_case(&value);
                let mut taken: HashSet<PhotoId> = HashSet::new();
                for other in fields.values.iter().filter(|other| other.field == here.id) {
                    if here.exclusive || same(&other.name) {
                        taken.extend(other.photos.iter());
                    }
                }
                photos.retain(|photo| !taken.contains(photo));
            }
            if !photos.is_empty() {
                self.assign(&photos, field, value)?;
                changed.extend(photos);
            }
        }
        Ok(changed.len())
    }
}
