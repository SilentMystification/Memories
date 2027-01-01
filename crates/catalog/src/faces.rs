//! Faces in photos, and who they are. People are values of the field [`PERSON`], so they are
//! groups like all others: they can be renamed, merged and separated. What the user said about
//! a face belongs to it and is kept, also if another model looks at the photos.
//!
//! The numbers that tell faces apart are in a file of their own, [`FaceNumbers`], because
//! they are many and can be made again.

use crate::fields::Value;
use crate::unions::Union;
use crate::writer::change;
use crate::{Catalog, Columns, Error, Fields, Reply};
use memories_core::PhotoId;
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// The field whose values are people.
pub const PERSON: &str = "Person";

/// A face as a model has found it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoundFace {
    /// Left, top, width and height, in 65535ths of the width and height of the photo.
    pub rect: [u16; 4],
    /// In percent, how sure the model is.
    pub sure: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Face {
    pub photo: PhotoId,
    pub found: FoundFace,
    pub told: FaceTold,
}

/// What the user has said about a face.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FaceTold {
    /// The value that it is, by the number that it had then. It can be part of another one by
    /// now, see [`People::now`].
    pub person: Option<u32>,
    /// Those that it is not.
    pub not: BTreeSet<u32>,
    /// It is no face, or nobody who matters.
    pub ignored: bool,
}

/// All faces, by their number.
pub type Faces = Arc<BTreeMap<u32, Face>>;

/// Which person each number stands for now, after some were merged.
pub struct People(HashMap<u32, u32>);

impl People {
    pub fn new(fields: &Fields) -> Self {
        let mut out = HashMap::new();
        let field = fields.fields.iter().find(|field| field.name == PERSON);
        for value in field.map_or(Vec::new(), |field| fields.values_of(field.id)) {
            out.insert(value.id, value.id);
            let mut open: Vec<&Union> = value.unions.iter().collect();
            while let Some(union) = open.pop() {
                out.insert(union.id, value.id);
                open.extend(&union.inner);
            }
        }
        Self(out)
    }

    /// `None` if that person was deleted.
    pub fn now(&self, person: u32) -> Option<u32> {
        self.0.get(&person).copied()
    }

    /// Who a face is, if the user has said it.
    pub fn of(&self, face: &Face) -> Option<u32> {
        face.told.person.and_then(|person| self.now(person))
    }

    pub fn is_not(&self, face: &Face, person: u32) -> bool {
        face.told
            .not
            .iter()
            .any(|not| self.now(*not) == Some(person))
    }
}

/// Format 27.
pub(crate) fn upgrade(db: &Connection, to: i64) -> Result<(), Error> {
    change(
        db,
        to,
        "CREATE TABLE face (
             -- Not used again, because numbers in another file belong to it.
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
             x INTEGER NOT NULL,
             y INTEGER NOT NULL,
             width INTEGER NOT NULL,
             height INTEGER NOT NULL,
             sure INTEGER NOT NULL,
             -- What the user said. No reference, because people can be merged and separated.
             person INTEGER,
             ignored INTEGER NOT NULL DEFAULT 0
         ) STRICT;
         CREATE INDEX face_photo ON face(photo);
         CREATE TABLE face_not (
             face INTEGER NOT NULL REFERENCES face(id) ON DELETE CASCADE,
             person INTEGER NOT NULL,
             PRIMARY KEY (face, person)
         ) STRICT, WITHOUT ROWID;
         -- Photos that were looked through, and what their file was then.
         CREATE TABLE face_seen (
             photo INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
             source_key INTEGER NOT NULL
         ) STRICT;",
    )?;
    Ok(())
}

pub(crate) fn load(db: &Connection, photos: &mut Columns) -> Result<(), Error> {
    let mut nots: HashMap<u32, BTreeSet<u32>> = HashMap::new();
    let mut select = db.prepare("SELECT face, person FROM face_not")?;
    let mut rows = select.query([])?;
    while let Some(row) = rows.next()? {
        nots.entry(row.get(0)?).or_default().insert(row.get(1)?);
    }
    let sql = "SELECT id, photo, x, y, width, height, sure, person, ignored FROM face";
    let mut select = db.prepare(sql)?;
    let mut rows = select.query([])?;
    let mut all = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let id: u32 = row.get(0)?;
        let photo = PhotoId(row.get::<_, i64>(1)? as u64);
        if photos.position(photo).is_none() {
            continue;
        }
        let face = Face {
            photo,
            found: FoundFace {
                rect: [row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?],
                sure: row.get(6)?,
            },
            told: FaceTold {
                person: row.get(7)?,
                not: nots.remove(&id).unwrap_or_default(),
                ignored: row.get(8)?,
            },
        };
        all.insert(id, face);
    }
    photos.faces = Arc::new(all);
    Ok(())
}

