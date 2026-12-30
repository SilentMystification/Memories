//! Trips that the user has made of groups. Phones know where they are and most cameras do not,
//! so a photo without a location gets that of the one that is nearest in time.
//!
//! A guess is only as fine as the time between the two allows, and as the user wants it for the
//! trip. Two devices that were far apart at the same time belong to two people: nothing is
//! guessed from either of them until the user says which one counts, the master. It only decides
//! about photos without a location.

use memories_catalog::{Columns, Finest, Snapshot, Value, NO_DATE, NO_LOCATION};
use memories_cluster::Level;
use memories_places::kilometers;
use std::collections::{BTreeMap, HashMap};

const HOUR: i64 = 3600;
/// How long before or after a photo somebody is still in the same city, state and country.
const REACH: [(Finest, i64); 3] = [
    (Finest::City, 3 * HOUR),
    (Finest::State, 12 * HOUR),
    (Finest::Country, 48 * HOUR),
];
/// Two devices are compared if their photos are not further apart in time.
const TOGETHER: i64 = HOUR;
/// Nobody gets this far away meanwhile: at once, and for each hour. Not in a plane, where
/// phones are switched off.
const APART_KM: f64 = 50.0;
const APART_KM_PER_HOUR: f64 = 150.0;

/// A device with photos in a trip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TripDevice {
    /// [`memories_catalog::Device::id`], or [`memories_catalog::NO_DEVICE`].
    pub device: u32,
    pub photos: usize,
    /// Those whose files say where they were taken.
    pub located: usize,
    /// Its first and last photo, if there are any with a time.
    pub times: Option<(i64, i64)>,
}

/// Two devices were in different places at the same time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TripConflict {
    /// The smaller number first.
    pub devices: [u32; 2],
    /// When and where that was for the first time, in the same order.
    pub times: [i64; 2],
    pub places: [[i32; 2]; 2],
}

/// What a trip consists of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AboutTrip {
    /// The one with the most photos first.
    pub devices: Vec<TripDevice>,
    /// Also those that a master has decided.
    pub conflicts: Vec<TripConflict>,
    /// Photos with a guessed place, and those that nothing is known about.
    pub guessed: usize,
    pub unknown: usize,
}

/// A photo whose file says where it was taken.
#[derive(Clone, Copy)]
struct Sample {
    taken: i64,
    device: u32,
    at: [i32; 2],
}

/// In the order of their times.
fn samples(photos: &Columns, rows: &[usize]) -> Vec<Sample> {
    let known = rows.iter().filter(|&&row| {
        photos.location[row] != NO_LOCATION
            && photos.taken[row] != NO_DATE
            && !photos.guessed.contains_key(&photos.id[row])
    });
    let mut out: Vec<Sample> = known
        .map(|&row| Sample {
            taken: photos.taken[row],
            device: photos.device[row],
            at: photos.location[row],
        })
        .collect();
    out.sort_by_key(|sample| (sample.taken, sample.device, sample.at));
    out
}

fn conflicts(samples: &[Sample]) -> Vec<TripConflict> {
    let mut found: BTreeMap<[u32; 2], TripConflict> = BTreeMap::new();
    // The last photo of each device so far. What is next to each other in time is enough.
    let mut last: BTreeMap<u32, Sample> = BTreeMap::new();
    for sample in samples {
        for (device, other) in &last {
            let time = sample.taken - other.taken;
            if *device == sample.device || time > TOGETHER {
                continue;
            }
            let most = APART_KM + APART_KM_PER_HOUR * time as f64 / HOUR as f64;
            if kilometers(sample.at, other.at) <= most {
                continue;
            }
            let mut two = [*other, *sample];
            two.sort_by_key(|one| one.device);
            let devices = two.map(|one| one.device);
            found.entry(devices).or_insert(TripConflict {
                devices,
                times: two.map(|one| one.taken),
                places: two.map(|one| one.at),
            });
        }
        last.insert(sample.device, *sample);
    }
    found.into_values().collect()
}

fn rows_of(photos: &Columns, value: &Value) -> Vec<usize> {
    let rows = value.photos.iter();
    rows.filter_map(|photo| photos.position(*photo)).collect()
}

