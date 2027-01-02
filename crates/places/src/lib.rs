//! Names for coordinates, without asking anybody: the towns of the world are part of
//! the program, so no coordinate ever leaves the computer.
//!
//! The data comes from GeoNames (<https://www.geonames.org>), licensed under CC BY
//! 4.0. `examples/make_table.rs` makes the table in `data`.

pub mod map;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

/// To be shown wherever the names are.
pub const CREDIT: &str = "Names of places: GeoNames, geonames.org, CC BY 4.0";

/// Latitude and longitude of a photo without a location.
pub const NOWHERE: [i32; 2] = [i32::MIN; 2];

/// Beyond this distance from any town, nobody would call it a part of that.
const FARTHEST_KM: f64 = 200.0;
/// Distances in which is searched, one after the other.
const SEARCHES_KM: [f64; 4] = [6.0, 25.0, 80.0, FARTHEST_KM];
const KM_PER_DEGREE: f64 = 111.195;
/// Coordinates are looked up in steps of this many millionths of a degree, about
/// 100 m. Photos taken near each other need only one search.
const STEP: i32 = 1000;

/// How finely places are told apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Level {
    /// Parts of cities as well.
    Neighborhood,
    #[default]
    Town,
    /// The closest place with 100,000 people in the same country. Districts and
    /// suburbs belong to the large city.
    City,
    State,
    Country,
    Continent,
}

impl Level {
    /// From the finest to the coarsest.
    pub const ALL: [Self; 6] = [
        Self::Neighborhood,
        Self::Town,
        Self::City,
        Self::State,
        Self::Country,
        Self::Continent,
    ];

    /// Stable name, used in saved data.
    pub fn name(self) -> &'static str {
        match self {
            Self::Neighborhood => "neighborhood",
            Self::Town => "town",
            Self::City => "city",
            Self::State => "state",
            Self::Country => "country",
            Self::Continent => "continent",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.name() == name)
    }
}

static DATA: &[u8] = include_bytes!("../data/places.bin");

/// Sizes of the parts of the table, in bytes. All numbers are little-endian.
mod form {
    pub const MAGIC: &[u8; 8] = b"places1\0";
    /// Magic, then the number of places, states and countries.
    pub const HEAD: usize = 20;
    /// Degrees of longitude times latitude. For each, the number of places before it.
    pub const CELLS: usize = 360 * 180;
    /// Latitude and longitude inside the cell in 65536ths of a degree, the number of
    /// the place at GeoNames, its name, its state, and what it is.
    pub const PLACE: usize = 2 + 2 + 4 + 4 + 2 + 1;
    /// Key, country and name.
    pub const STATE: usize = 8 + 1 + 4;
    /// Two letters each for the country and its continent, then the name.
    pub const COUNTRY: usize = 2 + 2 + 4;
    /// A part of a city.
    pub const PART: u8 = 1;
    /// Has 100,000 people, and is not a district or suburb of a much larger city.
    pub const LARGE: u8 = 2;
    /// Position of a name that is not known.
    pub const NAMELESS: u32 = u32::MAX;
}

/// Kinds of keys, so that they never mix. Places have their number at GeoNames.
const STATE_KEY: i64 = 1 << 62;
const COUNTRY_KEY: i64 = 1 << 61;
const CONTINENT_KEY: i64 = 1 << 60;

const NONE: u32 = u32::MAX;

/// The closest place of each kind, by its position in the table.
#[derive(Clone, Copy)]
struct Nearest {
    any: u32,
    town: u32,
    city: u32,
}

struct Table {
    places: usize,
    states: usize,
    countries: usize,
    names: usize,
}

struct Place {
    latitude: f64,
    longitude: f64,
    id: u32,
    name: u32,
    state: usize,
    kind: u8,
}

fn u16_at(at: usize) -> u16 {
    u16::from_le_bytes([DATA[at], DATA[at + 1]])
}

