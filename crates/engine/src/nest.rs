//! Groups inside groups, such as "Magfest" inside "Conventions".
//!
//! Nothing new is stored for that: a group can have values like a photo, and one inside
//! another has that one as its value. So everything that is true for the photos of the outer
//! group is true for those of the inner one, also in the search.

use memories_catalog::{fields, By, Clause, Fields, Thing, Value};
use memories_cluster::{Criterion, MAX_LEVELS};
use std::collections::HashMap;

/// So many groups can be inside each other. The rest is shown in the last of them.
pub const DEEPEST: usize = 5;

/// What stands for a value of a field in the catalog.
pub(crate) fn thing(field: u32, value: u32) -> Thing {
    Thing::Group(vec![Clause {
        by: By::Field(field),
        key: value.into(),
    }])
}

/// The value inside, if this stands for one of the field.
fn inside(thing: &Thing, field: u32) -> Option<u32> {
    match thing {
        Thing::Group(clauses) => match &clauses[..] {
            [only] if only.by == By::Field(field) => only.value(),
            _ => None,
        },
        Thing::Search(_) => None,
    }
}

/// The value around each value of a field that is inside another one.
pub fn around(all: &Fields, field: u32) -> HashMap<u32, u32> {
    let mut out = HashMap::new();
    if field != fields::GROUP {
        // A photo is shown with each of its keywords, however they belong together.
        return out;
    }
    for outer in all.values_of(field) {
        let inner = outer.things.iter().filter_map(|thing| inside(thing, field));
        for inner in inner.filter(|inner| *inner != outer.id) {
            out.entry(inner).or_insert(outer.id);
        }
    }
    out
}

/// From the outermost value to this one.
pub fn path(around: &HashMap<u32, u32>, value: u32) -> Vec<u32> {
    let mut out = vec![value];
    let mut next = around.get(&value);
    // It could go in a circle, if two programs have changed the catalog.
    while let Some(outer) = next.filter(|outer| !out.contains(outer) && out.len() < DEEPEST) {
        out.push(*outer);
        next = around.get(outer);
    }
    out.reverse();
    out
}

/// The criteria with a level for each step that groups are inside others.
pub(crate) fn expanded(criteria: &[Criterion], fields: &Fields) -> Vec<Criterion> {
    let chosen = criteria
        .iter()
        .filter(|criterion| !matches!(criterion, Criterion::Inner(..)));
    let mut spare = MAX_LEVELS.saturating_sub(chosen.clone().count());
    let mut out = Vec::new();
    for criterion in chosen {
        out.push(*criterion);
        let Criterion::Field(id) = criterion else {
            continue;
        };
        let around = around(fields, *id);
        let steps = around.keys().map(|value| path(&around, *value).len() - 1);
        let steps = steps.max().unwrap_or(0).min(spare);
        spare -= steps;
        out.extend((1..=steps).map(|step| Criterion::Inner(*id, step as u8)));
    }
    out
}

/// For [`memories_cluster::Field::paths`], and which rows are left if a photo is not also
/// directly in a group around one that it is in.
pub(crate) fn paths(
    fields: &Fields,
    field: u32,
    values: &[&Value],
    members: &mut Vec<(u32, u32)>,
) -> Vec<Vec<u32>> {
    let around = around(fields, field);
    if around.is_empty() {
        return Vec::new();
    }
    let index = |id: u32| values.iter().position(|value| value.id == id);
    let paths: Vec<Vec<u32>> = values
        .iter()
        .map(|value| {
            let path = path(&around, value.id).into_iter().filter_map(index);
            path.map(|index| index as u32).collect()
        })
        .collect();
    let mut left = Vec::with_capacity(members.len());
    for own in members.chunk_by(|a, b| a.0 == b.0) {
        let is_around = |value: u32| {
            own.iter()
                .any(|(_, other)| *other != value && paths[*other as usize].contains(&value))
        };
        left.extend(own.iter().filter(|(_, value)| !is_around(*value)).copied());
    }
    *members = left;
    paths
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_catalog::Field;
    use std::sync::Arc;

    fn fields(inside: &[(u32, u32)], count: u32) -> Fields {
        let value = |id| Value {
            id,
            field: 1,
            name: format!("v{id}"),
            photos: Default::default(),
            things: {
                let own = inside.iter().filter(|(_, outer)| *outer == id);
                Arc::new(own.map(|(inner, _)| thing(1, *inner)).collect())
            },
            color: 0,
            unions: Default::default(),
        };
        Fields {
            fields: vec![Field {
                id: 1,
                name: "Group".into(),
                exclusive: false,
            }],
            values: (10..10 + count).map(value).collect(),
        }
    }

    #[test]
    fn levels_follow_the_deepest_group() {
        let group = Criterion::Field(1);
        let criteria = [group, Criterion::Year];
        assert_eq!(expanded(&criteria, &fields(&[], 3)), criteria);
        let nested = fields(&[(11, 10), (12, 11), (13, 10)], 5);
        let expected = [
            group,
            Criterion::Inner(1, 1),
            Criterion::Inner(1, 2),
            Criterion::Year,
        ];
        assert_eq!(expanded(&criteria, &nested), expected);
        assert_eq!(expanded(&expected, &nested), expected, "not twice");
        assert_eq!(path(&around(&nested, 1), 12), [10, 11, 12]);
    }

    #[test]
    fn circles_and_endless_chains_end() {
        let circle = fields(&[(11, 10), (10, 11), (12, 12)], 3);
        assert_eq!(expanded(&[Criterion::Field(1)], &circle).len(), 2);
        let chain: Vec<(u32, u32)> = (0..30).map(|i| (11 + i, 10 + i)).collect();
        let chain = fields(&chain, 31);
        let four = [
            Criterion::Day,
            Criterion::Field(1),
            Criterion::Year,
            Criterion::Device,
        ];
        let all = expanded(&four, &chain);
        assert_eq!(all.len(), MAX_LEVELS);
        assert_eq!(expanded(&[Criterion::Field(1)], &chain).len(), DEEPEST);
    }
}
