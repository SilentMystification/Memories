//! Guesses who faces are, from those that the user has confirmed. Nothing is trained: every
//! confirmed face is one more example of a person, so it gets better with each. Guesses never
//! count as examples, or a mistake would feed itself. If the user has only said who is in a
//! photo, a face that can be nobody else is an example too, if it is like the others of that
//! person.

use std::collections::{BTreeMap, HashMap};

/// The numbers of a face with 8 bits each, scaled so that the largest is 127.
pub fn packed(numbers: &[f32]) -> Vec<i8> {
    let most = numbers.iter().fold(0.0f32, |most, n| most.max(n.abs()));
    let scale = if most > 0.0 { 127.0 / most } else { 0.0 };
    let small = numbers.iter().map(|n| (n * scale).round() as i8);
    small.collect()
}

/// Of so many confirmed faces of a person, evenly chosen, the most alike are used.
const EXAMPLES: usize = 32;
const NEAREST: usize = 3;
/// How much more alike than the makers of a model say two faces have to be. They compare two
/// faces; here, each is compared with thousands.
const CAREFUL: f32 = 0.06;
/// Unknown faces are put together only if they are even more alike.
const TOGETHER: f32 = 0.06;
/// Whoever said that a face is not a person wants less of its kind.
const DENIED: f32 = 0.02;
const HIGHEST: f32 = 0.92;
/// Faces are compared with groups near these many points only, if there are many groups.
const POINTS: usize = 96;
const NEAR_POINTS: usize = 4;
const MANY: usize = 2000;

/// A face, and what the user has said about it.
#[derive(Clone, Debug)]
pub struct One<'a> {
    pub face: u32,
    pub numbers: &'a [i8],
    pub person: Option<u32>,
    /// The only one it can be, by what the user has said about the photo.
    pub likely: Option<u32>,
    pub not: Vec<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guesses {
    /// Faces that are probably a person, by person, the most alike first.
    pub maybe: BTreeMap<u32, Vec<(u32, f32)>>,
    /// Faces that are probably the same person, whom nobody has named, the largest group
    /// first. Those that are like no other are left out.
    pub unknown: Vec<Vec<u32>>,
}

/// With length 1.
fn unit(numbers: &[i8]) -> Option<Vec<f32>> {
    let numbers: Vec<f32> = numbers.iter().map(|n| *n as f32).collect();
    normal(&numbers)
}

fn normal(numbers: &[f32]) -> Option<Vec<f32>> {
    let length = numbers.iter().map(|n| n * n).sum::<f32>().sqrt();
    (length > 0.0).then(|| numbers.iter().map(|n| n / length).collect())
}

fn alike(a: &[f32], b: &[f32]) -> f32 {
    crate::likeness(a, b)
}

/// How much a face is like a person: like the nearest of the examples.
fn like_person(face: &[f32], examples: &[&[f32]]) -> f32 {
    let mut best = [f32::MIN; NEAREST];
    for example in examples {
        let mut own = alike(face, example);
        for best in &mut best {
            if own > *best {
                std::mem::swap(&mut own, best);
            }
        }
    }
    let used = &best[..examples.len().min(NEAREST)];
    match used.is_empty() {
        true => f32::MIN,
        false => used.iter().sum::<f32>() / used.len() as f32,
    }
}

/// Those of the faces that are really of one person, as far as one can tell. Somebody can be
/// assigned to all photos of a party, also to those with others in them.
fn believed<'a>(likely: &[&'a [f32]], known: &[&[f32]], same: f32) -> Vec<&'a [f32]> {
    if !known.is_empty() {
        let fits = likely
            .iter()
            .filter(|face| like_person(face, known) >= same);
        return fits.copied().collect();
    }
    // Most of them have to be alike, or nobody knows which of them it is.
    let step = likely.len().div_ceil(2 * EXAMPLES).max(1);
    let some: Vec<&[f32]> = likely.iter().step_by(step).copied().collect();
    let fits = |face: &&&'a [f32]| {
        let like = some.iter().filter(|other| alike(face, other) >= same);
        2 * like.count() > some.len()
    };
    some.iter().filter(fits).copied().collect()
}

/// `count` of them, evenly chosen.
fn thin_out(faces: &mut Vec<&[f32]>, count: usize) {
    if faces.len() > count {
        let step = faces.len() as f32 / count.max(1) as f32;
        *faces = (0..count)
            .map(|i| faces[(i as f32 * step) as usize])
            .collect();
    }
}