/// The part of both rectangles together that is in both.
fn shared(a: &[u16; 4], b: &[u16; 4]) -> f64 {
    let side = |axis: usize| {
        let [a0, b0] = [a, b].map(|r| r[axis] as f64);
        let [a1, b1] = [a, b].map(|r| r[axis] as f64 + r[axis + 2] as f64);
        (a1.min(b1) - a0.max(b0)).max(0.0)
    };
    let size = |r: &[u16; 4]| r[2] as f64 * r[3] as f64;
    let both = side(0) * side(1);
    both / (size(a) + size(b) - both).max(1.0)
}

/// A photo that nobody has looked for faces in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unseen {
    pub photo: PhotoId,
    pub path: PathBuf,
    pub source_key: u64,
}

impl Unseen {
    /// From the number of a photo, its folder, its path there, and the key of its file.
    pub(crate) fn of(row: &Row) -> rusqlite::Result<Self> {
        let root = PathBuf::from(row.get::<_, String>(1)?);
        Ok(Self {
            photo: PhotoId(row.get::<_, i64>(0)? as u64),
            path: root.join(row.get::<_, String>(2)?),
            source_key: row.get::<_, i64>(3)? as u64,
        })
    }
}

/// What was found in a photo: its number, the key of its file, and the faces.
pub type Looked = (PhotoId, u64, Vec<FoundFace>);

impl Catalog {
    /// Photos to look for faces in, by their number.
    pub fn unseen_faces(&self, after: PhotoId, limit: u32) -> Result<Vec<Unseen>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached(
                "SELECT photo.id, folder.path, photo.path, photo.source_key FROM photo
                 JOIN folder ON folder.id = photo.folder
                 LEFT JOIN face_seen ON face_seen.photo = photo.id
                 WHERE (face_seen.photo IS NULL OR face_seen.source_key != photo.source_key)
                     AND photo.duration = 0 AND NOT missing AND NOT folder.offline
                     AND folder.enabled AND photo.id > ?2
                 ORDER BY photo.id LIMIT ?1",
            )?;
            let rows = select.query_map(params![limit, after.0 as i64], Unseen::of)?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// Stores the faces of photos instead of those known before, and returns their numbers in
    /// the same order. What the user said about a face stays with the one at the same place.
    pub fn set_faces(&self, looked: Vec<Looked>) -> Reply<Vec<Vec<u32>>> {
        self.command(move |w| {
            let mut out = Vec::with_capacity(looked.len());
            let mut all = w.state.photos.faces.clone();
            let known = Arc::make_mut(&mut all);
            let mut of_photo: HashMap<PhotoId, Vec<u32>> = HashMap::new();
            for (id, face) in known.iter() {
                if looked.iter().any(|(photo, ..)| *photo == face.photo) {
                    of_photo.entry(face.photo).or_default().push(*id);
                }
            }
            for (photo, source_key, found) in looked {
                if w.state.photos.position(photo).is_none() {
                    out.push(Vec::new());
                    continue;
                }
                let mut old = of_photo.remove(&photo).unwrap_or_default();
                let mut ids = Vec::with_capacity(found.len());
                for found in found {
                    let near = |id: &u32| {
                        known
                            .get(id)
                            .map_or(0.0, |face| shared(&face.found.rect, &found.rect))
                    };
                    let best = old
                        .iter()
                        .copied()
                        .max_by(|a, b| near(a).total_cmp(&near(b)));
                    let same = best.filter(|id| near(id) > 0.4);
                    let [x, y, width, height] = found.rect;
                    let id = match same {
                        Some(id) => {
                            old.retain(|other| *other != id);
                            w.db.prepare_cached(
                                "UPDATE face SET x = ?1, y = ?2, width = ?3, height = ?4,
                                 sure = ?5 WHERE id = ?6",
                            )?
                            .execute(params![x, y, width, height, found.sure, id])?;
                            if let Some(face) = known.get_mut(&id) {
                                face.found = found;
                            }
                            id
                        }
                        None => {
                            w.db.prepare_cached(
                                "INSERT INTO face (photo, x, y, width, height, sure)
                                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                            )?
                            .execute(params![
                                photo.0 as i64,
                                x,
                                y,
                                width,
                                height,
                                found.sure
                            ])?;
                            let id = w.db.last_insert_rowid() as u32;
                            let told = FaceTold::default();
                            known.insert(id, Face { photo, found, told });
                            id
                        }
                    };
                    ids.push(id);
                }
                // What the user has confirmed stays, although this model does not find it.
                for id in old {
                    if known
                        .get(&id)
                        .is_some_and(|face| face.told.person.is_none())
                    {
                        w.db.prepare_cached("DELETE FROM face WHERE id = ?1")?
                            .execute([id])?;
                        known.remove(&id);
                    }
                }
                w.db.prepare_cached(
                    "INSERT OR REPLACE INTO face_seen (photo, source_key) VALUES (?1, ?2)",
                )?
                .execute(params![photo.0 as i64, source_key as i64])?;
                out.push(ids);
            }
            Arc::make_mut(&mut w.state.photos).faces = all;
            Ok(out)
        })
    }

