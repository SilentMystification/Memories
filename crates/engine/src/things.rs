//! What can have a keyword besides photos: every group on the screen, such as a day,
//! a camera, a place, or a day of a camera.
//!
//! Stored is what the group stands for and not its photos. So photos that arrive
//! later have the keyword as well, and it does not matter how the library is
//! grouped at the moment.

use memories_catalog::{Snapshot, Value, NO_LOCATION};
use memories_cluster::{Criterion, NO_KEY};
use memories_places::Level;

/// Keys of all photos at some levels, by row.
pub type PlaceKeys = Vec<(Level, Vec<i64>)>;

/// Keywords can be given to groups of keywords. They could go in a circle.
const DEEPEST: u32 = 6;

/// All of these have to be true for a photo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Thing(pub Vec<(Criterion, i64)>);

impl Thing {
    /// The form it is stored in, such as `device=3/day=19877`.
    pub fn text(&self) -> String {
        let parts = self.0.iter();
        let parts: Vec<String> = parts
            .map(|(criterion, key)| format!("{}={key}", criterion.name()))
            .collect();
        parts.join("/")
    }

    /// `None` if a newer version of the program wrote it.
    pub fn parse(text: &str) -> Option<Self> {
        let part = |part: &str| {
            let (name, key) = part.rsplit_once('=')?;
            Some((Criterion::from_name(name)?, key.parse().ok()?))
        };
        text.split('/').map(part).collect::<Option<_>>().map(Self)
    }
}

/// What is known about photos, to tell which of them belong to a thing.
#[derive(Clone, Copy)]
pub(crate) struct Facts<'a> {
    pub snapshot: &'a Snapshot,
    pub places: &'a PlaceKeys,
}

impl Facts<'_> {
    fn holds(&self, thing: &Thing, row: usize, depth: u32) -> bool {
        let photos = &self.snapshot.photos;
        thing.0.iter().all(|&(criterion, key)| match criterion {
            Criterion::Location(level) => {
                let known = self.places.iter().find(|(other, _)| *other == level);
                known.is_some_and(|(_, keys)| keys[row] == key)
            }
            Criterion::Field(field) => {
                let fields = &self.snapshot.fields;
                if key == NO_KEY {
                    let mut values = fields.values.iter().filter(|v| v.field == field);
                    return !values.any(|value| self.has_value(value, row, depth + 1));
                }
                let value = u32::try_from(key).ok().and_then(|id| fields.value(id));
                value.is_some_and(|value| self.has_value(value, row, depth + 1))
            }
            _ => criterion.key(photos.taken[row], photos.device[row], photos.folder[row]) == key,
        })
    }

    fn has_value(&self, value: &Value, row: usize, depth: u32) -> bool {
        let photo = &self.snapshot.photos.id[row];
        value.photos.binary_search(photo).is_ok()
            || depth < DEEPEST
                && value.things.iter().any(|text| {
                    Thing::parse(text).is_some_and(|thing| self.holds(&thing, row, depth))
                })
    }

    /// Whether a photo has a value, by itself or through something it belongs to.
    pub fn has(&self, value: &Value, row: usize) -> bool {
        self.has_value(value, row, 0)
    }

    /// Rows that have a value only through other things, or both ways.
    pub fn through_things(&self, value: &Value) -> Vec<u32> {
        let things = value.things.iter().filter_map(|text| Thing::parse(text));
        let things: Vec<Thing> = things.collect();
        if things.is_empty() {
            return Vec::new();
        }
        let rows = 0..self.snapshot.photos.len();
        let any = |row: &usize| things.iter().any(|thing| self.holds(thing, *row, 0));
        rows.filter(any).map(|row| row as u32).collect()
    }
}

/// Looks up where photos were taken, at the levels that these criteria and the
/// keywords need.
pub(crate) fn place_keys<'a>(
    snapshot: &Snapshot,
    criteria: impl Iterator<Item = &'a Criterion>,
) -> PlaceKeys {
    let values = snapshot.fields.values.iter();
    let things = values.flat_map(|value| value.things.iter());
    let things = things.filter_map(|text| Thing::parse(text));
    let tagged = things.flat_map(|thing| thing.0.into_iter().map(|(criterion, _)| criterion));
    let used = criteria.copied().chain(tagged);
    let mut levels: Vec<Level> = used
        .filter_map(|criterion| match criterion {
            Criterion::Location(level) => Some(level),
            _ => None,
        })
        .collect();
    levels.sort_unstable();
    levels.dedup();
    let locations = &snapshot.photos.location;
    let keys = |level| {
        let keys = memories_places::keys(locations.iter().copied(), level);
        keys.map(|key| key.unwrap_or(NO_KEY)).collect()
    };
    levels
        .into_iter()
        .map(|level| (level, keys(level)))
        .collect()
}

const _: () = assert!(NO_LOCATION[0] == memories_places::NOWHERE[0]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn things_are_stored_as_text() {
        let thing = Thing(vec![
            (Criterion::Device, 3),
            (Criterion::Location(Level::Town), 2_950_159),
            (Criterion::Field(1), NO_KEY),
            (Criterion::Day, -5),
        ]);
        let text = thing.text();
        assert_eq!(
            text,
            format!("device=3/location:town=2950159/field:1={NO_KEY}/day=-5")
        );
        assert_eq!(Thing::parse(&text), Some(thing));
        for text in ["", "day", "day=x", "weather=1", "device=1/"] {
            assert_eq!(Thing::parse(text), None, "{text}");
        }
    }
}
