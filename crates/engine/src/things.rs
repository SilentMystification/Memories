//! What can have a keyword besides photos: every group on the screen, such as a day,
//! a camera, a place, or a day of a camera.
//!
//! Stored is what the group stands for and not its photos. So photos that arrive
//! later have the keyword as well, and it does not matter how the library is
//! grouped at the moment.

use crate::scene::rows_of;
use crate::search::Files;
use crate::trips::Trips;
use memories_catalog::fields::DEVICE_NAME;
use memories_catalog::{By, Clause, Snapshot, Thing, Value, NO_LOCATION};
use memories_cluster::{Criterion, NO_KEY};
use memories_places::Level;
use std::collections::HashMap;

/// Keys of all photos at some levels, by row.
pub type PlaceKeys = Vec<(Level, Vec<i64>)>;

/// Rows that saved searches find, by the value that holds them. Sorted.
pub type Searches = HashMap<u32, Vec<u32>>;

/// Keywords can be given to groups of keywords. They could go in a circle.
const DEEPEST: u32 = 6;

/// What a group on the screen stands for: all of these have to be true for a photo. The
/// catalog has it as [`Thing::Group`], with names for the criteria.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spot(pub(crate) Vec<(Criterion, i64)>);

impl Spot {
    pub fn thing(&self) -> Thing {
        let clauses = self.0.iter().map(|&(criterion, key)| Clause {
            by: match criterion {
                Criterion::Field(id) => By::Field(id),
                other => By::Other(other.name().into()),
            },
            key,
        });
        Thing::Group(clauses.collect())
    }

    /// `None` if it is something else, or a newer version of the program wrote it.
    pub fn of(thing: &Thing) -> Option<Self> {
        let Thing::Group(clauses) = thing else {
            return None;
        };
        let clause = |clause: &Clause| {
            let criterion = match &clause.by {
                By::Field(id) => Criterion::Field(*id),
                By::Other(name) => Criterion::from_name(name)?,
            };
            Some((criterion, clause.key))
        };
        clauses.iter().map(clause).collect::<Option<_>>().map(Self)
    }
}

/// The groups that have each value, by its number. Read once, and then used for every
/// photo.
pub type Spots = HashMap<u32, Vec<Spot>>;

pub(crate) fn spots(snapshot: &Snapshot) -> Spots {
    let values = snapshot.fields.values.iter();
    let with = values.map(|value| (value.id, value.things.iter().filter_map(Spot::of)));
    let with = with.map(|(value, spots)| (value, spots.collect::<Vec<_>>()));
    with.filter(|(_, spots)| !spots.is_empty()).collect()
}

/// What is known about photos, to tell which of them belong to a thing.
#[derive(Clone, Copy)]
pub(crate) struct Facts<'a> {
    pub snapshot: &'a Snapshot,
    pub words: &'a crate::reading::Words,
    pub places: &'a PlaceKeys,
    pub searches: &'a Searches,
    pub trips: &'a Trips,
    pub spots: &'a Spots,
    /// In days since 1970, where the computer is.
    pub today: i64,
}

impl Facts<'_> {
    fn holds(&self, spot: &Spot, row: usize, depth: u32) -> bool {
        let photos = &self.snapshot.photos;
        spot.0.iter().all(|&(criterion, key)| match criterion {
            Criterion::Location(level) => {
                let known = self.places.iter().find(|(other, _)| *other == level);
                known.is_some_and(|(_, keys)| keys[row] == key)
            }
            Criterion::Trip => self.trips.key(photos.taken[row]) == key,
            // Never part of a spot: see `Scene::thing`.
            Criterion::Inner(..) => true,
            Criterion::Import => Criterion::import_key(photos.import[row]) == key,
            Criterion::Field(field) => {
                let fields = &self.snapshot.fields;
                if key == NO_KEY {
                    let mut values = fields.values.iter().filter(|v| v.field == field);
                    return !values.any(|value| self.has_value(value, row, depth + 1));
                }
                let value = u32::try_from(key).ok().and_then(|id| fields.value(id));
                value.is_some_and(|value| self.has_value(value, row, depth + 1))
            }
            _ if criterion.is_created() => {
                let at = photos.created[row];
                criterion.key(at, photos.device[row], photos.folder[row]) == key
            }
            // Keys of before are those of a folder of the library, with all that is in it.
            Criterion::Folder if key & memories_catalog::DIRECTORY != 0 => {
                photos.directory[row] == key
            }
            Criterion::Device => {
                let device = device_of(self.snapshot, row);
                criterion.key(photos.taken[row], device, photos.folder[row]) == key
            }
            _ => criterion.key(photos.taken[row], photos.device[row], photos.folder[row]) == key,
        })
    }

    fn has_value(&self, value: &Value, row: usize, depth: u32) -> bool {
        let photo = &self.snapshot.photos.id[row];
        let found = || self.searches.get(&value.id);
        value.photos.binary_search(photo).is_ok()
            || found().is_some_and(|rows| rows.binary_search(&(row as u32)).is_ok())
            || depth < DEEPEST
                && self
                    .spots_of(value)
                    .iter()
                    .any(|spot| self.holds(spot, row, depth))
    }

    fn spots_of(&self, value: &Value) -> &[Spot] {
        self.spots.get(&value.id).map_or(&[], Vec::as_slice)
    }

    /// Whether a photo has a value, by itself or through something it belongs to.
    pub fn has(&self, value: &Value, row: usize) -> bool {
        self.has_value(value, row, 0)
    }

    /// Rows that have a value, by themselves or through what they belong to. Not
    /// sorted, and can repeat.
    pub fn rows<'b>(&'b self, value: &'b Value) -> impl Iterator<Item = u32> + 'b {
        let own = rows_of(&self.snapshot.photos.id, &value.photos);
        let found = self.searches.get(&value.id).into_iter().flatten();
        own.chain(found.copied()).chain(self.through_things(value))
    }

    /// Rows that have a value only through other things, or both ways.
    fn through_things(&self, value: &Value) -> Vec<u32> {
        let spots = self.spots_of(value);
        if spots.is_empty() {
            return Vec::new();
        }
        let rows = 0..self.snapshot.photos.len();
        let any = |row: &usize| spots.iter().any(|spot| self.holds(spot, *row, 0));
        rows.filter(any).map(|row| row as u32).collect()
    }
}