    /// Replaces what the user said about these faces. Those that are gone are skipped.
    pub fn tell_faces(&self, told: Vec<(u32, FaceTold)>) -> Reply<()> {
        self.command(move |w| {
            let mut all = w.state.photos.faces.clone();
            let known = Arc::make_mut(&mut all);
            for (id, told) in told {
                let Some(face) = known.get_mut(&id) else {
                    continue;
                };
                w.db.prepare_cached("UPDATE face SET person = ?1, ignored = ?2 WHERE id = ?3")?
                    .execute(params![told.person, told.ignored, id])?;
                w.db.prepare_cached("DELETE FROM face_not WHERE face = ?1")?
                    .execute([id])?;
                for person in &told.not {
                    w.db.prepare_cached("INSERT INTO face_not (face, person) VALUES (?1, ?2)")?
                        .execute(params![id, person])?;
                }
                face.told = told;
            }
            Arc::make_mut(&mut w.state.photos).faces = all;
            Ok(())
        })
    }

    /// All photos are looked through again, because another model does it. With `everything`,
    /// all faces are forgotten as well, also what the user said. People stay as groups.
    pub fn forget_faces(&self, everything: bool) -> Reply<()> {
        self.command(move |w| {
            w.db.execute("DELETE FROM face_seen", [])?;
            if everything {
                w.db.execute("DELETE FROM face", [])?;
                Arc::make_mut(&mut w.state.photos).faces = Default::default();
            }
            Ok(())
        })
    }

    /// How many photos were looked through.
    pub fn seen_faces(&self) -> Result<u32, Error> {
        self.query(|db| Ok(db.query_row("SELECT count(*) FROM face_seen", [], |r| r.get(0))?))
    }
}

impl Fields {
    /// The person with this name.
    pub fn person(&self, name: &str) -> Option<&Value> {
        let field = self.fields.iter().find(|field| field.name == PERSON)?;
        self.with_name(field.id, name)
    }
}

/// The numbers of faces, for one model. Everything in it can be made again.
pub struct FaceNumbers {
    db: Mutex<Connection>,
}

impl FaceNumbers {
    pub const FILE: &str = "faces.db";

    /// Numbers of another model are thrown away, because they cannot be compared.
    pub fn open(path: &Path, model: &str) -> Result<Self, Error> {
        crate::or_anew(path, || Self::open_file(path, model))
    }

    fn open_file(path: &Path, model: &str) -> Result<Self, Error> {
        let db = Connection::open(path)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS model (id TEXT PRIMARY KEY) STRICT, WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS numbers (face INTEGER PRIMARY KEY, data BLOB NOT NULL)
                 STRICT;",
        )?;
        let known: Option<String> = db
            .query_row("SELECT id FROM model", [], |r| r.get(0))
            .optional()?;
        if known.as_deref() != Some(model) {
            db.execute_batch("BEGIN; DELETE FROM model; DELETE FROM numbers;")?;
            db.execute("INSERT INTO model (id) VALUES (?1)", [model])?;
            db.execute_batch("COMMIT;")?;
        }
        Ok(Self { db: Mutex::new(db) })
    }

    /// Takes all numbers out of the file, also out of its unused parts.
    pub fn forget(path: &Path) -> Result<(), Error> {
        if !path.exists() {
            return Ok(());
        }
        let db = Connection::open(path)?;
        let any = "SELECT count(*) FROM sqlite_schema WHERE name = 'numbers'";
        if db.query_row(any, [], |r| r.get::<_, u32>(0))? > 0 {
            db.execute_batch("DELETE FROM numbers;")?;
        }
        db.execute_batch("VACUUM;")?;
        db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }

    pub fn put(&self, numbers: &[(u32, Vec<i8>)]) -> Result<(), Error> {
        let mut db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let all = db.transaction()?;
        for (face, numbers) in numbers {
            let data: Vec<u8> = numbers.iter().map(|n| *n as u8).collect();
            all.prepare_cached("INSERT OR REPLACE INTO numbers (face, data) VALUES (?1, ?2)")?
                .execute(params![face, data])?;
        }
        Ok(all.commit()?)
    }

    /// Of all faces, by their number.
    pub fn all(&self) -> Result<HashMap<u32, Vec<i8>>, Error> {
        let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let mut select = db.prepare("SELECT face, data FROM numbers")?;
        let rows = select.query_map([], |r| {
            let data: Vec<u8> = r.get(1)?;
            Ok((r.get(0)?, data.into_iter().map(|n| n as i8).collect()))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Those of faces that are gone.
    pub fn clear_up(&self, known: &BTreeMap<u32, Face>) -> Result<(), Error> {
        let gone: Vec<u32> = {
            let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
            let mut select = db.prepare("SELECT face FROM numbers")?;
            let all = select.query_map([], |r| r.get(0))?;
            let all: Vec<u32> = all.collect::<Result<_, _>>()?;
            all.into_iter()
                .filter(|face| !known.contains_key(face))
                .collect()
        };
        let mut db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let all = db.transaction()?;
        for face in gone {
            all.prepare_cached("DELETE FROM numbers WHERE face = ?1")?
                .execute([face])?;
        }
        Ok(all.commit()?)
    }
}