fn u32_at(at: usize) -> u32 {
    u16_at(at) as u32 | (u16_at(at + 2) as u32) << 16
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let [places, states_count, countries] = [8, 12, 16].map(|at| u32_at(at) as usize);
        let first = form::HEAD + 4 * (form::CELLS + 1);
        let end = places * form::PLACE;
        let states = first + end;
        let countries_at = states + states_count * form::STATE;
        debug_assert!(DATA.starts_with(form::MAGIC) && states < DATA.len());
        Table {
            places: first,
            states,
            countries: countries_at,
            names: countries_at + countries * form::COUNTRY,
        }
    })
}

/// Of a cell, or of all of them after the last.
fn first_place(cell: usize) -> u32 {
    u32_at(form::HEAD + 4 * cell)
}

fn name_at(position: u32) -> Option<&'static str> {
    if position == form::NAMELESS {
        return None;
    }
    let at = table().names + position as usize;
    let length = DATA[at] as usize;
    std::str::from_utf8(&DATA[at + 1..at + 1 + length]).ok()
}

fn place(index: u32, cell: usize) -> Place {
    let at = table().places + index as usize * form::PLACE;
    let within = |at: usize| u16_at(at) as f64 / 65536.0;
    Place {
        latitude: (cell / 360) as f64 - 90.0 + within(at),
        longitude: (cell % 360) as f64 - 180.0 + within(at + 2),
        id: u32_at(at + 4),
        name: u32_at(at + 8),
        state: u16_at(at + 12) as usize,
        kind: DATA[at + 14],
    }
}

/// Of a place whose cell does not matter.
fn details(index: u32) -> Place {
    place(index, 0)
}

/// Key, country and name of a state.
fn state(index: usize) -> (i64, usize, u32) {
    let at = table().states + index * form::STATE;
    let key = u32_at(at) as i64 | (u32_at(at + 4) as i64) << 32;
    (key, DATA[at + 8] as usize, u32_at(at + 9))
}

/// Keys of a country and of its continent, and its name.
fn country(index: usize) -> (i64, i64, u32) {
    let at = table().countries + index * form::COUNTRY;
    let key = COUNTRY_KEY | u16_at(at) as i64;
    let continent = CONTINENT_KEY | u16_at(at + 2) as i64;
    (key, continent, u32_at(at + 4))
}

/// Kilometers between two places given in degrees.
fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    let half = |a: f64, b: f64| ((a - b).to_radians() / 2.0).sin().powi(2);
    let across = a[0].to_radians().cos() * b[0].to_radians().cos() * half(a[1], b[1]);
    let share = (half(a[0], b[0]) + across).clamp(0.0, 1.0);
    2.0 * KM_PER_DEGREE.to_degrees() * share.sqrt().asin()
}

/// The closest places to a point in degrees: of all, and of those that are not only
/// parts of a city.
fn search(at: [f64; 2], wanted: impl Fn(&Place) -> bool) -> u32 {
    for reach in SEARCHES_KM {
        let height = reach / KM_PER_DEGREE;
        let (south, north) = (at[0] - height, at[0] + height);
        // Where degrees of longitude are the shortest.
        let widest = south.abs().max(north.abs());
        let width = if widest < 89.0 {
            height / widest.to_radians().cos()
        } else {
            180.0
        };
        let rows = (south.floor().max(-90.0) as i32)..=(north.floor().min(89.0) as i32);
        let first = (at[1] - width).floor() as i32;
        let count = ((at[1] + width).floor() as i32 - first + 1).min(360);
        let mut best = (reach, NONE);
        for row in rows {
            for column in first..first + count {
                // The other side of the date line is close as well.
                let column = (column + 180).rem_euclid(360) as usize;
                let cell = (row + 90) as usize * 360 + column;
                for index in first_place(cell)..first_place(cell + 1) {
                    let place = place(index, cell);
                    if (place.latitude - at[0]).abs() > height || !wanted(&place) {
                        continue;
                    }
                    let away = distance(at, [place.latitude, place.longitude]);
                    if away < best.0 {
                        best = (away, index);
                    }
                }
            }
        }
        if best.1 != NONE {
            return best.1;
        }
    }
    NONE
}

