//! Groups that are trips: photos without a location get a place there from the others.
//! The guesses themselves are never stored, only how they are made.

use crate::fields::{Fields, GROUP};
use crate::writer::{change, Reply};
use crate::{Catalog, Error};
use memories_core::PhotoId;
use rusqlite::{params, Connection};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// The finest place that is guessed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Finest {
    City,
    State,
    Country,
}

impl Finest {
    pub const ALL: [Self; 3] = [Self::City, Self::State, Self::Country];
}

/// What makes a trip of a group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trip {
    /// `None` if no places are guessed.
    pub finest: Option<Finest>,
    /// Each [`crate::Device::id`] that tells where the others were, such as a phone and the
    /// camera that gets its places from it. It can be [`crate::NO_DEVICE`], for photos of an
    /// unknown one. Empty if the user has chosen none: then all do that do not disagree.
    pub masters: BTreeSet<u32>,
    /// The user was asked about all photos up to this one, whether they belong to the trip.
    pub asked: Option<PhotoId>,
}

/// Format 34.
pub(crate) fn upgrade(db: &Connection, to: i64) -> Result<(), Error> {
    change(
        db,
        to,
        "CREATE TABLE trip (
             value INTEGER PRIMARY KEY REFERENCES thing(id) ON DELETE CASCADE,
             -- 1 is a city, 2 a state, 3 a country. 0 if no places are guessed.
             finest INTEGER NOT NULL,
             -- The number of a device. NULL if the user has chosen none.
             master INTEGER
         ) STRICT;",
    )?;
    Ok(())
}

/// Format 35: several masters, and which photos the user was asked about.
pub(crate) fn add_masters(db: &Connection, to: i64) -> Result<(), Error> {
    change(
        db,
        to,
        "CREATE TABLE trip_master (
             value INTEGER NOT NULL REFERENCES trip(value) ON DELETE CASCADE,
             -- The number of a device.
             device INTEGER NOT NULL,
             PRIMARY KEY (value, device)
         ) STRICT, WITHOUT ROWID;
         INSERT INTO trip_master SELECT value, master FROM trip WHERE master IS NOT NULL;
         ALTER TABLE trip DROP COLUMN master;
         -- The number of the last photo that the user was asked about.
         ALTER TABLE trip ADD COLUMN asked INTEGER NOT NULL DEFAULT 0;
         UPDATE trip SET asked = (SELECT COALESCE(MAX(id), 0) FROM photo);",
    )?;
    Ok(())
}

pub(crate) fn load(db: &Connection, fields: &mut Fields) -> Result<(), Error> {
    let mut select = db.prepare("SELECT value, finest, asked FROM trip")?;
    let rows = select.query_map([], |r| {
        let finest = r.get::<_, i64>(1)? - 1;
        let finest = usize::try_from(finest).ok();
        let trip = Trip {
            finest: finest.and_then(|at| Finest::ALL.get(at).copied()),
            masters: BTreeSet::new(),
            asked: Some(PhotoId(r.get::<_, i64>(2)? as u64)).filter(|last| last.0 > 0),
        };
        Ok((r.get(0)?, trip))
    })?;
    let mut known = rows.collect::<Result<HashMap<u32, Trip>, _>>()?;
    let mut select = db.prepare("SELECT value, device FROM trip_master")?;
    let mut rows = select.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(trip) = known.get_mut(&row.get(0)?) {
            trip.masters.insert(row.get(1)?);
        }
    }
    for value in fields.values_mut() {
        value.trip = known.remove(&value.id);
    }
    Ok(())
}

pub(crate) fn store(db: &Connection, value: u32, trip: Option<&Trip>) -> Result<(), Error> {
    // With its masters.
    db.execute("DELETE FROM trip WHERE value = ?1", [value])?;
    let Some(trip) = trip else {
        return Ok(());
    };
    let finest = trip.finest.map_or(0, |finest| finest as u8 + 1);
    db.execute(
        "INSERT INTO trip (value, finest, asked) VALUES (?1, ?2, ?3)",
        params![value, finest, trip.asked.map_or(0, |last| last.0 as i64)],
    )?;
    for device in &trip.masters {
        let sql = "INSERT INTO trip_master (value, device) VALUES (?1, ?2)";
        db.execute(sql, [value, *device])?;
    }
    Ok(())
}

impl Catalog {
    /// Makes a trip of a group, or with `None` an ordinary one again.
    pub fn set_trip(&self, value: u32, trip: Option<Trip>) -> Reply<()> {
        self.command(move |w| {
            let known = w.state.fields.value(value).ok_or(Error::NotFound)?;
            if known.field != GROUP {
                return Err(Error::NotFound);
            }
            store(&w.db, value, trip.as_ref())?;
            let fields = Arc::make_mut(&mut w.state.fields);
            if let Some(known) = fields.values_mut().find(|known| known.id == value) {
                known.trip = trip;
            }
            Ok(())
        })
    }
}
