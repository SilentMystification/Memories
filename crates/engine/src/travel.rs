//! Trips that the user has made of groups. Phones know where they are and most cameras do not,
//! so a photo without a location gets that of the one that is nearest in time.
//!
//! A guess is only as fine as the time between the two allows, and as the user wants it for the
//! trip. Two devices that were far apart at the same time belong to two people: nothing is
//! guessed from either of them until the user says which ones count, the masters. There can be
//! several: a camera that gets its places from a phone is as good as that phone. They only decide
//! about photos without a location. What the user said about a photo always counts.

use crate::search::plain_letters;
use memories_catalog::{
    corrected, original, Clock, Columns, Finest, Paths, Snapshot, Trip, Value, NO_DATE, NO_DEVICE,
    NO_LOCATION,
};
use memories_cluster::Level;
use memories_core::{FolderId, PhotoId};
use memories_places::kilometers;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError, Weak};

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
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
/// After so long without a photo, a new part of the trip begins.
const PAUSE: i64 = 3 * HOUR;

/// A device with photos in a trip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TripDevice {
    /// [`memories_catalog::Device::id`], or [`memories_catalog::NO_DEVICE`].
    pub device: u32,
    pub photos: usize,
    /// Those of which it is known where they were taken, and not only guessed.
    pub located: usize,
    /// Its first and last photo, if there are any with a time.
    pub times: Option<(i64, i64)>,
    /// How many seconds its clock is moved during the trip. `None` if there is no clock to move:
    /// the camera is unknown, or the user said when the photos were taken.
    pub shift: Option<i64>,
    /// Places of others are guessed from its photos.
    pub counts: bool,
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

/// How it is known where photos were taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TripPlace {
    /// By their files.
    Known,
    /// By the user.
    Told,
    Guessed(Finest),
    Unknown,
}

/// The photo with a place that is the nearest in time, before or after others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TripClue {
    pub photo: PhotoId,
    pub device: u32,
    /// Seconds after the others, or below zero before them.
    pub after: i64,
    pub at: [i32; 2],
    pub name: String,
}

/// Photos of one device that were taken one after the other in the same place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TripPart {
    pub device: u32,
    /// By time.
    pub photos: Vec<PhotoId>,
    /// `None` if they have no date.
    pub times: Option<(i64, i64)>,
    pub place: TripPlace,
    /// What the place is called, if there is one.
    pub name: Option<String>,
    /// If the place is not known: what was before and after.
    pub clues: Vec<TripClue>,
}

/// What a trip consists of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AboutTrip {
    /// The one with the most photos first.
    pub devices: Vec<TripDevice>,
    /// Also those that masters have decided.
    pub conflicts: Vec<TripConflict>,
    pub photos: usize,
    /// Photos with a guessed place, and those that nothing is known about.
    pub guessed: usize,
    pub unknown: usize,
    /// The first and the last photo.
    pub times: Option<(i64, i64)>,
    pub parts: Vec<TripPart>,
    /// Photos that are not in it, from the same time: from a day before it to a day after it.
    pub beside: Vec<TripPart>,
}

/// A photo of which it is known where it was taken.
#[derive(Clone, Copy)]
struct Sample {
    row: usize,
    taken: i64,
    device: u32,
    at: [i32; 2],
    told: bool,
}

fn is_guessed(photos: &Columns, row: usize) -> bool {
    photos.guessed.contains_key(&photos.id[row])
}

fn is_known(photos: &Columns, row: usize) -> bool {
    photos.location[row] != NO_LOCATION && !is_guessed(photos, row)
}

