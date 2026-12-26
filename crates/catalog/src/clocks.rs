//! Corrections for cameras whose clock was wrong. The catalog keeps the time that is in the
//! file of a photo; what is loaded is the corrected one.

use crate::writer::{Catalog, Reply};
use crate::{Error, NO_DATE, NO_DEVICE};
use memories_core::PhotoId;
use rusqlite::{params, Connection, OptionalExtension};
use std::sync::Arc;

pub(crate) const SCHEMA: &str = "
CREATE TABLE clock (
    -- A later one counts more.
    id INTEGER PRIMARY KEY,
    device INTEGER NOT NULL REFERENCES device(id) ON DELETE CASCADE,
    -- In seconds since 1970, as the camera has them, without the last one.
    first INTEGER NOT NULL,
    last INTEGER NOT NULL,
    shift INTEGER NOT NULL
) STRICT;";

/// The clock of a camera was wrong for some time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    /// [`crate::Device::id`]
    pub device: u32,
    /// From when to when, as the camera has it, without the last second.
    pub first: i64,
    pub last: i64,
    /// Seconds to add.
    pub shift: i64,
}

impl Clock {
    /// For everything that a camera has taken.
    pub fn always(device: u32, shift: i64) -> Self {
        Self {
            device,
            first: i64::MIN,
            last: i64::MAX,
            shift,
        }
    }
}

/// When a photo was taken, from what its file says.
pub fn corrected(clocks: &[Clock], device: u32, taken: i64) -> i64 {
    if taken == NO_DATE || device == NO_DEVICE {
        return taken;
    }
    let fits =
        |clock: &&Clock| clock.device == device && (clock.first..clock.last).contains(&taken);
    let found = clocks.iter().rev().find(fits);
    // Never the number that stands for no date.
    found.map_or(taken, |clock| {
        taken.saturating_add(clock.shift).max(NO_DATE + 1)
    })
}

/// Adds a correction. Those that it covers completely are not needed any more.
pub fn with(clocks: &[Clock], new: Clock) -> Vec<Clock> {
    let covered =
        |old: &Clock| old.device == new.device && new.first <= old.first && old.last <= new.last;
    let mut out: Vec<Clock> = clocks.iter().copied().filter(|old| !covered(old)).collect();
    // Without a shift it is only needed to take a part out of another one.
    if new.shift != 0 || out.iter().any(|old| old.device == new.device) {
        out.push(new);
    }
    out
}

pub(crate) fn load(db: &Connection) -> Result<Vec<Clock>, Error> {
    let mut select = db.prepare("SELECT device, first, last, shift FROM clock ORDER BY id")?;
    let rows = select.query_map([], |r| {
        Ok(Clock {
            device: r.get(0)?,
            first: r.get(1)?,
            last: r.get(2)?,
            shift: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Upgrades format 13, which took every clock for right.
pub(crate) fn upgrade(db: &Connection) -> Result<(), Error> {
    db.execute_batch(&format!(
        "BEGIN; {SCHEMA} PRAGMA user_version = 14; COMMIT;"
    ))?;
    Ok(())
}

impl Catalog {
    /// Replaces all corrections. Reads the dates of all photos again, but this is rare.
    pub fn set_clocks(&self, clocks: Arc<Vec<Clock>>) -> Reply<()> {
        self.command(move |w| {
            w.db.execute("DELETE FROM clock", [])?;
            let mut insert = w.db.prepare(
                "INSERT INTO clock (device, first, last, shift) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for clock in clocks.iter() {
                insert.execute(params![clock.device, clock.first, clock.last, clock.shift])?;
            }
            drop(insert);
            let mut new = Vec::new();
            let mut select =
                w.db.prepare("SELECT id, device, taken FROM photo WHERE taken IS NOT NULL")?;
            let mut rows = select.query([])?;
            let known = &w.state.photos;
            while let Some(r) = rows.next()? {
                let device = r.get::<_, Option<u32>>(1)?.unwrap_or(NO_DEVICE);
                let photo = PhotoId(r.get::<_, i64>(0)? as u64);
                // What the user has said about one photo counts more.
                let taken = known.fact(photo).taken;
                let taken = taken.unwrap_or(corrected(&clocks, device, r.get(2)?));
                let row = known.position(photo);
                new.extend(
                    row.filter(|row| known.taken[*row] != taken)
                        .map(|row| (row, taken)),
                );
            }
            drop(rows);
            drop(select);
            if !new.is_empty() {
                let photos = Arc::make_mut(&mut w.state.photos);
                new.into_iter()
                    .for_each(|(row, taken)| photos.taken.set(row, taken));
            }
            w.state.clocks = clocks;
            Ok(())
        })
    }

    /// What the file of a photo says about when it was taken. Reads the disk.
    pub fn original_taken(&self, photo: PhotoId) -> Result<Option<i64>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached("SELECT taken FROM photo WHERE id = ?1")?;
            let found = select
                .query_row([photo.0 as i64], |r| r.get(0))
                .optional()?;
            Ok(found.flatten())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_correction_that_fits_counts() {
        let day = Clock {
            device: 1,
            first: 100,
            last: 200,
            shift: 7,
        };
        let all = with(&with(&[], Clock::always(1, 50)), day);
        let at = |device, taken| corrected(&all, device, taken);
        assert_eq!(
            [at(1, 99), at(1, 100), at(1, 199), at(1, 200)],
            [149, 107, 206, 250]
        );
        assert_eq!(at(2, 100), 100, "another camera");
        assert_eq!(at(1, NO_DATE), NO_DATE);
        assert_eq!(at(NO_DEVICE, 100), 100);
        assert_eq!(
            corrected(&[Clock::always(1, -5)], 1, NO_DATE + 1),
            NO_DATE + 1
        );
    }

    #[test]
    fn what_is_covered_goes() {
        let day = Clock {
            device: 1,
            first: 100,
            last: 200,
            shift: 7,
        };
        let other = Clock::always(2, 3);
        let all = with(&with(&[], other), day);
        assert_eq!(
            with(&all, Clock::always(1, 5)),
            [other, Clock::always(1, 5)]
        );
        // Back to what the camera says, for all and for a part.
        assert_eq!(with(&all, Clock::always(1, 0)), [other]);
        let part = Clock { shift: 0, ..day };
        assert_eq!(with(&[Clock::always(1, 5)], part).len(), 2);
        assert_eq!(corrected(&with(&[Clock::always(1, 5)], part), 1, 150), 150);
    }
}