/// Set in the device of a photo that the user has given a device name, beside the number
/// of that name, so that grouping by device puts it under the name.
pub(crate) const NAMED: u32 = 1 << 31;

/// The names of devices that the user has given, each with its number.
fn device_names(snapshot: &Snapshot) -> impl Iterator<Item = &Value> {
    let fields = &snapshot.fields;
    let own = fields.fields.iter().find(|f| f.name == DEVICE_NAME);
    let field = own.map(|field| field.id);
    let values = fields.values.iter();
    values.filter(move |value| Some(value.field) == field)
}

/// The device of a photo as groups see it: a name that the user has given says more
/// than what the file says.
fn device_of(snapshot: &Snapshot, row: usize) -> u32 {
    let photo = snapshot.photos.id[row];
    let mut names = device_names(snapshot);
    let named = names.find(|value| value.photos.binary_search(&photo).is_ok());
    named.map_or(snapshot.photos.device[row], |value| NAMED | value.id)
}

/// The same for all photos. `None` if no photo has a name, and the files say all.
/// `best` leads from the other files of a picture to the one that is shown.
pub(crate) fn named_devices(snapshot: &Snapshot, best: &HashMap<u32, u32>) -> Option<Vec<u32>> {
    let mut names = device_names(snapshot)
        .filter(|value| !value.photos.is_empty())
        .peekable();
    names.peek()?;
    let mut devices = snapshot.photos.device.to_vec();
    for value in names {
        for row in rows_of(&snapshot.photos.id, &value.photos) {
            let row = best.get(&row).copied().unwrap_or(row);
            devices[row as usize] = NAMED | value.id;
        }
    }
    Some(devices)
}

/// What the saved searches find. They do not look into other saved searches, which
/// could go in a circle.
pub(crate) fn run_searches(facts: Facts, files: Files) -> Searches {
    let mut out = Searches::new();
    for value in &facts.snapshot.fields.values {
        let mut texts = value.things.iter().filter_map(|thing| match thing {
            Thing::Search(words) => Some(words.as_str()),
            Thing::Group(_) => None,
        });
        let Some(first) = texts.next() else { continue };
        let mut found = crate::search::find(facts, files, first).rows;
        for text in texts {
            let other = crate::search::find(facts, files, text).rows;
            found.iter_mut().zip(other).for_each(|(a, b)| *a |= b);
        }
        let rows = found.iter().enumerate().filter(|(_, found)| **found);
        out.insert(value.id, rows.map(|(row, _)| row as u32).collect());
    }
    out
}

/// Criteria of the groups that have values.
fn of_spots(spots: &Spots) -> impl Iterator<Item = Criterion> + '_ {
    let clauses = spots.values().flatten().flat_map(|spot| &spot.0);
    clauses.map(|(criterion, _)| *criterion)
}

/// Whether trips have to be found.
pub(crate) fn needs_trips<'a>(
    spots: &Spots,
    criteria: impl Iterator<Item = &'a Criterion>,
) -> bool {
    let mut all = criteria.copied().chain(of_spots(spots));
    all.any(|criterion| criterion == Criterion::Trip)
}

/// Looks up where photos were taken, at the levels that these criteria and the
/// keywords need.
pub(crate) fn place_keys<'a>(
    snapshot: &Snapshot,
    spots: &Spots,
    criteria: impl Iterator<Item = &'a Criterion>,
) -> PlaceKeys {
    let used = criteria.copied().chain(of_spots(spots));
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
    fn groups_are_stored_by_names() {
        let spot = Spot(vec![
            (Criterion::Device, 3),
            (Criterion::Location(Level::Town), 2_950_159),
            (Criterion::Field(1), NO_KEY),
            (Criterion::Day, -5),
        ]);
        let thing = spot.thing();
        assert_eq!(Spot::of(&thing), Some(spot));
        let clause = |by| Clause { by, key: 7 };
        let named = |name: &str| clause(By::Other(name.into()));
        assert_eq!(thing, spot_of(&thing).thing());
        for other in [
            Thing::Search("day".into()),
            Thing::Group(vec![named("day"), named("weather")]),
        ] {
            assert_eq!(Spot::of(&other), None);
        }
    }

    fn spot_of(thing: &Thing) -> Spot {
        Spot::of(thing).unwrap()
    }
}
