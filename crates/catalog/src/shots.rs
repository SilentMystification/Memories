//! How photos were exposed, and with which lens.

use crate::{Device, Error};
use memories_core::{PhotoId, Shot};
use rusqlite::{params, Connection, Row};
use std::collections::HashMap;
use std::sync::Arc;

/// Format 23. Photos with a camera are looked at again, because their files say it.
pub(crate) fn upgrade(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "BEGIN;
         CREATE TABLE lens (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE) STRICT;
         -- As in `Shot`. 0 if the file does not say it.
         ALTER TABLE photo ADD COLUMN exposure INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE photo ADD COLUMN aperture INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE photo ADD COLUMN iso INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE photo ADD COLUMN bias INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE photo ADD COLUMN focal INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE photo ADD COLUMN bracket INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE photo ADD COLUMN lens INTEGER REFERENCES lens(id);
         UPDATE photo SET located = 0 WHERE device IS NOT NULL AND duration = 0;
         PRAGMA user_version = 23;
         COMMIT;",
    )?;
    Ok(())
}

pub(crate) fn load(db: &Connection) -> Result<Vec<Device>, Error> {
    let mut select = db.prepare("SELECT id, name FROM lens ORDER BY id")?;
    let lens = |r: &Row| {
        Ok(Device {
            id: r.get(0)?,
            name: r.get(1)?,
        })
    };
    let all = select.query_map([], lens)?.collect::<Result<_, _>>()?;
    Ok(all)
}

/// From six columns, beginning with this one.
pub(crate) fn read(r: &Row, first: usize) -> Result<Shot, rusqlite::Error> {
    let number = |at: usize| r.get::<_, i64>(first + at);
    Ok(Shot {
        time: number(0)? as u32,
        aperture: number(1)? as u16,
        iso: number(2)? as u32,
        bias: number(3)? as i16,
        focal: number(4)? as u16,
        bracket: number(5)? != 0,
    })
}

pub(crate) fn set(db: &Connection, photo: PhotoId, shot: Shot, lens: u32) -> Result<(), Error> {
    let sql = "UPDATE photo SET exposure = ?2, aperture = ?3, iso = ?4, bias = ?5,
                                focal = ?6, bracket = ?7, lens = ?8
               WHERE id = ?1";
    let lens = (lens != 0).then_some(lens);
    let Shot {
        time,
        aperture,
        iso,
        bias,
        focal,
        bracket,
    } = shot;
    let id = photo.0 as i64;
    db.prepare_cached(sql)?
        .execute(params![id, time, aperture, iso, bias, focal, bracket, lens])?;
    Ok(())
}

/// Numbers for the names of lenses.
pub(crate) struct Lenses {
    known: HashMap<String, u32>,
    new: Vec<Device>,
}

impl Lenses {
    pub fn new(known: &[Device]) -> Self {
        let known = known.iter().map(|lens| (lens.name.clone(), lens.id));
        Self {
            known: known.collect(),
            new: Vec::new(),
        }
    }

    pub fn number(&mut self, db: &Connection, name: Option<&str>) -> Result<u32, Error> {
        let Some(name) = name else {
            return Ok(0);
        };
        if let Some(id) = self.known.get(name) {
            return Ok(*id);
        }
        db.prepare_cached("INSERT INTO lens (name) VALUES (?1)")?
            .execute([name])?;
        let id = db.last_insert_rowid() as u32;
        self.known.insert(name.to_owned(), id);
        self.new.push(Device {
            id,
            name: name.to_owned(),
        });
        Ok(id)
    }

    pub fn publish(self, all: &mut Arc<Vec<Device>>) {
        if !self.new.is_empty() {
            Arc::make_mut(all).extend(self.new);
        }
    }
}