/// `same` is what the makers of the model say, see [`crate::Describer::same`].
/// `stop` is asked again and again; if it says so, there is no result.
pub fn guess(all: &[One], same: f32, stop: &dyn Fn() -> bool) -> Option<Guesses> {
    let units: Vec<Option<Vec<f32>>> = all.iter().map(|one| unit(one.numbers)).collect();
    let mut examples: BTreeMap<u32, Vec<&[f32]>> = BTreeMap::new();
    for (one, unit) in all.iter().zip(&units) {
        if let (Some(person), Some(unit)) = (one.person, unit) {
            examples.entry(person).or_default().push(unit);
        }
    }
    for own in examples.values_mut() {
        thin_out(own, EXAMPLES);
    }
    let mut likely: BTreeMap<u32, Vec<&[f32]>> = BTreeMap::new();
    for (one, unit) in all.iter().zip(&units) {
        let person = one.likely.filter(|person| !one.not.contains(person));
        let person = person.filter(|_| one.person.is_none());
        if let (Some(person), Some(unit)) = (person, unit) {
            likely.entry(person).or_default().push(unit);
        }
    }
    for (person, faces) in likely {
        if stop() {
            return None;
        }
        let known = examples.entry(person).or_default();
        let mut more = believed(&faces, known, same);
        // Confirmed ones count first.
        thin_out(&mut more, EXAMPLES - known.len());
        known.extend(more);
    }
    examples.retain(|_, own| !own.is_empty());
    // Each person has a limit of their own, which rises with every "this is not Anna".
    let mut limits: HashMap<u32, f32> = HashMap::new();
    for (one, unit) in all.iter().zip(&units) {
        for person in &one.not {
            if let (Some(unit), Some(own)) = (unit, examples.get(person)) {
                let limit = limits.entry(*person).or_insert(same + CAREFUL);
                let denied = like_person(unit, own) + DENIED;
                *limit = limit.max(denied).min(HIGHEST);
            }
        }
    }

    let mut out = Guesses::default();
    let mut left: Vec<(u32, &[f32])> = Vec::new();
    for (i, (one, unit)) in all.iter().zip(&units).enumerate() {
        if i % 256 == 0 && stop() {
            return None;
        }
        let Some(unit) = unit.as_ref().filter(|_| one.person.is_none()) else {
            continue;
        };
        let may = examples
            .iter()
            .filter(|(person, _)| !one.not.contains(person));
        let likes = may.map(|(person, own)| (*person, like_person(unit, own)));
        let best = likes.max_by(|a, b| a.1.total_cmp(&b.1));
        let limit = |person| limits.get(&person).copied().unwrap_or(same + CAREFUL);
        match best.filter(|(person, like)| *like >= limit(*person)) {
            Some((person, like)) => {
                out.maybe.entry(person).or_default().push((one.face, like));
            }
            None => left.push((one.face, unit)),
        }
    }
    for own in out.maybe.values_mut() {
        own.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    }
    out.unknown = together(&left, same + CAREFUL + TOGETHER, stop)?;
    Some(out)
}

/// Faces that are alike, by the mean of each group.
struct Group {
    sum: Vec<f32>,
    mean: Vec<f32>,
    faces: Vec<u32>,
}

