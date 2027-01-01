//! A trip as a way over the map: where it stopped, in the order of time, and which photos show
//! each stop. Made from what is known already. Nothing is stored.

use crate::scene::Mark;
use crate::Scene;
use memories_catalog::{Columns, NO_DATE, NO_LOCATION};
use memories_core::PhotoId;
use memories_places::{kilometers, map::project};
use std::collections::{HashMap, HashSet};

/// Photos that were taken one after the other around one place.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    /// In the middle of its photos on the map, each side from 0 to 1.
    pub at: [f64; 2],
    /// Where the first photo of it was taken.
    pub place: [i32; 2],
    /// By time. Those without a place are at the stop before them.
    pub photos: Vec<PhotoId>,
    /// A few of them, for the whole time of the stop.
    pub shown: Vec<PhotoId>,
    /// Of the first and of the last photo.
    pub times: (i64, i64),
    /// All places are only guessed.
    pub guessed: bool,
}

/// Photos shown of one stop.
const MOST_SHOWN: usize = 6;
/// More stops than this are too many to look at. Then they are larger.
const MOST_STOPS: usize = 60;
/// A stop reaches this part of the way that the trip reaches.
const PART: f64 = 0.02;
/// Kilometers that a stop reaches at least, and at most.
const REACH: [f64; 2] = [0.3, 25.0];

struct Shot {
    row: usize,
    taken: i64,
    at: Option<[i32; 2]>,
}

/// The stops of these photos. Left out are photos without a date, those that the user has
/// rejected, and files of which another one shows the same. Empty if nothing has a place.
pub fn story(scene: &Scene, photos: &[PhotoId]) -> Vec<Stop> {
    let copies = scene.versions.values().flat_map(|all| all.iter().skip(1));
    let hidden: HashSet<&PhotoId> = copies.chain(scene.live.values()).collect();
    let rejected = |photo| scene.marks.get(photo).and_then(|mark| mark.picked) == Some(false);
    let wanted = photos
        .iter()
        .filter(|photo| !hidden.contains(photo) && !rejected(photo));
    stops(&scene.snapshot.photos, wanted, &scene.marks)
}

fn stops<'a>(
    photos: &Columns,
    wanted: impl Iterator<Item = &'a PhotoId>,
    marks: &HashMap<PhotoId, Mark>,
) -> Vec<Stop> {
    let shot = |photo: &PhotoId| {
        let row = photos.position(*photo)?;
        let (taken, at) = (photos.taken[row], photos.location[row]);
        let usable = taken != NO_DATE && photos.width[row] > 0 && photos.height[row] > 0;
        let at = (at != NO_LOCATION).then_some(at);
        usable.then_some(Shot { row, taken, at })
    };
    let mut shots: Vec<Shot> = wanted.filter_map(shot).collect();
    shots.sort_by_key(|shot| (shot.taken, shot.row));
    let Some(first) = shots.iter().find_map(|shot| shot.at) else {
        return Vec::new();
    };
    let far = shots.iter().filter_map(|shot| shot.at);
    let far = far.map(|at| kilometers(first, at)).fold(0.0, f64::max);
    let mut reach = (PART * far).clamp(REACH[0], REACH[1]);
    let mut groups = parted(&shots, first, reach);
    while groups.len() > MOST_STOPS {
        reach *= 1.5;
        groups = parted(&shots, first, reach);
    }
    groups
        .iter()
        .map(|group| stop(photos, group, marks))
        .collect()
}

/// A new stop begins with a photo that is farther away from the first one of the last stop.
fn parted(shots: &[Shot], first: [i32; 2], reach: f64) -> Vec<&[Shot]> {
    let mut out = Vec::new();
    let (mut begin, mut place) = (0, first);
    for (i, shot) in shots.iter().enumerate() {
        if let Some(at) = shot.at.filter(|at| kilometers(place, *at) > reach) {
            out.push(&shots[begin..i]);
            (begin, place) = (i, at);
        }
    }
    out.push(&shots[begin..]);
    out
}