fn nearest([latitude, longitude]: [i32; 2]) -> Nearest {
    let at = [latitude, longitude].map(|v| v as f64 / 1e6);
    let any = search(at, |_| true);
    if any == NONE {
        return Nearest {
            any,
            town: NONE,
            city: NONE,
        };
    }
    let own = details(any);
    let country_of = |place: &Place| state(place.state).1;
    let home = country_of(&own);
    // A part of a city belongs to one in its own country.
    let whole = |place: &Place| place.kind & form::PART == 0 && country_of(place) == home;
    let town = if whole(&own) { any } else { search(at, whole) };
    let town = if town == NONE { any } else { town };
    let large = |place: &Place| place.kind & form::LARGE != 0 && whole(place);
    let city = search(at, large);
    Nearest {
        any,
        town,
        // On an island without one, the towns are what there is.
        city: if city == NONE { town } else { city },
    }
}

fn is_somewhere([latitude, longitude]: [i32; 2]) -> bool {
    latitude.unsigned_abs() <= 90_000_000 && longitude.unsigned_abs() <= 180_000_000
}

/// Locations for which this is the same are at the same place.
pub fn rounded(location: [i32; 2]) -> [i32; 2] {
    location.map(|v| v.div_euclid(STEP) * STEP + STEP / 2)
}

/// For each location in millionths of a degree, the key of the place at a level, or
/// `None` if it is unknown or far from everything. A key stays the same in newer
/// versions of the table.
pub fn keys(
    locations: impl Iterator<Item = [i32; 2]>,
    level: Level,
) -> impl Iterator<Item = Option<i64>> {
    static KNOWN: OnceLock<Mutex<HashMap<[i32; 2], Nearest>>> = OnceLock::new();
    let known = KNOWN.get_or_init(Default::default);
    let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
    // Photos of the same moment are next to each other.
    let mut last = (NOWHERE, None);
    locations.map(move |location| {
        if !is_somewhere(location) {
            return None;
        }
        let rounded = rounded(location);
        if last.0 != rounded {
            let found = known.entry(rounded).or_insert_with(|| nearest(rounded));
            last = (rounded, key(found, level));
        }
        last.1
    })
}

fn key(nearest: &Nearest, level: Level) -> Option<i64> {
    let index = match level {
        Level::Town => nearest.town,
        Level::City => nearest.city,
        _ => nearest.any,
    };
    if index == NONE {
        return None;
    }
    let place = details(index);
    let (state_key, home, state_name) = state(place.state);
    let (country_key, continent, _) = country(home);
    Some(match level {
        Level::Neighborhood | Level::Town | Level::City => place.id as i64,
        // Small countries have none.
        Level::State if state_name == form::NAMELESS => country_key,
        Level::State => state_key,
        Level::Country => country_key,
        Level::Continent => continent,
    })
}

/// Where towns with a name are. Only the large ones, if there are any: "Paris" is not the
/// one in Texas.
pub fn named(fits: impl Fn(&str) -> bool) -> Vec<[i32; 2]> {
    let mut found = Vec::new();
    for cell in 0..form::CELLS {
        for index in first_place(cell)..first_place(cell + 1) {
            let place = place(index, cell);
            if name_at(place.name).is_some_and(&fits) {
                let at = [place.latitude, place.longitude].map(|v| (v * 1e6) as i32);
                found.push((place.kind & form::LARGE != 0, at));
            }
        }
    }
    let large = found.iter().any(|(large, _)| *large);
    let found = found.into_iter().filter(|(is_large, _)| *is_large == large);
    found.map(|(_, at)| at).collect()
}

