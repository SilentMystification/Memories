//! What the user says about photos whose files do not say it: with which camera a photo was
//! taken, when and where. The files stay as they are, and so does what they say: it is in the table
//! `photo`, and comes back when this is taken away.

use crate::clocks::corrected;
use crate::writer::change;
use crate::{Catalog, Columns, Device, Error, Reply, NO_DATE, NO_DEVICE, NO_LOCATION};
use memories_core::PhotoId;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) const SCHEMA: &str = "
CREATE TABLE fact (
    photo INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
    device INTEGER REFERENCES device(id),
    -- As the clock where it was taken showed it, in seconds since 1970.
    taken INTEGER
) STRICT;
";

/// `None` for what the file knows best.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fact {
    /// See [`crate::Device::id`].
    pub device: Option<u32>,
    pub taken: Option<i64>,
    /// See [`crate::Snapshot::lenses`].
    pub lens: Option<u32>,
    /// See [`Columns::location`].
    pub place: Option<[i32; 2]>,
}

pub type Facts = Arc<BTreeMap<PhotoId, Fact>>;

impl Columns {
    /// What the user has said about a photo.
    pub fn fact(&self, photo: PhotoId) -> Fact {
        self.facts.get(&photo).copied().unwrap_or_default()
    }
}

pub(crate) fn upgrade(db: &Connection, to: i64) -> Result<(), Error> {
    change(db, to, SCHEMA)?;
    Ok(())
}

/// Format 36.
pub(crate) fn add_places(db: &Connection, to: i64) -> Result<(), Error> {
    let sql = "ALTER TABLE fact ADD COLUMN latitude INTEGER;
         ALTER TABLE fact ADD COLUMN longitude INTEGER;";
    change(db, to, sql)
}

fn place_of(row: &rusqlite::Row, first: usize) -> rusqlite::Result<Option<[i32; 2]>> {
    let both = row.get::<_, Option<i32>>(first)?.zip(row.get(first + 1)?);
    Ok(both.map(|(latitude, longitude)| [latitude, longitude]))
}

pub(crate) fn load(db: &Connection, photos: &mut Columns) -> Result<(), Error> {
    let mut select =
        db.prepare("SELECT photo, device, taken, lens, latitude, longitude FROM fact")?;
    let mut rows = select.query([])?;
    let mut all = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let photo = PhotoId(row.get::<_, i64>(0)? as u64);
        let fact = Fact {
            device: row.get(1)?,
            taken: row.get(2)?,
            lens: row.get(3)?,
            place: place_of(row, 4)?,
        };
        if let Some(at) = photos.position(photo) {
            photos
                .device
                .set(at, fact.device.unwrap_or(photos.device[at]));
            photos.taken.set(at, fact.taken.unwrap_or(photos.taken[at]));
            photos.lens.set(at, fact.lens.unwrap_or(photos.lens[at]));
            photos
                .location
                .set(at, fact.place.unwrap_or(photos.location[at]));
            all.insert(photo, fact);
        }
    }
    photos.facts = Arc::new(all);
    Ok(())
}

impl Catalog {
    /// The number of a camera with this name, which can be a new one.
    pub fn device(&self, name: String) -> Reply<u32> {
        self.command(move |w| {
            let sql = "SELECT id FROM device WHERE name = ?1";
            let known =
                w.db.prepare_cached(sql)?
                    .query_row([&name], |r| r.get(0))
                    .optional()?;
            if let Some(id) = known {
                return Ok(id);
            }
            w.db.execute("INSERT INTO device (name) VALUES (?1)", [&name])?;
            let id = w.db.last_insert_rowid() as u32;
            Arc::make_mut(&mut w.state.devices).push(Device { id, name });
            Ok(id)
        })
    }

    /// Replaces what the user has said about these photos. Those that are gone are skipped.
    pub fn set_facts(&self, facts: Vec<(PhotoId, Fact)>) -> Reply<()> {
        self.command(move |w| {
            let mut select = w.db.prepare_cached(
                "SELECT device, taken, lens, latitude, longitude FROM photo WHERE id = ?1",
            )?;
            let mut insert = w.db.prepare_cached(
                "INSERT OR REPLACE INTO fact (photo, device, taken, lens, latitude, longitude)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            let mut delete = w.db.prepare_cached("DELETE FROM fact WHERE photo = ?1")?;
            let mut done = Vec::with_capacity(facts.len());
            for (photo, fact) in facts {
                let id = photo.0 as i64;
                let own = select
                    .query_row([id], |r| {
                        let lens = r.get::<_, Option<u32>>(2)?.unwrap_or(0);
                        Ok((
                            r.get::<_, Option<u32>>(0)?,
                            r.get(1)?,
                            lens,
                            place_of(r, 3)?,
                        ))
                    })
                    .optional()?;
                let Some((device, taken, lens, place)) = own else {
                    continue;
                };
                let [latitude, longitude] = [0, 1].map(|i| fact.place.map(|at| at[i]));
                let said = params![id, fact.device, fact.taken, fact.lens, latitude, longitude];
                match fact == Fact::default() {
                    true => delete.execute([id])?,
                    false => insert.execute(said)?,
                };
                let device = device.unwrap_or(NO_DEVICE);
                let taken: Option<i64> = taken;
                let taken = corrected(&w.state.clocks, device, taken.unwrap_or(NO_DATE));
                done.push((photo, fact, device, taken, lens, place));
            }
            let photos = Arc::make_mut(&mut w.state.photos);
            let all = Arc::make_mut(&mut photos.facts);
            for (photo, fact, ..) in &done {
                match *fact == Fact::default() {
                    true => all.remove(photo),
                    false => all.insert(*photo, *fact),
                };
            }
            for (photo, fact, device, taken, lens, place) in done {
                if let Some(at) = photos.position(photo) {
                    photos.device.set(at, fact.device.unwrap_or(device));
                    photos.taken.set(at, fact.taken.unwrap_or(taken));
                    photos.lens.set(at, fact.lens.unwrap_or(lens));
                    let place = fact.place.or(place).unwrap_or(NO_LOCATION);
                    photos.location.set(at, place);
                }
            }
            Ok(())
        })
    }
}
