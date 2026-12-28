//! Journeys: days in a row far away from home, found by date and location.
//!
//! Home is where the most days of a year were spent. Photos without a location belong
//! to a journey if they are from one of its days, because many cameras have no GPS.

use memories_catalog::{Columns, NO_DATE, NO_LOCATION};
use memories_cluster::{Criterion, Level, NO_KEY};
use std::collections::{BTreeMap, HashMap};

/// Closer to home than this is no journey, in kilometers.
const AWAY_KM: f64 = 80.0;
/// Days without any located photo that do not end a journey.
const LONGEST_GAP: i64 = 2;
const SHORTEST_DAYS: i64 = 2;
/// One city names a journey if it has this share of the days.
const MAIN_PLACE: f64 = 0.5;
const DAY: i64 = 86_400;

/// Photos in each cell, and where one of them was taken.
type Cells = HashMap<[i32; 2], (u32, [i32; 2])>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trips(Vec<Trip>);

#[derive(Clone, Debug, PartialEq)]
struct Trip {
    first: i64,
    last: i64,
    name: String,
}

/// Kilometers. Exact enough to tell home from away.
fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    let across = (a[1] - b[1]).rem_euclid(360.0);
    let across = across.min(360.0 - across);
    let narrower = ((a[0] + b[0]) / 2.0).to_radians().cos();
    111.2 * (a[0] - b[0]).hypot(across * narrower)
}

/// The most frequent, and how often. The smaller one of equals, so that the result is
/// always the same.
fn most<T: Ord + Copy>(all: impl Iterator<Item = T>) -> Option<(T, usize)> {
    let mut counts: BTreeMap<T, usize> = BTreeMap::new();
    all.for_each(|one| *counts.entry(one).or_default() += 1);
    let first = counts.into_iter().rev();
    first.max_by_key(|(_, count)| *count)
}

impl Trips {
    pub(crate) fn find(photos: &Columns) -> Self {
        // Where most photos of a day were taken, in cells of a quarter of a degree.
        let mut days: BTreeMap<i64, Cells> = BTreeMap::new();
        for (taken, at) in photos.taken.iter().zip(&photos.location) {
            if *taken != NO_DATE && *at != NO_LOCATION {
                let cell = at.map(|v| v.div_euclid(250_000));
                let day = days.entry(taken.div_euclid(DAY)).or_default();
                day.entry(cell).or_insert((0, *at)).0 += 1;
            }
        }
        let days: Vec<(i64, [i32; 2], [i32; 2])> = days
            .into_iter()
            .filter_map(|(day, cells)| {
                let best = cells.into_iter().max_by_key(|(cell, (n, _))| (*n, *cell));
                best.map(|(cell, (_, at))| (day, cell, at))
            })
            .collect();
        let year = |day: i64| Criterion::Year.key(day * DAY, 0, memories_core::FolderId(0));
        let degrees = |at: [i32; 2]| at.map(|v| v as f64 / 1e6);
        let mut trips = Vec::new();
        for same_year in days.chunk_by(|a, b| year(a.0) == year(b.0)) {
            let Some((home, _)) = most(same_year.iter().map(|(_, cell, _)| *cell)) else {
                continue;
            };
            let at_home = same_year.iter().find(|(_, cell, _)| *cell == home);
            let home = at_home.map_or([0.0; 2], |(_, _, at)| degrees(*at));
            let mut current: Vec<(i64, [i32; 2])> = Vec::new();
            let mut end = |current: &mut Vec<(i64, [i32; 2])>| {
                trips.extend(Trip::of(current));
                current.clear();
            };
            for &(day, _, at) in same_year {
                let away = distance(degrees(at), home) > AWAY_KM;
                let late = current
                    .last()
                    .is_some_and(|(last, _)| day - last > LONGEST_GAP + 1);
                if !away || late {
                    end(&mut current);
                }
                if away {
                    current.push((day, at));
                }
            }
            end(&mut current);
        }
        Self(trips)
    }