/// A town with a name that somebody looks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Town {
    pub name: &'static str,
    pub state: Option<&'static str>,
    pub country: Option<&'static str>,
    pub at: [i32; 2],
    large: bool,
}

/// Towns whose name fits, large ones first and then by name, at most so many.
pub fn towns(fits: impl Fn(&str) -> bool, most: usize) -> Vec<Town> {
    let mut found = Vec::new();
    for cell in 0..form::CELLS {
        for index in first_place(cell)..first_place(cell + 1) {
            let place = place(index, cell);
            let Some(name) = name_at(place.name).filter(|name| fits(name)) else {
                continue;
            };
            if place.kind & form::PART != 0 {
                continue;
            }
            let (_, home, state_name) = state(place.state);
            found.push(Town {
                name,
                state: name_at(state_name),
                country: name_at(country(home).2),
                at: [place.latitude, place.longitude].map(|v| (v * 1e6) as i32),
                large: place.kind & form::LARGE != 0,
            });
        }
    }
    // Short names are closer to what was typed.
    found.sort_by_key(|town| (!town.large, town.name.len(), town.name, town.at));
    found.truncate(most);
    found
}

/// Between two locations.
pub fn kilometers(a: [i32; 2], b: [i32; 2]) -> f64 {
    let [a, b] = [a, b].map(|at| at.map(|v| v as f64 / 1e6));
    distance(a, b)
}