/// The place of each photo of a trip that has none, and how fine it is.
fn guesses(photos: &Columns, value: &Value) -> Vec<(usize, [i32; 2], Finest)> {
    let Some((trip, wanted)) = value.trip.and_then(|trip| Some((trip, trip.finest?))) else {
        return Vec::new();
    };
    let rows = rows_of(photos, value);
    let mut samples = samples(photos, &rows);
    let mut torn: Vec<u32> = Vec::new();
    match trip.master {
        Some(master) => samples.retain(|sample| sample.device == master),
        None => torn.extend(conflicts(&samples).iter().flat_map(|one| one.devices)),
    }
    let guess = |row: usize| {
        let taken = photos.taken[row];
        if photos.location[row] != NO_LOCATION || taken == NO_DATE {
            return None;
        }
        let after = samples.partition_point(|sample| sample.taken < taken);
        let around = samples[after.saturating_sub(1)..].iter().take(2);
        let nearest = around.min_by_key(|sample| sample.taken.abs_diff(taken))?;
        if torn.contains(&nearest.device) {
            return None;
        }
        let gap = nearest.taken.abs_diff(taken);
        let mut reach = REACH.iter();
        let (sure, _) = reach.find(|(_, most)| gap <= *most as u64)?;
        Some((row, nearest.at, wanted.max(*sure)))
    };
    rows.iter().filter_map(|&row| guess(row)).collect()
}

/// Gives the photos of all trips the places that are guessed for them. A photo in several trips
/// keeps the first one.
pub(crate) fn with_guesses(mut snapshot: Snapshot) -> Snapshot {
    let fields = snapshot.fields.clone();
    let photos = &snapshot.photos;
    let trips = fields.values.iter().filter(|value| value.trip.is_some());
    let mut found: HashMap<usize, ([i32; 2], Finest)> = HashMap::new();
    for (row, at, finest) in trips.flat_map(|value| guesses(photos, value)) {
        found.entry(row).or_insert((at, finest));
    }
    if !found.is_empty() {
        let photos = std::sync::Arc::make_mut(&mut snapshot.photos);
        for (row, (at, finest)) in found {
            photos.location[row] = at;
            photos.guessed.insert(photos.id[row], finest);
        }
    }
    snapshot
}

/// The places of all photos at a level. Guesses have none at a level that is too fine.
pub(crate) fn keys(photos: &Columns, level: Level) -> Vec<Option<i64>> {
    let mut keys: Vec<Option<i64>> =
        memories_places::keys(photos.location.iter().copied(), level).collect();
    for (photo, finest) in &photos.guessed {
        let finest = match finest {
            Finest::City => Level::City,
            Finest::State => Level::State,
            Finest::Country => Level::Country,
        };
        if let Some(row) = photos.position(*photo).filter(|_| level < finest) {
            keys[row] = None;
        }
    }
    keys
}