/// In the order of their times.
fn samples(photos: &Columns, rows: &[usize]) -> Vec<Sample> {
    let known = rows
        .iter()
        .filter(|&&row| is_known(photos, row) && photos.taken[row] != NO_DATE);
    let mut out: Vec<Sample> = known
        .map(|&row| Sample {
            row,
            taken: photos.taken[row],
            device: photos.device[row],
            at: photos.location[row],
            told: photos.fact(photos.id[row]).place.is_some(),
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

/// Which samples others may get their place from.
fn counting(trip: &Trip, samples: &[Sample]) -> impl Fn(&Sample) -> bool {
    let masters = trip.masters.clone();
    let torn: Vec<u32> = match masters.is_empty() {
        true => conflicts(samples).iter().flat_map(|c| c.devices).collect(),
        false => Vec::new(),
    };
    move |sample| {
        let chosen = masters.is_empty() || masters.contains(&sample.device);
        sample.told || chosen && !torn.contains(&sample.device)
    }
}

/// The row of a photo without a place, the place it probably has, how fine that is, and how far
/// away in time the photo is that it comes from.
type Guess = (usize, [i32; 2], Finest, u64);

fn guesses(photos: &Columns, value: &Value) -> Vec<Guess> {
    let known = value.trip.as_ref();
    let Some((trip, wanted)) = known.and_then(|trip| Some((trip, trip.finest?))) else {
        return Vec::new();
    };
    let rows = rows_of(photos, value);
    let mut samples = samples(photos, &rows);
    let counts = counting(trip, &samples);
    // With masters nobody else is asked. Without any, a photo beside one of a conflict has no
    // place rather than that of another day.
    if !trip.masters.is_empty() {
        samples.retain(|sample| counts(sample));
    }
    let guess = |row: usize| {
        let taken = photos.taken[row];
        if is_known(photos, row) || taken == NO_DATE {
            return None;
        }
        let after = samples.partition_point(|sample| sample.taken < taken);
        let around = samples[after.saturating_sub(1)..].iter().take(2);
        let nearest = around.min_by_key(|sample| sample.taken.abs_diff(taken))?;
        if !counts(nearest) {
            return None;
        }
        let gap = nearest.taken.abs_diff(taken);
        let mut reach = REACH.iter();
        let (sure, _) = reach.find(|(_, most)| gap <= *most as u64)?;
        Some((row, nearest.at, wanted.max(*sure), gap))
    };
    rows.iter().filter_map(|&row| guess(row)).collect()
}

/// Everything of the trips that guesses depend on, except the photos themselves.
pub(crate) type Trips = Vec<(Trip, std::sync::Arc<Vec<PhotoId>>)>;

pub(crate) fn trips(snapshot: &Snapshot) -> Trips {
    let values = snapshot.fields.values.iter();
    let trips = values.filter_map(|value| Some((value.trip.clone()?, value.photos.clone())));
    trips.filter(|(trip, _)| trip.finest.is_some()).collect()
}

/// Gives the photos of all trips the places that are guessed for them. If a photo is in several
/// trips, the one counts that has a photo with a place nearest in time.
pub(crate) fn with_guesses(mut snapshot: Snapshot) -> Snapshot {
    let fields = snapshot.fields.clone();
    let photos = &snapshot.photos;
    let trips = fields.values.iter().filter(|value| value.trip.is_some());
    let mut found: HashMap<usize, Guess> = HashMap::new();
    for guess in trips.flat_map(|value| guesses(photos, value)) {
        let known = found.entry(guess.0).or_insert(guess);
        if guess.3 < known.3 {
            *known = guess;
        }
    }
    if !found.is_empty() {
        let photos = std::sync::Arc::make_mut(&mut snapshot.photos);
        for (row, at, finest, _) in found.into_values() {
            photos.location[row] = at;
            photos.guessed.insert(photos.id[row], finest);
        }
    }
    snapshot
}

/// The folders of all photos, which are far fewer than the photos.
#[derive(Default)]
pub(crate) struct InFolders {
    /// For each photo, which of `folders` it is in. The first one is for those without a path.
    pub rows: Vec<u32>,
    /// The folder of the library, and the folders inside of it, as in the path.
    pub folders: Vec<(FolderId, String)>,
}

impl InFolders {
    /// Kept like [`Located::of`].
    pub fn of(photos: &Arc<Columns>, paths: &Paths) -> Arc<Self> {
        type Last = (Weak<Columns>, Weak<Vec<(PhotoId, String)>>, Arc<InFolders>);
        static LAST: Mutex<Option<Last>> = Mutex::new(None);
        let last = || LAST.lock().unwrap_or_else(PoisonError::into_inner);
        let asked = (Arc::downgrade(photos), Arc::downgrade(paths));
        if let Some((of, with, folders)) = &*last() {
            if of.ptr_eq(&asked.0) && with.ptr_eq(&asked.1) {
                return folders.clone();
            }
        }
        let folders = Arc::new(Self::new(photos, paths));
        *last() = Some((asked.0, asked.1, folders.clone()));
        folders
    }

    fn new(photos: &Columns, paths: &[(PhotoId, String)]) -> Self {
        let mut out = Self {
            rows: vec![0; photos.len()],
            folders: vec![(FolderId(0), String::new())],
        };
        let mut numbers: HashMap<(FolderId, &str), u32> = HashMap::new();
        // Files of the same folder are next to each other, mostly in the order of the photos.
        let mut last = (None, 0);
        let mut next = 0;
        for (photo, path) in paths {
            let row = match photos.id.get(next) == Some(photo) {
                true => next,
                false => match photos.position(*photo) {
                    Some(row) => row,
                    None => continue,
                },
            };
            next = row + 1;
            let inside = path.rsplit_once('/').map_or("", |(folders, _)| folders);
            let folder = (photos.folder[row], inside);
            if last.0 != Some(folder) {
                let number = numbers.entry(folder).or_insert_with(|| {
                    out.folders.push((folder.0, inside.to_owned()));
                    out.folders.len() as u32 - 1
                });
                last = (Some(folder), *number);
            }
            out.rows[row] = last.1;
        }
        out
    }
}

/// The places of all photos. There are far fewer places than photos, so whoever looks for one
/// looks through `places` first.
#[derive(Default)]
pub(crate) struct Located {
    /// For each photo, which of `places` it is at.
    pub rows: Vec<u32>,
    /// The keys at each of [`Level::ALL`]. The first one is nowhere.
    pub places: Vec<[Option<i64>; 6]>,
}

impl Located {
    /// Kept until somebody asks about other photos: each letter that is typed into the search
    /// asks about the same ones.
    pub fn of(photos: &Arc<Columns>) -> Arc<Self> {
        static LAST: Mutex<Option<(Weak<Columns>, Arc<Located>)>> = Mutex::new(None);
        let last = || LAST.lock().unwrap_or_else(PoisonError::into_inner);
        let asked = Arc::downgrade(photos);
        if let Some((of, located)) = &*last() {
            if of.ptr_eq(&asked) {
                return located.clone();
            }
        }
        let located = Arc::new(Self::new(photos));
        *last() = Some((asked, located.clone()));
        located
    }

    fn new(photos: &Columns) -> Self {
        let mut places = vec![[None; 6]];
        let mut numbers = HashMap::from([(places[0], 0)]);
        let mut number = |keys: [Option<i64>; 6]| {
            *numbers.entry(keys).or_insert_with(|| {
                places.push(keys);
                places.len() as u32 - 1
            })
        };
        let mut known: HashMap<[i32; 2], u32> = HashMap::new();
        // Photos of the same moment are next to each other.
        let mut last = (NO_LOCATION, 0);
        let rows = photos.location.iter().map(|location| {
            if *location == NO_LOCATION {
                return 0;
            }
            let rounded = memories_places::rounded(*location);
            if last.0 != rounded {
                let keys = |level| memories_places::keys([*location].into_iter(), level).next();
                let place = || number(Level::ALL.map(|level| keys(level).flatten()));
                last = (rounded, *known.entry(rounded).or_insert_with(place));
            }
            last.1
        });
        let mut rows: Vec<u32> = rows.collect();
        // Guesses have none at a level that is too fine.
        let all = places.clone();
        let mut number = |keys: [Option<i64>; 6]| {
            *numbers.entry(keys).or_insert_with(|| {
                places.push(keys);
                places.len() as u32 - 1
            })
        };
        for (photo, finest) in &photos.guessed {
            let Some(row) = photos.position(*photo) else {
                continue;
            };
            let mut keys = all[rows[row] as usize];
            for (key, level) in keys.iter_mut().zip(Level::ALL) {
                *key = key.filter(|_| level >= level_of(*finest));
            }
            rows[row] = number(keys);
        }
        Self { rows, places }
    }

    /// The place of each photo at a level.
    pub fn keys(&self, level: Level) -> impl Iterator<Item = Option<i64>> + '_ {
        let at = Level::ALL.iter().position(|other| *other == level);
        let at = at.expect("all levels are in there");
        self.rows
            .iter()
            .map(move |row| self.places[*row as usize][at])
    }
}

fn level_of(finest: Finest) -> Level {
    match finest {
        Finest::City => Level::City,
        Finest::State => Level::State,
        Finest::Country => Level::Country,
    }
}

/// What a place is called, such as "Rome, Italy".
pub fn place_name(at: [i32; 2], finest: Finest) -> Option<String> {
    let name = |level| {
        let key = memories_places::keys([at].into_iter(), level).next()??;
        memories_places::name(key)
    };
    let (own, country) = (name(level_of(finest)), name(Level::Country));
    match own.or(country)? {
        own if country == Some(own) => Some(own.to_owned()),
        own => Some(match country {
            Some(country) => format!("{own}, {country}"),
            None => own.to_owned(),
        }),
    }
}

/// Towns that begin with what somebody types, with their names and places. Upper case and
/// accents do not matter.
pub fn find_towns(typed: &str, most: usize) -> Vec<(String, [i32; 2])> {
    let typed: Vec<char> = plain_letters(typed.trim()).collect();
    if typed.is_empty() {
        return Vec::new();
    }
    let fits = |name: &str| {
        let mut letters = plain_letters(name);
        typed.iter().all(|letter| letters.next() == Some(*letter))
    };
    let towns = memories_places::towns(fits, most).into_iter();
    let named = towns.map(|town| {
        let more = [town.state.filter(|state| *state != town.name), town.country];
        let more = more.into_iter().flatten();
        let parts: Vec<&str> = std::iter::once(town.name).chain(more).collect();
        (parts.join(", "), town.at)
    });
    named.collect()
}

/// The names of the places that were asked for already.
#[derive(Default)]
struct Names(HashMap<(Option<i64>, Finest), Option<String>>);

impl Names {
    fn of(&mut self, at: [i32; 2], finest: Finest) -> Option<String> {
        let key = memories_places::keys([at].into_iter(), level_of(finest)).next()?;
        let known = self.0.entry((key, finest));
        known.or_insert_with(|| place_name(at, finest)).clone()
    }
}

/// `samples` are those of the trip.
fn parts(photos: &Columns, rows: &[usize], samples: &[Sample], names: &mut Names) -> Vec<TripPart> {
    let mut rows = rows.to_vec();
    rows.sort_by_key(|&row| (photos.taken[row], photos.id[row]));
    let mut out: Vec<TripPart> = Vec::new();
    // The last part of each device.
    let mut last: HashMap<u32, usize> = HashMap::new();
    for row in rows {
        let (device, taken, photo) = (photos.device[row], photos.taken[row], photos.id[row]);
        let guessed = photos.guessed.get(&photo);
        let place = match guessed {
            Some(finest) => TripPlace::Guessed(*finest),
            None if photos.location[row] == NO_LOCATION => TripPlace::Unknown,
            None if photos.fact(photo).place.is_some() => TripPlace::Told,
            None => TripPlace::Known,
        };
        let name = match place {
            TripPlace::Unknown => None,
            _ => {
                let finest = guessed.copied().unwrap_or(Finest::City);
                names.of(photos.location[row], finest)
            }
        };
        let known = last.get(&device).map(|at| &mut out[*at]);
        let dated = taken != NO_DATE;
        let goes_on = |part: &&mut TripPart| {
            let near = match part.times {
                Some((_, last)) => dated && taken - last < PAUSE,
                None => !dated,
            };
            near && part.place == place && part.name == name
        };
        if let Some(part) = known.filter(goes_on) {
            part.photos.push(photo);
            if let Some((_, last)) = &mut part.times {
                *last = taken;
            }
            continue;
        }
        last.insert(device, out.len());
        out.push(TripPart {
            device,
            photos: vec![photo],
            times: dated.then_some((taken, taken)),
            place,
            name,
            clues: Vec::new(),
        });
    }
    for part in &mut out {
        let Some((first, last)) = part.times else {
            continue;
        };
        if matches!(part.place, TripPlace::Known | TripPlace::Told) {
            continue;
        }
        let before = samples.partition_point(|sample| sample.taken <= first);
        let after = samples.partition_point(|sample| sample.taken < last);
        let before = before.checked_sub(1).map(|at| &samples[at]);
        let after = samples.get(after);
        let mut clue = |sample: &Sample, after: i64| {
            part.clues.push(TripClue {
                photo: photos.id[sample.row],
                device: sample.device,
                after,
                at: sample.at,
                name: names.of(sample.at, Finest::City).unwrap_or_default(),
            });
        };
        if let Some(sample) = before {
            clue(sample, sample.taken - first);
        }
        if let Some(sample) = after.filter(|after| before.is_none_or(|b| b.row != after.row)) {
            clue(sample, sample.taken - last);
        }
    }
    // Without a date they come first otherwise.
    out.sort_by_key(|part| part.times.is_none());
    out
}

/// The correction of a clock for the days of a trip, `by` seconds from what it is now. `None` if
/// none of its photos there has a time that its clock has said.
pub(crate) fn clock(snapshot: &Snapshot, value: u32, device: u32, by: i64) -> Option<Clock> {
    let photos = &snapshot.photos;
    if device == NO_DEVICE {
        return None;
    }
    let rows = rows_of(photos, snapshot.fields.value(value)?);
    let rows = rows.iter().filter(|&&row| photos.device[row] == device);
    let taken = rows.filter(|&&row| {
        let fact = photos.fact(photos.id[row]);
        // What the user said about a photo is not moved with a clock.
        photos.taken[row] != NO_DATE && fact.taken.is_none() && fact.device.is_none()
    });
    let clocks = &snapshot.clocks;
    let own: Vec<i64> = taken
        .map(|&row| original(clocks, device, photos.taken[row]))
        .collect();
    let (first, last) = (*own.iter().min()?, *own.iter().max()?);
    let shift = corrected(clocks, device, first) - first;
    Some(Clock {
        device,
        first: first.div_euclid(DAY) * DAY,
        last: (last.div_euclid(DAY) + 1) * DAY,
        shift: shift.saturating_add(by),
    })
}

/// For each trip, photos that came later than the last question about it, and that a device of
/// the trip has taken during it. `once` has the rows of the photos that are shown.
pub(crate) fn later(snapshot: &Snapshot, once: &[u32]) -> Vec<(u32, Vec<PhotoId>)> {
    let photos = &snapshot.photos;
    let mut out = Vec::new();
    for value in snapshot.fields.values.iter() {
        let Some(trip) = &value.trip else { continue };
        if photos.id.last().copied() <= trip.asked {
            continue;
        }
        let rows = rows_of(photos, value);
        let devices: BTreeSet<u32> = rows.iter().map(|&row| photos.device[row]).collect();
        let Some((first, last)) = span(photos, &rows) else {
            continue;
        };
        let inside: HashSet<PhotoId> = value.photos.iter().copied().collect();
        let fits = |row: usize| {
            let (photo, device) = (photos.id[row], photos.device[row]);
            Some(photo) > trip.asked
                && (first..=last).contains(&photos.taken[row])
                && device != NO_DEVICE
                && devices.contains(&device)
                && !inside.contains(&photo)
        };
        let rows = once.iter().map(|&row| row as usize);
        let found: Vec<PhotoId> = rows
            .filter(|&row| fits(row))
            .map(|row| photos.id[row])
            .collect();
        if !found.is_empty() {
            out.push((value.id, found));
        }
    }
    out
}

fn span(photos: &Columns, rows: &[usize]) -> Option<(i64, i64)> {
    let taken = || rows.iter().map(|&row| photos.taken[row]);
    let known = || taken().filter(|taken| *taken != NO_DATE);
    Some((known().min()?, known().max()?))
}

impl AboutTrip {
    /// `once` has the rows of the photos that are shown: one of each picture.
    pub(crate) fn of(snapshot: &Snapshot, once: &[u32], value: u32) -> Option<Self> {
        let photos = &snapshot.photos;
        let value = snapshot.fields.value(value)?;
        let trip = value.trip.as_ref()?;
        let mut inside = vec![false; photos.len()];
        let whole = rows_of(photos, value);
        whole.iter().for_each(|&row| inside[row] = true);
        let shown = || once.iter().map(|&row| row as usize);
        let rows: Vec<usize> = shown().filter(|&row| inside[row]).collect();
        let samples = samples(photos, &whole);
        let counts = counting(trip, &samples);
        let counted: BTreeSet<u32> = samples
            .iter()
            .filter(|sample| !sample.told && counts(sample))
            .map(|sample| sample.device)
            .collect();
        let mut devices: BTreeMap<u32, TripDevice> = BTreeMap::new();
        for &row in &rows {
            let device = photos.device[row];
            let own = devices.entry(device).or_insert_with(|| TripDevice {
                device,
                photos: 0,
                located: 0,
                times: None,
                shift: clock(snapshot, value.id, device, 0).map(|clock| clock.shift),
                counts: counted.contains(&device),
            });
            own.photos += 1;
            own.located += usize::from(is_known(photos, row));
            let taken = photos.taken[row];
            if taken != NO_DATE {
                let (first, last) = own.times.unwrap_or((taken, taken));
                own.times = Some((first.min(taken), last.max(taken)));
            }
        }
        let guessed = rows.iter().filter(|&&row| is_guessed(photos, row)).count();
        let located: usize = devices.values().map(|device| device.located).sum();
        let mut devices: Vec<TripDevice> = devices.into_values().collect();
        devices.sort_by_key(|device| (std::cmp::Reverse(device.photos), device.device));
        let times = span(photos, &rows);
        let near = times.map(|(first, last)| first - DAY..=last + DAY);
        let beside: Vec<usize> = shown()
            .filter(|&row| {
                near.as_ref()
                    .is_some_and(|n| n.contains(&photos.taken[row]))
            })
            .filter(|&row| !inside[row])
            .collect();
        let mut names = Names::default();
        Some(Self {
            devices,
            conflicts: conflicts(&samples),
            photos: rows.len(),
            guessed,
            unknown: rows.len() - located - guessed,
            times,
            parts: parts(photos, &rows, &samples, &mut names),
            beside: parts(photos, &beside, &samples, &mut names),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_catalog::{fields, Fact, Fields};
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

    /// As the program sees it.
    fn about(snapshot: &Snapshot) -> AboutTrip {
        let once: Vec<u32> = (0..snapshot.photos.len() as u32).collect();
        AboutTrip::of(&with_guesses(snapshot.clone()), &once, 7).unwrap()
    }

    fn cities() -> Trip {
        Trip {
            finest: Some(Finest::City),
            ..Default::default()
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
            let located = Located::of(&new.photos);
            let keys = located.keys(level);
            keys.map(|key| key.is_some()).collect()
        };
        assert_eq!(has(Level::Town), [true, false, true, false, false, false]);
        assert_eq!(has(Level::City), [true, true, true, false, false, false]);
        assert_eq!(has(Level::State), [true, true, true, true, false, false]);
        assert_eq!(has(Level::Country), [true, true, true, true, true, false]);
        let about = about(&snapshot);
        assert_eq!((about.guessed, about.unknown), (3, 1));
        assert_eq!(about.devices[0].photos, 4);
        assert_eq!(about.devices[1].times, Some((10 * HOUR, 30 * HOUR)));

        // Never finer than the user wants it, and nothing at all if they do not.
        let coarse = Trip {
            finest: Some(Finest::Country),
            ..Default::default()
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
        let found = about(&snapshot);
        assert_eq!(found.conflicts.len(), 1);
        assert_eq!(found.conflicts[0].devices, [1, 2]);
        assert_eq!(found.conflicts[0].places, [ROME, PARIS]);
        assert_eq!((found.guessed, found.unknown), (0, 1));
        for (master, place) in [(1, ROME), (2, PARIS)] {
            let trip = Trip {
                masters: [master].into(),
                ..cities()
            };
            let new = with_guesses(library(&all, trip));
            assert_eq!(new.photos.location[2], place);
            let own = [new.photos.location[0], new.photos.location[1]];
            assert_eq!(own, [ROME, PARIS], "both keep their own");
        }
        // A camera can get its places from a phone. Then both count, and nobody else.
        let both = Trip {
            masters: [1, 2].into(),
            ..cities()
        };
        let mut all = all.to_vec();
        all.extend([(12, 5, Some(MILAN)), (13, 3, None), (80, 1, Some(PARIS))]);
        let snapshot = library(&all, both);
        let places = with_guesses(snapshot.clone()).photos;
        assert_eq!([places.location[2], places.location[6]], [PARIS; 2]);
        let counts = |device: &TripDevice| device.counts.then_some(device.device);
        let mut found: Vec<u32> = about(&snapshot).devices.iter().filter_map(counts).collect();
        found.sort();
        assert_eq!(found, [1, 2]);
        // Going from one to the other takes time.
        let one = [(10, 1, Some(ROME)), (16, 2, Some(PARIS))];
        let found = about(&library(&one, cities()));
        assert!(found.conflicts.is_empty());
    }

    #[test]
    fn what_the_user_says_about_one_photo_counts_for_those_around_it() {
        let all = [(10, 1, Some(ROME)), (30, 2, None), (31, 2, None)];
        let masters = Trip {
            masters: [1].into(),
            ..cities()
        };
        let mut snapshot = library(&all, masters);
        assert_eq!(about(&snapshot).unknown, 0, "only the country");
        let photos = Arc::make_mut(&mut snapshot.photos);
        let told = Fact {
            place: Some(MILAN),
            ..Default::default()
        };
        photos.facts = Arc::new([(PhotoId(2), told)].into());
        photos.location[1] = MILAN;
        let new = with_guesses(snapshot.clone());
        assert_eq!(new.photos.location[2], MILAN);
        let places = about(&snapshot).parts.into_iter().map(|part| part.place);
        let expected = [
            TripPlace::Known,
            TripPlace::Told,
            TripPlace::Guessed(Finest::City),
        ];
        assert_eq!(places.collect::<Vec<_>>(), expected);
    }

    #[test]
    fn a_photo_in_two_trips_has_the_place_that_is_nearest_in_time() {
        let all = [(10, 1, Some(ROME)), (14, 2, None), (15, 3, Some(MILAN))];
        let mut snapshot = library(&all, cities());
        let fields = Arc::make_mut(&mut snapshot.fields);
        let mut other = fields.values[0].clone();
        other.id = 8;
        other.photos = Arc::new(vec![PhotoId(2), PhotoId(3)]);
        fields.values[0].photos = Arc::new(vec![PhotoId(1), PhotoId(2)]);
        fields.values.push(other);
        assert_eq!(with_guesses(snapshot.clone()).photos.location[1], MILAN);
        Arc::make_mut(&mut snapshot.fields).values.reverse();
        assert_eq!(with_guesses(snapshot).photos.location[1], MILAN);
    }

    #[test]
    fn a_trip_has_parts_with_clues_and_photos_beside_it() {
        let all = [
            (100, 1, Some(ROME)),
            (101, 1, Some(ROME)),
            (107, 2, None),
            (108, 2, None),
            (109, 1, Some(MILAN)),
            // Not in the trip.
            (103, 1, None),
            (120, 9, None),
            (400, 1, None),
        ];
        let mut snapshot = library(&all, Trip::default());
        let trip = &mut Arc::make_mut(&mut snapshot.fields).values[0];
        trip.photos = Arc::new((1..=5).map(PhotoId).collect());
        let found = about(&snapshot);
        let photos = |parts: &[TripPart]| -> Vec<Vec<u64>> {
            let ids = |part: &TripPart| part.photos.iter().map(|photo| photo.0).collect();
            parts.iter().map(ids).collect()
        };
        assert_eq!(photos(&found.parts), [vec![1, 2], vec![3, 4], vec![5]]);
        assert_eq!(photos(&found.beside), [[6], [7]]);
        assert!(found.parts[0].name.as_ref().unwrap().ends_with("Italy"));
        let clues = found.parts[1].clues.iter();
        let clues: Vec<_> = clues.map(|c| (c.photo.0, c.after / HOUR)).collect();
        assert_eq!(clues, [(2, -6), (5, 1)]);
        // Only a device of the trip, during it, and only what is new.
        let once: Vec<u32> = (0..8).collect();
        assert_eq!(later(&snapshot, &once), [(7, vec![PhotoId(6)])]);
        let trip = &mut Arc::make_mut(&mut snapshot.fields).values[0];
        trip.trip.as_mut().unwrap().asked = Some(PhotoId(8));
        assert!(later(&snapshot, &once).is_empty());
    }

    #[test]
    fn towns_are_found_by_what_is_typed() {
        let names = |typed| -> Vec<String> {
            let found = find_towns(typed, 5).into_iter();
            found.map(|(name, _)| name).collect()
        };
        assert!(names("zuri")[0].starts_with("Z"), "{:?}", names("zuri"));
        let rome = find_towns("ROME", 5).remove(0);
        assert!(rome.0.ends_with("Italy") && kilometers(rome.1, ROME) < 20.0);
        assert!(names("").is_empty() && names("qqqqqq").is_empty());
    }

    #[test]
    fn a_clock_is_moved_for_the_days_of_the_trip() {
        let all = [(30, 1, None), (55, 1, None), (31, 2, None)];
        let mut snapshot = library(&all, cities());
        let first = clock(&snapshot, 7, 1, HOUR).unwrap();
        let expected = Clock {
            device: 1,
            first: 24 * HOUR,
            last: 72 * HOUR,
            shift: HOUR,
        };
        assert_eq!(first, expected);
        // The next step counts from there, with the same days.
        let photos = Arc::make_mut(&mut snapshot.photos);
        photos.taken[0] += HOUR;
        photos.taken[1] += HOUR;
        snapshot.clocks = Arc::new(vec![first]);
        assert_eq!(about(&snapshot).devices[0].shift, Some(HOUR));
        let next = clock(&snapshot, 7, 1, -3 * HOUR).unwrap();
        let expected = Clock {
            shift: -2 * HOUR,
            ..expected
        };
        assert_eq!(next, expected);
    }
}