/// The name that belongs to a key of any level.
pub fn name(key: i64) -> Option<&'static str> {
    if key & STATE_KEY != 0 {
        let count = (table().countries - table().states) / form::STATE;
        let found = (0..count).map(state).find(|state| state.0 == key)?;
        return name_at(found.2);
    }
    if key & COUNTRY_KEY != 0 {
        let count = (table().names - table().countries) / form::COUNTRY;
        let found = (0..count).map(country).find(|country| country.0 == key)?;
        return name_at(found.2);
    }
    if key & CONTINENT_KEY != 0 {
        return Some(match &(key as u16).to_le_bytes() {
            b"AF" => "Africa",
            b"AN" => "Antarctica",
            b"AS" => "Asia",
            b"EU" => "Europe",
            b"NA" => "North America",
            b"OC" => "Oceania",
            b"SA" => "South America",
            _ => return None,
        });
    }
    // By number, made when it is first needed.
    static NUMBERS: OnceLock<Vec<(u32, u32)>> = OnceLock::new();
    let numbers = NUMBERS.get_or_init(|| {
        let all = 0..first_place(form::CELLS);
        let mut numbers: Vec<_> = all.map(|index| (details(index).id, index)).collect();
        numbers.sort_unstable();
        numbers
    });
    let id = u32::try_from(key).ok()?;
    let found = numbers.binary_search_by_key(&id, |(id, _)| *id).ok()?;
    name_at(details(numbers[found].1).name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_of(location: [i32; 2], level: Level) -> Option<i64> {
        keys(std::iter::once(location), level).next().flatten()
    }

    fn names(latitude: f64, longitude: f64) -> Vec<&'static str> {
        let at = [latitude, longitude].map(|v| (v * 1e6) as i32);
        let named = |level| key_of(at, level).and_then(name);
        let names = Level::ALL.map(|level| named(level).unwrap_or("?"));
        names.to_vec()
    }

    #[test]
    fn places_have_names_at_every_level() {
        for (at, expected) in [
            (
                [52.4990, 13.4030],
                [
                    "Kreuzberg",
                    "Berlin",
                    "Berlin",
                    "State of Berlin",
                    "Germany",
                    "Europe",
                ],
            ),
            (
                [48.8584, 2.2945],
                [
                    "Paris 16 Passy",
                    "?",
                    "Paris",
                    "Île-de-France",
                    "France",
                    "Europe",
                ],
            ),
            (
                [-22.9519, -43.2105],
                [
                    "Copacabana",
                    "?",
                    "Rio de Janeiro",
                    "Rio de Janeiro",
                    "Brazil",
                    "South America",
                ],
            ),
            (
                [1.2834, 103.8607],
                ["?", "?", "Singapore", "Singapore", "Singapore", "Asia"],
            ),
            (
                [40.7580, -73.9855],
                [
                    "?",
                    "?",
                    "New York City",
                    "New York",
                    "United States",
                    "North America",
                ],
            ),
        ] {
            let found = names(at[0], at[1]);
            println!("{at:?}: {found:?}");
            for (found, expected) in found.iter().zip(expected) {
                assert!(
                    *found == expected || (expected == "?" && *found != "?"),
                    "{at:?}"
                );
            }
        }
    }

    #[test]
    fn far_from_everything_there_is_no_place() {
        // The middle of the Pacific, no location, and coordinates that do not exist.
        for at in [
            [-48_870_000, -123_390_000],
            NOWHERE,
            [91_000_000, 0],
            [0, 181_000_000],
        ] {
            assert_eq!(key_of(at, Level::Continent), None, "{at:?}");
        }
        // The ends of the world do not stop the search.
        for at in [
            [90_000_000, 0],
            [-90_000_000, 180_000_000],
            [0, -180_000_000],
        ] {
            let _ = Level::ALL.map(|level| key_of(at, level));
        }
    }

    /// The search in cells finds the same as looking at every place.
    #[test]
    fn finds_the_closest_of_all() {
        let mut seed = 7u64;
        let mut random = |most: f64| {
            seed = seed.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(1);
            (seed >> 33) as f64 / (1u64 << 31) as f64 * most
        };
        let all: Vec<(u32, Place)> = (0..form::CELLS)
            .flat_map(|cell| {
                let inside = first_place(cell)..first_place(cell + 1);
                inside.map(move |index| (index, place(index, cell)))
            })
            .collect();
        assert!(all.len() > 150_000);
        let mut found = 0;
        for _ in 0..150 {
            let at = [random(150.0) - 70.0, random(360.0) - 180.0];
            let away = |p: &Place| distance(at, [p.latitude, p.longitude]);
            let best = all.iter().min_by(|a, b| away(&a.1).total_cmp(&away(&b.1)));
            let (index, best) = best.unwrap();
            let expected = if away(best) < FARTHEST_KM {
                *index
            } else {
                NONE
            };
            assert_eq!(search(at, |_| true), expected, "{at:?}");
            found += (expected != NONE) as u32;
        }
        assert!(found > 30);
    }

    #[test]
    fn every_place_state_and_country_has_a_name() {
        for index in 0..first_place(form::CELLS) {
            let place = details(index);
            assert!(name_at(place.name).is_some_and(|name| !name.is_empty()));
            let (_, home, _) = state(place.state);
            let (key, continent, _) = country(home);
            assert!(name(key).is_some() && name(continent).is_some());
        }
        let count = (table().countries - table().states) / form::STATE;
        let mut keys: Vec<i64> = (0..count).map(|i| state(i).0).collect();
        keys.sort_unstable();
        assert!(keys.windows(2).all(|pair| pair[0] != pair[1]), "mixed up");
        assert_eq!(name(5), None);
    }

    /// Run with: cargo test --release -p memories-places -- --ignored --nocapture
    #[test]
    #[ignore = "measurement"]
    fn measure_a_million_photos() {
        // 40,000 different spots around a thousand places.
        let spots = (0..1_000_000).map(|i: i32| {
            let place = i / 1000 % 1000;
            let near = i % 40 * STEP;
            [35_000_000 + place * 17_000 + near, place * 23_000]
        });
        for level in [Level::Town, Level::Country] {
            let start = std::time::Instant::now();
            let found = keys(spots.clone(), level).flatten().count();
            println!("{found} photos by {}: {:?}", level.name(), start.elapsed());
        }
    }
}