impl AboutTrip {
    /// `snapshot` as the catalog has it, without guesses.
    pub fn of(snapshot: &Snapshot, value: u32) -> Option<Self> {
        let photos = &snapshot.photos;
        let value = snapshot.fields.value(value)?;
        value.trip?;
        let rows = rows_of(photos, value);
        let mut devices: BTreeMap<u32, TripDevice> = BTreeMap::new();
        for &row in &rows {
            let device = photos.device[row];
            let own = devices.entry(device).or_insert(TripDevice {
                device,
                photos: 0,
                located: 0,
                times: None,
            });
            own.photos += 1;
            own.located += usize::from(photos.location[row] != NO_LOCATION);
            let taken = photos.taken[row];
            if taken != NO_DATE {
                let (first, last) = own.times.unwrap_or((taken, taken));
                own.times = Some((first.min(taken), last.max(taken)));
            }
        }
        let guessed = guesses(photos, value).len();
        let located: usize = devices.values().map(|device| device.located).sum();
        let mut devices: Vec<TripDevice> = devices.into_values().collect();
        devices.sort_by_key(|device| (std::cmp::Reverse(device.photos), device.device));
        Some(Self {
            devices,
            conflicts: conflicts(&samples(photos, &rows)),
            guessed,
            unknown: rows.len() - located - guessed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_catalog::{fields, Fields, Trip};
    use memories_core::PhotoId;
    use std::sync::Arc;

    const ROME: [i32; 2] = [41_900_000, 12_500_000];
    const MILAN: [i32; 2] = [45_460_000, 9_190_000];
    const PARIS: [i32; 2] = [48_860_000, 2_350_000];

    /// Hours, device and place of each photo, all in one trip.
    fn library(all: &[(i64, u32, Option<[i32; 2]>)], trip: Trip) -> Snapshot {
        let photos = Columns {
            id: (1..=all.len() as u64).map(PhotoId).collect(),
            taken: all.iter().map(|one| one.0 * HOUR).collect(),
            device: all.iter().map(|one| one.1).collect(),
            location: all.iter().map(|one| one.2.unwrap_or(NO_LOCATION)).collect(),
            ..Default::default()
        };
        let value = Value {
            id: 7,
            field: fields::GROUP,
            name: "Italy".into(),
            photos: Arc::new(photos.id.iter().copied().collect()),
            things: Default::default(),
            color: 0,
            number: 1,
            emblem: 0,
            trip: Some(trip),
            unions: Default::default(),
        };
        Snapshot {
            photos: Arc::new(photos),
            fields: Arc::new(Fields {
                fields: Vec::new(),
                values: vec![value],
            }),
            ..Default::default()
        }
    }

    fn cities() -> Trip {
        Trip {
            finest: Some(Finest::City),
            master: None,
        }
    }

    #[test]
    fn a_photo_is_where_the_nearest_one_was() {
        let all = [
            (10, 1, Some(ROME)),
            (12, 2, None),
            (30, 1, Some(MILAN)),
            (26, 2, None),
            (50, 2, None),
            (90, 2, None),
        ];
        let snapshot = library(&all, cities());
        let new = with_guesses(snapshot.clone());
        let expected = [ROME, ROME, MILAN, MILAN, MILAN, NO_LOCATION];
        assert_eq!(new.photos.location, expected);
        // The longer the time between them, the less is known.
        let finest = |id| new.photos.guessed.get(&PhotoId(id)).copied();
        let expected = [Finest::City, Finest::State, Finest::Country].map(Some);
        assert_eq!([finest(2), finest(4), finest(5)], expected);
        assert_eq!([finest(1), finest(6)], [None; 2], "known, and nothing near");
        let has = |level| -> Vec<bool> {
            let keys = keys(&new.photos, level).into_iter();
            keys.map(|key| key.is_some()).collect()
        };
        assert_eq!(has(Level::Town), [true, false, true, false, false, false]);
        assert_eq!(has(Level::City), [true, true, true, false, false, false]);
        assert_eq!(has(Level::State), [true, true, true, true, false, false]);
        assert_eq!(has(Level::Country), [true, true, true, true, true, false]);
        let about = AboutTrip::of(&snapshot, 7).unwrap();
        assert_eq!((about.guessed, about.unknown), (3, 1));
        assert_eq!(about.devices[0].photos, 4);
        assert_eq!(about.devices[1].times, Some((10 * HOUR, 30 * HOUR)));

        // Never finer than the user wants it, and nothing at all if they do not.
        let coarse = Trip {
            finest: Some(Finest::Country),
            master: None,
        };
        let new = with_guesses(library(&all, coarse));
        assert!(new.photos.guessed.values().all(|f| *f == Finest::Country));
        let none = with_guesses(library(&all, Trip::default()));
        assert!(none.photos.guessed.is_empty());
    }

    #[test]
    fn two_places_at_one_time_are_a_conflict_until_there_is_a_master() {
        let all = [
            (10, 1, Some(ROME)),
            (10, 2, Some(PARIS)),
            (11, 3, None),
            // The third one agrees with the first.
            (40, 1, Some(ROME)),
            (40, 4, Some(ROME)),
        ];
        let snapshot = library(&all, cities());
        let about = AboutTrip::of(&snapshot, 7).unwrap();
        assert_eq!(about.conflicts.len(), 1);
        assert_eq!(about.conflicts[0].devices, [1, 2]);
        assert_eq!(about.conflicts[0].places, [ROME, PARIS]);
        assert_eq!((about.guessed, about.unknown), (0, 1));
        for (master, place) in [(1, ROME), (2, PARIS)] {
            let trip = Trip {
                master: Some(master),
                ..cities()
            };
            let new = with_guesses(library(&all, trip));
            assert_eq!(new.photos.location[2], place);
            let own = [new.photos.location[0], new.photos.location[1]];
            assert_eq!(own, [ROME, PARIS], "both keep their own");
        }
        // Going from one to the other takes time.
        let one = [(10, 1, Some(ROME)), (16, 2, Some(PARIS))];
        let about = AboutTrip::of(&library(&one, cities()), 7).unwrap();
        assert!(about.conflicts.is_empty());
    }
}