fn together(faces: &[(u32, &[f32])], limit: f32, stop: &dyn Fn() -> bool) -> Option<Vec<Vec<u32>>> {
    // Points spread over all faces. A group is near some of them, and so is a face like it.
    let step = (faces.len() / POINTS).max(1);
    let points: Vec<&[f32]> = faces
        .iter()
        .step_by(step)
        .take(POINTS)
        .map(|f| f.1)
        .collect();
    let near = |face: &[f32]| -> Vec<usize> {
        let mut likes: Vec<(f32, usize)> = points
            .iter()
            .enumerate()
            .map(|(i, point)| (alike(face, point), i))
            .collect();
        likes.sort_by(|a, b| b.0.total_cmp(&a.0));
        likes
            .into_iter()
            .take(NEAR_POINTS)
            .map(|(_, i)| i)
            .collect()
    };
    let mut groups: Vec<Group> = Vec::new();
    let mut at_point: Vec<Vec<usize>> = vec![Vec::new(); points.len()];
    for (i, (face, unit)) in faces.iter().enumerate() {
        if i % 64 == 0 && stop() {
            return None;
        }
        let points = near(unit);
        let best = |indices: &mut dyn Iterator<Item = usize>| {
            let likes = indices.map(|index| (alike(unit, &groups[index].mean), index));
            likes.max_by(|a, b| a.0.total_cmp(&b.0))
        };
        let found = match groups.len() > MANY {
            true => best(&mut points.iter().flat_map(|p| at_point[*p].iter().copied())),
            false => best(&mut (0..groups.len())),
        };
        match found.filter(|(like, _)| *like >= limit) {
            Some((_, index)) => {
                let group = &mut groups[index];
                group.faces.push(*face);
                let parts = group.sum.iter_mut().zip(*unit);
                parts.for_each(|(sum, n)| *sum += n);
                group.mean = normal(&group.sum).unwrap_or_else(|| unit.to_vec());
            }
            None => {
                for point in points {
                    at_point[point].push(groups.len());
                }
                groups.push(Group {
                    sum: unit.to_vec(),
                    mean: unit.to_vec(),
                    faces: vec![*face],
                });
            }
        }
    }
    // Groups of the same person that began with faces that were less alike.
    groups.sort_by_key(|group| (std::cmp::Reverse(group.faces.len()), group.faces[0]));
    let several = groups.iter().filter(|group| group.faces.len() > 1).count();
    let singles = groups.split_off(several);
    let mut joined: Vec<Group> = Vec::new();
    for (i, group) in groups.into_iter().chain(singles).enumerate() {
        if i % 64 == 0 && stop() {
            return None;
        }
        let likes = joined.iter().enumerate();
        let likes = likes.map(|(index, other)| (alike(&group.mean, &other.mean), index));
        match likes.max_by(|a, b| a.0.total_cmp(&b.0)) {
            Some((like, index)) if like >= limit => {
                let own = &mut joined[index];
                own.faces.extend(group.faces);
                let parts = own.sum.iter_mut().zip(&group.sum);
                parts.for_each(|(sum, n)| *sum += n);
                if let Some(mean) = normal(&own.sum) {
                    own.mean = mean;
                }
            }
            // One that is alone cannot be found again by others that are alone.
            _ if group.faces.len() > 1 => joined.push(group),
            _ => {}
        }
    }
    joined.sort_by_key(|group| (std::cmp::Reverse(group.faces.len()), group.faces[0]));
    Some(joined.into_iter().map(|group| group.faces).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers that look random, the same every time.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self) -> f32 {
            // About normal, from -3 to 3.
            let mut one = || {
                self.0 ^= self.0 << 13;
                self.0 ^= self.0 >> 7;
                self.0 ^= self.0 << 17;
                (self.0 % 10_000) as f32 / 10_000.0
            };
            (one() + one() + one() + one() + one() + one()) - 3.0
        }

        fn numbers(&mut self) -> Vec<f32> {
            let numbers: Vec<f32> = (0..128).map(|_| self.roll()).collect();
            normal(&numbers).unwrap()
        }

        /// A face of somebody, which is as much like another one of them as `like` squared.
        fn face(&mut self, person: &[f32], like: f32) -> Vec<i8> {
            let other = self.numbers();
            let rest = (1.0 - like * like).sqrt();
            let mixed = person.iter().zip(&other).map(|(a, b)| a * like + b * rest);
            packed(&mixed.collect::<Vec<_>>())
        }
    }

    /// Of `people`, each with `count` faces in turns. The person of a face is its number
    /// modulo `people`.
    fn crowd(people: usize, count: usize, like: f32, seed: u64) -> Vec<Vec<i8>> {
        let mut dice = Dice(seed);
        let who: Vec<Vec<f32>> = (0..people).map(|_| dice.numbers()).collect();
        (0..people * count)
            .map(|i| dice.face(&who[i % people], like))
            .collect()
    }

    fn ones(faces: &[Vec<i8>]) -> Vec<One<'_>> {
        faces
            .iter()
            .enumerate()
            .map(|(face, numbers)| One {
                face: face as u32,
                numbers,
                person: None,
                likely: None,
                not: Vec::new(),
            })
            .collect()
    }

    const SAME: f32 = 0.363;

    fn run(all: &[One]) -> Guesses {
        guess(all, SAME, &|| false).unwrap()
    }

    #[test]
    fn unknown_people_are_told_apart() {
        for seed in 1..=20 {
            let faces = crowd(12, 15, 0.82, seed * 7919);
            let found = run(&ones(&faces));
            assert!(found.maybe.is_empty());
            for group in &found.unknown {
                let who = group[0] % 12;
                assert!(
                    group.iter().all(|face| face % 12 == who),
                    "{seed}: {group:?}"
                );
            }
            let found: usize = found.unknown.iter().map(Vec::len).sum();
            assert!(found > 12 * 15 * 9 / 10, "{seed}: {found} of 180");
        }
    }

    /// The more faces the user has confirmed, the more others are found.
    #[test]
    fn it_gets_better_with_every_confirmed_face() {
        // Faces that differ much: light, age, from the side.
        let faces = crowd(20, 40, 0.70, 77);
        let found = |confirmed: usize| {
            let mut all = ones(&faces);
            for one in all.iter_mut().take(20 * confirmed) {
                one.person = Some(100 + one.face % 20);
            }
            let found = run(&all);
            let mut right = 0;
            for (person, own) in &found.maybe {
                for (face, _) in own {
                    assert_eq!(100 + face % 20, *person, "never the wrong one here");
                    right += 1;
                }
            }
            right as f32 / (20 * (40 - confirmed)) as f32
        };
        let shares = [1, 3, 10, 25].map(found);
        assert!(shares.is_sorted(), "{shares:?}");
        assert!(shares[3] > shares[0] + 0.1, "{shares:?}");
    }

    /// Somebody who was only assigned to photos is found in others too.
    #[test]
    fn who_is_in_a_photo_helps_to_find_the_face() {
        let faces = crowd(6, 30, 0.80, 31);
        let found = |all: &[One]| run(all).maybe.remove(&7).unwrap_or_default();
        let anna = |face: u32| face.is_multiple_of(6);
        let mut all = ones(&faces);
        for one in all.iter_mut().take(30).filter(|one| anna(one.face)) {
            one.likely = Some(7);
        }
        let own = found(&all);
        assert!(own.len() > 15, "{}", own.len());
        assert!(own.iter().all(|(face, _)| anna(*face)));
        // To everybody at a party: they are not all Anna, and nobody knows who is.
        all.iter_mut().take(60).for_each(|one| one.likely = Some(7));
        assert_eq!(found(&all), []);
        // With one confirmed face it is clear which of them are.
        all[0].person = Some(7);
        let own = found(&all);
        assert!(own.len() > 15, "{}", own.len());
        assert!(own.iter().all(|(face, _)| anna(*face)));
        // What was denied counts more.
        let mut all = ones(&faces);
        (all[0].likely, all[0].not) = (Some(7), vec![7]);
        assert_eq!(found(&all), []);
    }

    #[test]
    fn what_the_user_denies_is_not_suggested_again() {
        let faces = crowd(2, 30, 0.80, 99);
        let mut all = ones(&faces);
        all[0].person = Some(7);
        let before = run(&all).maybe[&7].clone();
        // The one that is least like the person is said to be somebody else.
        let (denied, like) = *before.last().unwrap();
        all[denied as usize].not = vec![7];
        let after = run(&all).maybe.remove(&7).unwrap_or_default();
        assert!(after.iter().all(|(face, _)| *face != denied));
        assert!(
            after.iter().all(|(_, other)| *other > like),
            "nothing like it either"
        );
        assert!(after.len() < before.len());
        // Confirmed ones are never suggested, and a stopped search has no result.
        assert!(before.iter().all(|(face, _)| *face != 0));
        assert_eq!(guess(&all, SAME, &|| true), None);
        assert_eq!(run(&[]), Guesses::default());
    }

    /// Whatever the user says in whatever order, every face is in one place at most, and what
    /// was said is respected.
    #[test]
    fn no_answers_of_the_user_break_anything() {
        let faces = crowd(8, 12, 0.78, 4242);
        for seed in 1..=60u64 {
            let mut dice = Dice(seed * 104_729);
            let mut pick = |sides: usize| ((dice.roll() + 3.0) * 1000.0) as usize % sides;
            let mut all = ones(&faces);
            for _ in 0..pick(60) {
                let one = &mut all[pick(96)];
                match pick(3) {
                    0 => one.person = Some(pick(5) as u32),
                    1 => one.person = None,
                    _ => one.not.push(pick(5) as u32),
                }
            }
            all[pick(96)].numbers = &[];
            let found = run(&all);
            let mut seen = std::collections::HashSet::new();
            for (person, own) in &found.maybe {
                for (face, like) in own {
                    let one = &all[*face as usize];
                    assert!(one.person.is_none() && !one.not.contains(person));
                    assert!(*like >= SAME + CAREFUL && seen.insert(*face));
                }
            }
            for group in &found.unknown {
                assert!(group.len() > 1);
                for face in group {
                    assert!(all[*face as usize].person.is_none() && seen.insert(*face));
                }
            }
            assert_eq!(run(&all), found, "the same again");
        }
    }

    #[test]
    #[ignore = "measures"]
    fn speed_with_many_faces() {
        let faces = crowd(3000, 20, 0.80, 11);
        let mut all = ones(&faces);
        for one in all.iter_mut().take(3000 * 2) {
            let person = one.face % 3000;
            one.person = (person < 150).then_some(person);
        }
        let start = std::time::Instant::now();
        let found = run(&all);
        let unknown: usize = found.unknown.iter().map(Vec::len).sum();
        let maybe: usize = found.maybe.values().map(Vec::len).sum();
        println!("{:?}: {maybe} and {unknown} of 60000", start.elapsed());
    }
}
