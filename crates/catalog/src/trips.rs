//! Groups that are trips: photos without a location get a place there from the others.
//! The guesses themselves are never stored, only how they are made.

use crate::fields::{Fields, GROUP};
use crate::writer::{change, Reply};
use crate::{Catalog, Error};
use rusqlite::{params, Connection};
use std::collections::HashMap;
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Trip {
    /// `None` if no places are guessed.
    pub finest: Option<Finest>,
    /// The [`crate::Device::id`] that tells where the others were, if several disagree. It can
    /// be [`crate::NO_DEVICE`], for photos of an unknown one.
    pub master: Option<u32>,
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

pub(crate) fn load(db: &Connection, fields: &mut Fields) -> Result<(), Error> {
    let mut select = db.prepare("SELECT value, finest, master FROM trip")?;
    let rows = select.query_map([], |r| {
        let finest = r.get::<_, i64>(1)? - 1;
        let finest = usize::try_from(finest).ok();
        let trip = Trip {
            finest: finest.and_then(|at| Finest::ALL.get(at).copied()),
            master: r.get(2)?,
        };
        Ok((r.get(0)?, trip))
    })?;
    let known = rows.collect::<Result<HashMap<u32, Trip>, _>>()?;
    for value in fields.values_mut() {
        value.trip = known.get(&value.id).copied();
    }
    Ok(())
}

pub(crate) fn store(db: &Connection, value: u32, trip: Option<Trip>) -> Result<(), Error> {
    match trip {
        None => db.execute("DELETE FROM trip WHERE value = ?1", [value])?,
        Some(trip) => db.execute(
            "INSERT OR REPLACE INTO trip (value, finest, master) VALUES (?1, ?2, ?3)",
            params![value, trip.finest.map_or(0, |f| f as u8 + 1), trip.master],
        )?,
    };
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
            store(&w.db, value, trip)?;
            let fields = Arc::make_mut(&mut w.state.fields);
            if let Some(known) = fields.values_mut().find(|known| known.id == value) {
                known.trip = trip;
            }
            Ok(())
        })
    }
}