fn stop(photos: &Columns, shots: &[Shot], marks: &HashMap<PhotoId, Mark>) -> Stop {
    let places: Vec<[i32; 2]> = shots.iter().filter_map(|shot| shot.at).collect();
    let mut at = [0.0; 2];
    for place in &places {
        let here = project(*place);
        (0..2).for_each(|i| at[i] += here[i] / places.len() as f64);
    }
    let id = |shot: &Shot| photos.id[shot.row];
    // The best one of each part of the time there.
    let parts = shots.len().min(MOST_SHOWN);
    let best = |part: usize| {
        let range = part * shots.len() / parts..(part + 1) * shots.len() / parts;
        let middle = (range.start + range.end - 1) / 2;
        let value = |i: &usize| {
            let mark = marks.get(&id(&shots[*i]));
            let picked = mark.is_some_and(|mark| mark.picked == Some(true));
            let stars = mark.map_or(0, |mark| mark.stars);
            (picked, stars, std::cmp::Reverse(i.abs_diff(middle)))
        };
        range.max_by_key(value).map(|i| id(&shots[i]))
    };
    let mut located = shots.iter().filter(|shot| shot.at.is_some());
    Stop {
        at,
        place: places[0],
        photos: shots.iter().map(id).collect(),
        shown: (0..parts).filter_map(best).collect(),
        times: (shots[0].taken, shots[shots.len() - 1].taken),
        guessed: located.all(|shot| photos.guessed.contains_key(&id(shot))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROME: [i32; 2] = [41_900_000, 12_500_000];
    const MILAN: [i32; 2] = [45_460_000, 9_190_000];

    /// Minutes and places, in any order.
    fn told(all: &[(i64, Option<[i32; 2]>)]) -> (Columns, Vec<PhotoId>) {
        let photos = Columns {
            id: (1..=all.len() as u64).map(PhotoId).collect(),
            taken: all.iter().map(|one| one.0 * 60).collect(),
            location: all.iter().map(|one| one.1.unwrap_or(NO_LOCATION)).collect(),
            width: all.iter().map(|_| 600).collect(),
            height: all.iter().map(|_| 400).collect(),
            ..Default::default()
        };
        let ids = photos.id.iter().copied().collect();
        (photos, ids)
    }

    fn numbers(photos: &[PhotoId]) -> Vec<u64> {
        photos.iter().map(|photo| photo.0).collect()
    }

    #[test]
    fn a_trip_has_its_stops_in_the_order_of_time() {
        let beside = [ROME[0] + 10_000, ROME[1]];
        let all = [
            (50, Some(MILAN)),
            (0, None),
            (10, Some(ROME)),
            (30, None),
            (20, Some(beside)),
            (90, Some(ROME)),
        ];
        let (photos, ids) = told(&all);
        let found = stops(&photos, ids.iter(), &HashMap::new());
        let order: Vec<_> = found.iter().map(|stop| numbers(&stop.photos)).collect();
        // One kilometer is nothing on this trip. Those without a place are where it was then.
        assert_eq!(
            order,
            [vec![2, 3, 5, 4], vec![1], vec![6]],
            "back in Rome at the end"
        );
        assert_eq!(found[0].times, (0, 30 * 60));
        assert_eq!(found[1].at, project(MILAN));
        let (photos, ids) = told(&[(1, None)]);
        assert_eq!(stops(&photos, ids.iter(), &HashMap::new()), []);
    }

    #[test]
    fn a_few_photos_stand_for_a_stop() {
        let all: Vec<_> = (0..60).map(|i| (i, Some(ROME))).collect();
        let (photos, ids) = told(&all);
        let mut marks = HashMap::new();
        let found = stops(&photos, ids.iter(), &marks);
        assert_eq!(found[0].photos.len(), 60);
        assert_eq!(numbers(&found[0].shown), [5, 15, 25, 35, 45, 55]);
        // What the user likes comes first.
        let mark = |stars, picked| Mark {
            stars,
            color: None,
            picked,
        };
        marks.insert(PhotoId(2), mark(4, None));
        marks.insert(PhotoId(19), mark(5, None));
        marks.insert(PhotoId(20), mark(0, Some(true)));
        let found = stops(&photos, ids.iter(), &marks);
        assert_eq!(numbers(&found[0].shown), [2, 20, 25, 35, 45, 55]);
    }

    #[test]
    fn a_long_way_has_no_more_stops_than_one_can_look_at() {
        let all: Vec<_> = (0..1000)
            .map(|i| (i, Some([0, i as i32 * 100_000])))
            .collect();
        let (photos, ids) = told(&all);
        let found = stops(&photos, ids.iter(), &HashMap::new());
        assert!((10..=MOST_STOPS).contains(&found.len()), "{}", found.len());
        assert_eq!(
            found.iter().map(|stop| stop.photos.len()).sum::<usize>(),
            1000
        );
    }
}