    /// The first day of the journey that a photo is from, or [`NO_KEY`].
    pub(crate) fn key(&self, taken: i64) -> i64 {
        if taken == NO_DATE {
            return NO_KEY;
        }
        let day = taken.div_euclid(DAY);
        let next = self.0.partition_point(|trip| trip.first <= day);
        let trip = next.checked_sub(1).map(|i| &self.0[i]);
        trip.filter(|trip| day <= trip.last)
            .map_or(NO_KEY, |trip| trip.first)
    }

    pub(crate) fn name(&self, key: i64) -> Option<&str> {
        let found = self.0.binary_search_by_key(&key, |trip| trip.first).ok()?;
        Some(&self.0[found].name)
    }
}

impl Trip {
    fn of(days: &[(i64, [i32; 2])]) -> Option<Self> {
        let (first, last) = (days.first()?.0, days.last()?.0);
        if last - first + 1 < SHORTEST_DAYS {
            return None;
        }
        let main = |level| {
            let places = memories_places::keys(days.iter().map(|(_, at)| *at), level);
            let (key, count) = most(places.flatten())?;
            let mostly = count as f64 >= MAIN_PLACE * days.len() as f64;
            memories_places::name(key).filter(|_| mostly)
        };
        let levels = [Level::City, Level::State, Level::Country, Level::Continent];
        let place = levels.into_iter().find_map(main).unwrap_or("Journey");
        let month = Criterion::Month.key(first * DAY, 0, memories_core::FolderId(0));
        const MONTHS: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        let name = MONTHS[month.rem_euclid(12) as usize];
        Some(Self {
            first,
            last,
            name: format!("{place}, {name} {}", month.div_euclid(12)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: [i32; 2] = [52_499_000, 13_403_000];
    const ROME: [i32; 2] = [41_902_800, 12_496_400];
    const FLORENCE: [i32; 2] = [43_769_600, 11_255_800];

    fn photos(days: &[(i64, Option<[i32; 2]>)]) -> Columns {
        Columns {
            created: Default::default(),
            directory: Default::default(),
            directories: Default::default(),
            taken: days
                .iter()
                .map(|(day, _)| (19_500 + day) * DAY + 5)
                .collect(),
            location: days
                .iter()
                .map(|(_, at)| at.unwrap_or(NO_LOCATION))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn days_in_a_row_far_from_home_are_a_journey() {
        // 19,500 is 2023-05-23.
        let mut days: Vec<_> = (0..30).map(|day| (day, Some(HOME))).collect();
        days.extend([(40, Some(ROME)), (41, Some(ROME)), (42, None)]);
        days.extend([(43, Some(FLORENCE)), (44, Some(ROME))]);
        // Too far apart to be the same, and a single day.
        days.push((60, Some(ROME)));
        days.push((70, Some(HOME)));
        let trips = Trips::find(&photos(&days));
        assert_eq!(trips.0.len(), 1, "{trips:?}");
        let key = |day: i64| trips.key((19_500 + day) * DAY + 70_000);
        assert_eq!(key(40), 19_540);
        assert_eq!(key(42), 19_540, "also without a location");
        assert_eq!(key(44), 19_540);
        for not in [0, 39, 45, 60, 70, -500] {
            assert_eq!(key(not), NO_KEY, "{not}");
        }
        assert_eq!(trips.name(19_540), Some("Rome, July 2023"));
        assert_eq!((trips.name(5), trips.key(NO_DATE)), (None, NO_KEY));
    }

    #[test]
    fn without_locations_there_are_none() {
        assert_eq!(Trips::find(&photos(&[])), Trips::default());
        assert_eq!(
            Trips::find(&photos(&[(1, None), (2, None)])),
            Trips::default()
        );
        // Always at the same place, wherever that is.
        let home: Vec<_> = (0..9).map(|day| (day, Some(ROME))).collect();
        assert_eq!(Trips::find(&photos(&home)), Trips::default());
    }
}
