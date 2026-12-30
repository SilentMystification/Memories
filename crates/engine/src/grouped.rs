//! The group of the user that a photo gets its color from, for the view that shows groups
//! rather than labels.

use crate::nest;
use crate::scene::Scene;
use memories_catalog::fields::{Fields, Value, GROUP};
use memories_cluster::Criterion;
use std::collections::HashMap;

/// Colors that follow from the numbers of groups. Above them are those that the user has
/// chosen: see [`slot`].
pub const OWN_COLORS: u32 = 245;

/// The place of the color of a group in the palette of the UI, from 1. 0 for what is no group.
/// Up to [`OWN_COLORS`] it follows from the number of the group, and after that come the colors
/// that the user can choose.
pub fn slot(value: &Value) -> u8 {
    match (value.color, value.number) {
        _ if value.field != GROUP => 0,
        (0, 0) => 0,
        (0, number) => ((number - 1) % OWN_COLORS + 1) as u8,
        (color, _) => (OWN_COLORS + (color as u32).min(255 - OWN_COLORS)) as u8,
    }
}

/// For each photo the group that says the most about it. Of several, that is the smallest one,
/// and of one inside another, the inner one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grouped {
    /// Numbers of values by the row of the photo, 0 without a group. Empty if there are no
    /// groups at all.
    of: Vec<u32>,
    slots: HashMap<u32, u8>,
    /// How many photos each has.
    counts: HashMap<u32, u32>,
}

impl Grouped {
    /// `rows` are those of the photos in a group, among so many.
    pub(crate) fn new(all: &Fields, photos: usize, rows: impl Fn(&Value) -> Vec<u32>) -> Self {
        let around = nest::around(all, GROUP);
        let groups = all.values.iter().filter(|value| value.field == GROUP);
        let mut groups: Vec<(&Value, Vec<u32>)> = groups
            .map(|value| {
                let mut rows = rows(value);
                rows.sort_unstable();
                rows.dedup();
                (value, rows)
            })
            .filter(|(_, rows)| !rows.is_empty())
            .collect();
        if groups.is_empty() {
            return Self::default();
        }
        // What says more comes later and stays.
        groups.sort_by_cached_key(|(value, rows)| {
            let depth = nest::path(&around, value.id).len();
            (std::cmp::Reverse(rows.len()), depth, value.id)
        });
        let mut of = vec![0; photos];
        for (value, rows) in &groups {
            for row in rows {
                if let Some(of) = of.get_mut(*row as usize) {
                    *of = value.id;
                }
            }
        }
        let slots = groups.iter().map(|(value, _)| (value.id, slot(value)));
        Self {
            of,
            slots: slots.collect(),
            counts: groups.iter().map(|(v, r)| (v.id, r.len() as u32)).collect(),
        }
    }

    /// The value that stands for the group of a photo.
    pub fn of(&self, row: u32) -> Option<u32> {
        self.of.get(row as usize).copied().filter(|id| *id > 0)
    }

    /// How many photos a group has, with those of the groups inside of it.
    pub fn count(&self, group: u32) -> u32 {
        self.counts.get(&group).copied().unwrap_or(0)
    }

    pub(crate) fn slot_of(&self, group: Option<u32>) -> u8 {
        let slot = group.and_then(|id| self.slots.get(&id));
        slot.copied().unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.of.is_empty()
    }
}

impl Scene {
    /// The value for the group of the user that a group on the screen is, or is in.
    pub(crate) fn group_around(&self, group: u32) -> Option<u32> {
        let groups = &self.layout.groups;
        let mut next = Some(group);
        // As many as there can be around each other.
        for _ in 0..=u8::MAX {
            let index = next?;
            let group = groups.get(index as usize)?;
            let level = (group.depth as usize).checked_sub(1)?;
            let by = self.criteria.get(level);
            if matches!(
                by,
                Some(Criterion::Field(GROUP) | Criterion::Inner(GROUP, _))
            ) {
                let value = u32::try_from(group.key).ok();
                let value = value.and_then(|value| self.snapshot.fields.value(value));
                return value.filter(|v| v.field == GROUP).map(|v| v.id);
            }
            next = Some(group.parent).filter(|parent| *parent != index);
        }
        None
    }

    /// The value for the group that a photo of the scene has its color from.
    pub fn group_of_photo(&self, index: usize) -> Option<u32> {
        let shown = self.group_around(self.base.get(index)?.group);
        shown.or_else(|| self.grouped.of(self.layout.photos.get(index)?.row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_catalog::{By, Clause, Thing};
    use std::sync::Arc;

    fn value(id: u32, field: u32, number: u32, color: u8) -> Value {
        Value {
            id,
            field,
            name: format!("v{id}"),
            photos: Default::default(),
            things: Default::default(),
            color,
            number,
            emblem: 0,
            trip: None,
            unions: Default::default(),
        }
    }

    #[test]
    fn the_smallest_and_innermost_group_gives_the_color() {
        let mut outer = value(1, GROUP, 1, 0);
        let by = By::Field(GROUP);
        outer.things = Arc::new(vec![Thing::Group(vec![Clause { by, key: 2 }])]);
        let values = vec![
            outer,
            value(2, GROUP, 2, 0),
            value(3, GROUP, 3, 4),
            value(4, GROUP + 3, 0, 0),
        ];
        let all = Fields {
            fields: Vec::new(),
            values,
        };
        let rows = |value: &Value| match value.id {
            // As large as the one inside of it.
            1 | 2 => vec![0, 1, 2],
            3 => vec![2, 3],
            _ => vec![4, 5],
        };
        let grouped = Grouped::new(&all, 6, rows);
        let of: Vec<u32> = (0..7).map(|row| grouped.of(row).unwrap_or(0)).collect();
        assert_eq!(of, [2, 2, 3, 3, 0, 0, 0]);
        let slots = [Some(2), Some(3), None].map(|group| grouped.slot_of(group) as u32);
        assert_eq!(slots, [2, OWN_COLORS + 4, 0]);
        assert_eq!([1, 3, 4].map(|id| grouped.count(id)), [3, 2, 0]);
        assert!(Grouped::new(&all, 6, |_| Vec::new()).is_empty());
    }

    #[test]
    fn each_number_has_a_place_of_its_own_until_there_are_very_many() {
        let slots: std::collections::HashSet<u8> = (1..=OWN_COLORS)
            .map(|number| slot(&value(1, GROUP, number, 0)))
            .collect();
        assert_eq!(slots.len() as u32, OWN_COLORS);
        assert_eq!(slot(&value(1, GROUP, OWN_COLORS + 1, 0)), 1);
        assert_eq!(slot(&value(1, GROUP, 9, 200)), 255);
        assert_eq!(slot(&value(1, GROUP + 1, 9, 2)), 0);
    }
}
