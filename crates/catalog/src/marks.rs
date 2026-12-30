//! How groups are told apart at a glance: each has a number that is its own for good, from
//! which its color follows, and an emblem.
//!
//! They are kept by the number of the value, which no other value ever gets, and stay when a
//! group is deleted or merged. So it is the same again after an undo.

use crate::fields::{Fields, GROUP};
use crate::writer::Reply;
use crate::{Catalog, Error};
use rusqlite::{params, Connection};
use std::collections::HashMap;
use std::sync::Arc;

/// Format 33.
pub(crate) fn upgrade(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "BEGIN;
         -- Has no reference to the thing, because it outlives that.
         CREATE TABLE badge (
             value INTEGER PRIMARY KEY,
             -- From 1.
             number INTEGER NOT NULL UNIQUE,
             -- That the user has chosen, from 1. 0 for the one that follows from the number.
             emblem INTEGER NOT NULL DEFAULT 0
         ) STRICT;
         INSERT INTO badge (value, number)
             SELECT id, ROW_NUMBER() OVER (ORDER BY id) FROM thing WHERE kind = 1 AND field = 1;
         CREATE TRIGGER badge_new AFTER INSERT ON thing WHEN new.kind = 1 AND new.field = 1 BEGIN
             INSERT INTO badge (value, number)
                 SELECT new.id, (SELECT COALESCE(MAX(number), 0) + 1 FROM badge)
                 WHERE NOT EXISTS (SELECT 1 FROM badge WHERE value = new.id);
         END;
         PRAGMA user_version = 33;
         COMMIT;",
    )?;
    Ok(())
}

/// Fills in what is stored for groups.
pub(crate) fn load(db: &Connection, fields: &mut Fields) -> Result<(), Error> {
    let mut select = db.prepare_cached("SELECT value, number, emblem FROM badge")?;
    let rows = select.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
    let known = rows.collect::<Result<HashMap<u32, (u32, u8)>, _>>()?;
    for value in fields.values_mut().filter(|value| value.field == GROUP) {
        if let Some(badge) = known.get(&value.id) {
            (value.number, value.emblem) = *badge;
        }
    }
    Ok(())
}

pub(crate) fn set_emblem(db: &Connection, value: u32, emblem: u8) -> Result<(), Error> {
    let sql = "UPDATE badge SET emblem = ?1 WHERE value = ?2";
    db.execute(sql, params![emblem, value])?;
    Ok(())
}

impl Catalog {
    /// Gives a group an emblem, from 1, or with 0 the one that follows from its number.
    pub fn emblem_value(&self, value: u32, emblem: u8) -> Reply<()> {
        self.command(move |w| {
            let known = w.state.fields.value(value).ok_or(Error::NotFound)?;
            if known.field != GROUP {
                return Err(Error::NotFound);
            }
            set_emblem(&w.db, value, emblem)?;
            let fields = Arc::make_mut(&mut w.state.fields);
            if let Some(known) = fields.values_mut().find(|known| known.id == value) {
                known.emblem = emblem;
            }
            Ok(())
        })
    }
}
