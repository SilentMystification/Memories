//! Which groups have become part of others. The one that is left has all photos, and remembers
//! which came from where, so that they can be separated again. The others cannot be found by
//! their names any more.

use crate::fields::{add, remove, Fields, Value, GROUP};
use crate::graph::{self, Thing};
use crate::writer::{Catalog, Reply};
use crate::Error;
use memories_core::PhotoId;
use rusqlite::{params, Connection};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// A value that has become part of another one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Union {
    /// It had this number, which nothing else gets.
    pub id: u32,
    pub name: String,
    pub color: u8,
    /// When it was merged, as a clock here showed it, in seconds since 1970.
    pub at: i64,
    /// What it had. Sorted. Photos that the merged value has lost since are still here.
    pub photos: Arc<Vec<PhotoId>>,
    /// Those that the other value had as well, on its own. Sorted.
    pub shared: Arc<Vec<PhotoId>>,
    /// As of then, also if a value in it was merged since. See [`Owners`].
    pub things: Vec<Thing>,
    pub shared_things: Vec<Thing>,
    /// What had it, for example the group around it.
    pub held: Vec<Held>,
    /// What was merged into it before.
    pub inner: Vec<Union>,
}

/// A value that had something about one that was merged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub by: u32,
    pub thing: Thing,
    /// It has the same about the other value only because of that.
    pub only: bool,
}

/// A change to what was merged. All of them can be tried on a copy of [`Fields`] first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// The first value becomes part of the second.
    Merge(u32, u32),
    /// Makes a value of its own again of one that was merged into another, by [`Union::id`].
    /// It gets the photos that came from it, if the other still has them. If its name is used
    /// by now, it gets a number behind it.
    Separate(u32),
    /// Of two that were merged, the name and color of the other one are used.
    Lead(u32),
    /// Says from which merged value some photos of a value came, or `None` if they are its
    /// own. That decides where they go when the two are separated.
    Attribute(u32, Vec<PhotoId>, Option<u32>),
    /// Takes photos away from a value.
    Take(u32, Vec<PhotoId>),
}

/// Which value each one is part of now, for those that were merged. What is remembered about
/// a merge never changes, so that it is still right when other merges are taken back.
struct Owners(HashMap<u32, u32>);

impl Owners {
    fn new(all: &Fields) -> Self {
        let mut out = HashMap::new();
        for value in &all.values {
            let mut open: Vec<&Union> = value.unions.iter().collect();
            while let Some(union) = open.pop() {
                out.insert(union.id, value.id);
                open.extend(&union.inner);
            }
        }
        Self(out)
    }

    fn of(&self, id: u32) -> u32 {
        self.0.get(&id).copied().unwrap_or(id)
    }

    fn thing(&self, thing: &Thing) -> Thing {
        thing.mapped(|id| self.of(id))
    }

    fn things(&self, things: &[Thing]) -> Vec<Thing> {
        let mut out: Vec<Thing> = things.iter().map(|thing| self.thing(thing)).collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// The group, if this stands for one and nothing else.
fn group(thing: &Thing) -> Option<u32> {
    let one = thing.values().next()?;
    (*thing == graph::value(GROUP, one)).then_some(one)
}

impl Union {
    /// Two values have changed their roles, and so their numbers.
    fn exchange(&mut self, a: u32, b: u32) {
        let other = |id| match id {
            id if id == a => b,
            id if id == b => a,
            id => id,
        };
        for thing in self.things.iter_mut().chain(&mut self.shared_things) {
            *thing = thing.mapped(other);
        }
        for held in &mut self.held {
            held.thing = held.thing.mapped(other);
            held.by = other(held.by);
        }
        self.inner.iter_mut().for_each(|inner| inner.exchange(a, b));
    }

    fn forget(&mut self, photos: &[PhotoId]) {
        remove(&mut self.photos, photos);
        remove(&mut self.shared, photos);
        self.inner.iter_mut().for_each(|inner| inner.forget(photos));
    }

    /// How many numbers of photos it holds.
    pub fn size(&self) -> usize {
        let inner = self.inner.iter().map(Union::size).sum::<usize>();
        self.photos.len() + self.shared.len() + inner
    }
}

fn both(all: &[PhotoId], other: &[PhotoId], wanted: bool) -> Vec<PhotoId> {
    let fits = |photo: &&PhotoId| other.binary_search(photo).is_ok() == wanted;
    all.iter().filter(fits).copied().collect()
}

impl Value {
    /// The photos that it has not only because something was merged into it. Sorted.
    pub fn own_photos(&self) -> Vec<PhotoId> {
        let mut own = self.photos.clone();
        for union in self.unions.iter() {
            remove(&mut own, &both(&union.photos, &union.shared, false));
        }
        own.to_vec()
    }

    /// Things that it has not only because something was merged into it.
    fn own_things(&self, owners: &Owners) -> Vec<Thing> {
        let mut own = self.things.to_vec();
        for union in self.unions.iter() {
            let (all, shared) = (&union.things, owners.things(&union.shared_things));
            let all = owners.things(all);
            own.retain(|thing| !all.contains(thing) || shared.contains(thing));
        }
        own
    }

    /// Remembers that another one becomes part of this one. Before it gets the photos.
    fn absorb(&mut self, old: &Value, owners: &Owners) {
        let own = self.own_photos();
        let things = self.own_things(owners);
        let is_own = |thing: &&Thing| things.contains(&thing.pointed(old.id, self.id));
        let union = Union {
            id: old.id,
            name: old.name.clone(),
            color: old.color,
            at: crate::backup::now().unwrap_or(0),
            shared: Arc::new(both(&old.photos, &own, true)),
            photos: old.photos.clone(),
            shared_things: old.things.iter().filter(is_own).cloned().collect(),
            things: old.things.to_vec(),
            held: Vec::new(),
            inner: old.unions.to_vec(),
        };
        Arc::make_mut(&mut self.unions).push(union);
    }

    /// The opposite. `None` if nothing with this number is part of it.
    fn release(&mut self, id: u32, owners: &Owners) -> Option<(Value, Vec<Held>)> {
        let index = self.unions.iter().position(|union| union.id == id)?;
        let union = Arc::make_mut(&mut self.unions).remove(index);
        let photos = both(&union.photos, &self.photos, true);
        // What the user has added to both stays in both.
        let mut only = Arc::new(both(&photos, &union.shared, false));
        let shared = owners.things(&union.shared_things);
        // A group is inside of one other at most, so it goes with one of the two.
        let inside = |thing: &Thing| self.field == GROUP && group(thing).is_some();
        let mut things = union.things;
        things.retain(|thing| {
            let now = owners.thing(thing);
            self.things.contains(&now) && !(inside(&now) && shared.contains(&now))
        });
        let mut taken = owners.things(&things);
        taken.retain(|thing| !shared.contains(thing));
        for other in self.unions.iter() {
            remove(&mut only, &other.photos);
            let others = owners.things(&other.things);
            taken.retain(|thing| inside(thing) || !others.contains(thing));
        }
        remove(&mut self.photos, &only);
        if !taken.is_empty() {
            Arc::make_mut(&mut self.things).retain(|thing| !taken.contains(thing));
        }
        let value = Value {
            id: union.id,
            field: self.field,
            name: union.name,
            photos: Arc::new(photos),
            things: Arc::new(things),
            color: union.color,
            unions: Arc::new(union.inner),
        };
        Some((value, union.held))
    }

    /// Says where photos came from: from one that was merged into it, or `None` if they are
    /// its own.
    fn attribute(&mut self, photos: &[PhotoId], from: Option<u32>) -> Result<(), Error> {
        if from.is_some_and(|id| !self.unions.iter().any(|union| union.id == id)) {
            return Err(Error::NotFound);
        }
        let photos = both(photos, &self.photos, true);
        for union in Arc::make_mut(&mut self.unions) {
            if Some(union.id) == from {
                add(&mut union.photos, &photos);
                remove(&mut union.shared, &photos);
            } else {
                union.forget(&photos);
            }
        }
        Ok(())
    }

    /// The other way around: this one gets the name and the color of what was merged into
    /// it, which stands for this one from now on.
    fn swap(&mut self, id: u32, owners: &Owners) -> Result<(), Error> {
        let index = self.unions.iter().position(|union| union.id == id);
        let index = index.ok_or(Error::NotFound)?;
        let own = self.own_photos();
        let things = self.own_things(owners);
        let into = self.id;
        let unions = Arc::make_mut(&mut self.unions);
        let mut union = unions.remove(index);
        let mut rest = std::mem::take(unions);
        let leading = owners.things(&union.things);
        for other in &mut rest {
            other.shared = Arc::new(both(&other.photos, &union.photos, true));
            other.shared_things = other.things.clone();
            other
                .shared_things
                .retain(|thing| leading.contains(&owners.thing(thing)));
        }
        rest.append(&mut union.inner);
        rest.iter_mut().for_each(|other| other.exchange(id, into));
        let shared_things = things.iter().filter(|thing| leading.contains(thing));
        let new = Union {
            id: union.id,
            name: std::mem::replace(&mut self.name, union.name),
            color: std::mem::replace(&mut self.color, union.color),
            at: union.at,
            shared: Arc::new(both(&own, &union.photos, true)),
            shared_things: shared_things.cloned().collect(),
            photos: Arc::new(own),
            things,
            // `Fields::lead` knows it.
            held: Vec::new(),
            // Those that were merged into this one before, as far as it is known.
            inner: Vec::new(),
        };
        rest.push(new);
        *unions = rest;
        Ok(())
    }
}

impl Fields {
    /// The value that this one, which is no longer there, is directly part of.
    pub fn merged_into(&self, id: u32) -> Option<&Value> {
        let has = |value: &&Value| value.unions.iter().any(|union| union.id == id);
        self.values.iter().find(has)
    }

    /// Does one step, or changes nothing if it is not possible.
    pub fn apply(&mut self, step: &Step) -> Result<(), Error> {
        let mut new = self.clone();
        match step {
            Step::Merge(value, into) => new.merge(*value, *into)?,
            Step::Separate(id) => new.separate(*id)?,
            Step::Lead(id) => {
                new.lead(*id)?;
            }
            Step::Attribute(value, photos, from) => {
                new.value_mut(*value)?.attribute(&sorted(photos), *from)?;
            }
            Step::Take(value, photos) => {
                remove(&mut new.value_mut(*value)?.photos, &sorted(photos));
            }
        }
        *self = new;
        Ok(())
    }

    fn value_mut(&mut self, id: u32) -> Result<&mut Value, Error> {
        let found = self.values.binary_search_by_key(&id, |value| value.id);
        found
            .map(|index| &mut self.values[index])
            .map_err(|_| Error::NotFound)
    }

    fn merge(&mut self, value: u32, into: u32) -> Result<(), Error> {
        let old = self.value(value).ok_or(Error::NotFound)?.clone();
        let new = self.value(into).ok_or(Error::NotFound)?;
        if value == into || new.field != old.field {
            return Err(Error::NotFound);
        }
        // A group is inside of one other at most, and not of itself. The one that is left
        // stays where it is, or goes one or more steps out if it was inside the old one.
        let old_one = graph::value(old.field, value);
        let new_one = graph::value(old.field, into);
        let around = match old.field {
            GROUP => self.all_around(&new_one),
            _ => Vec::new(),
        };
        let was_inside = around.contains(&value);
        // If the one that is left is around the old one, it cannot take the place of it.
        let is_around = old.field == GROUP && self.all_around(&old_one).contains(&into);
        let stays_put = !was_inside && (is_around || !around.is_empty());
        let owners = Owners::new(self);
        self.value_mut(into)?.absorb(&old, &owners);
        let mut held = Vec::new();
        for known in self.values.iter_mut().filter(|known| known.id != value) {
            let about = known.things.iter().filter(|thing| thing.needs(value));
            let about = about.map(|thing| {
                let new = thing.pointed(value, into);
                // In that case it stays where it is, so nothing new is known about it.
                let stays = *thing == old_one && stays_put && known.field == GROUP;
                let only = !known.things.contains(&new) && !stays;
                let thing = thing.clone();
                let by = known.id;
                Held { by, thing, only }
            });
            held.extend(about);
            let mut things = known.things.to_vec();
            // Only groups are around others. Keywords and the like can have both.
            if known.field == GROUP && was_inside {
                things.retain(|thing| *thing != new_one);
            } else if known.field == GROUP && stays_put {
                things.retain(|thing| *thing != old_one);
            }
            if known.id == into {
                things.extend(old.things.iter().cloned());
                add(&mut known.photos, &old.photos);
            }
            for thing in &mut things {
                *thing = thing.pointed(value, into);
            }
            things.sort_unstable();
            things.dedup();
            if known.id == into {
                things.retain(|thing| *thing != new_one);
            }
            if things != *known.things {
                known.things = Arc::new(things);
            }
        }
        self.values.retain(|known| known.id != value);
        // Where it was inside of the old one. After those that are about the old one.
        if was_inside {
            held.push(Held {
                by: around[0],
                thing: new_one,
                only: false,
            });
        }
        let unions = Arc::make_mut(&mut self.value_mut(into)?.unions);
        unions.last_mut().ok_or(Error::NotFound)?.held = held;
        Ok(())
    }

    fn lead(&mut self, id: u32) -> Result<(), Error> {
        let target = self.merged_into(id).ok_or(Error::NotFound)?;
        let (into, field) = (target.id, target.field);
        let union = target.unions.iter().find(|union| union.id == id);
        let old = union.map(|union| union.held.clone()).unwrap_or_default();
        let owners = Owners::new(self);
        self.value_mut(into)?.swap(id, &owners)?;
        for known in self.values.iter_mut().filter(|known| known.id != into) {
            if !known.unions.is_empty() {
                let unions = Arc::make_mut(&mut known.unions);
                unions.iter_mut().for_each(|union| union.exchange(id, into));
            }
        }
        // What had the other one goes with the name now. What had this one before belongs to
        // the one that is left behind.
        let moved = |held: &Held| held.thing == graph::value(field, id) && !held.only;
        let nested = field == GROUP && old.iter().any(moved);
        let mut held = Vec::new();
        for known in &self.values {
            for thing in known.things.iter().filter(|thing| thing.needs(into)) {
                let from =
                    |h: &&Held| owners.of(h.by) == known.id && owners.thing(&h.thing) == *thing;
                let known_from = old.iter().find(from).map(|held| held.only);
                if known_from != Some(true) {
                    held.push(Held {
                        by: known.id,
                        thing: thing.pointed(into, id),
                        only: known_from.is_none() && !nested,
                    });
                }
            }
        }
        if let Some(union) = Arc::make_mut(&mut self.value_mut(into)?.unions).last_mut() {
            union.held = held;
        }
        Ok(())
    }

    fn separate(&mut self, id: u32) -> Result<(), Error> {
        let into = self.merged_into(id).ok_or(Error::NotFound)?.id;
        let before = Owners::new(self);
        let released = self.value_mut(into)?.release(id, &before);
        let (mut value, held) = released.ok_or(Error::NotFound)?;
        let (field, name) = (value.field, value.name.clone());
        let mut number = 2;
        while self.with_name(field, &value.name).is_some() {
            value.name = format!("{name} {number}");
            number += 1;
        }
        let at = self.values.partition_point(|other| other.id < id);
        self.values.insert(at, value);
        let owners = Owners::new(self);
        let own = self.value_mut(id)?;
        let mut things = owners.things(&own.things);
        things.retain(|thing| *thing != graph::value(field, id));
        own.things = Arc::new(things);
        // Back to what had it, if that is still possible.
        for held in held {
            let (pointed, thing) = (before.thing(&held.thing), owners.thing(&held.thing));
            let by = owners.of(held.by);
            let Some(known) = self.value(by) else {
                continue;
            };
            let there = known.things.contains(&pointed);
            let inner = group(&thing).filter(|_| known.field == GROUP);
            if inner.is_none() && !there {
                // The user has taken it away since.
                continue;
            }
            if held.only && there {
                let things = Arc::make_mut(&mut self.value_mut(by)?.things);
                things.retain(|thing| *thing != pointed);
            }
            if let Some(inner) = inner {
                // Only if it is in no other one, and the one around it is not inside of it.
                let around = self.all_around(&graph::value(GROUP, by));
                let free = self.all_around(&thing).is_empty();
                if by == inner || around.contains(&inner) || !free {
                    continue;
                }
            }
            let things = Arc::make_mut(&mut self.value_mut(by)?.things);
            if !things.contains(&thing) {
                things.push(thing);
                things.sort_unstable();
            }
        }
        Ok(())
    }

    /// Whether everything fits together: the first thing that does not. For tests, and before
    /// changes of what was merged are stored.
    pub fn fault(&self) -> Option<String> {
        let mut ids = HashSet::new();
        for value in &self.values {
            if !ids.insert(value.id) {
                return Some(format!("two values {}", value.id));
            }
        }
        if !self.values.is_sorted_by_key(|value| value.id) {
            return Some("values are not in order".into());
        }
        let rising = |photos: &[PhotoId]| photos.is_sorted_by(|a, b| a < b);
        // The group around each group.
        let mut around = HashMap::new();
        for outer in self.values.iter().filter(|value| value.field == GROUP) {
            for thing in outer.things.iter() {
                let inner = thing.values().next();
                let inner = inner.filter(|inner| *thing == graph::value(GROUP, *inner));
                if let Some(inner) = inner.filter(|inner| around.insert(*inner, outer.id).is_some())
                {
                    return Some(format!("{inner} is in several groups"));
                }
            }
        }
        let mut names = HashSet::new();
        for value in &self.values {
            let id = value.id;
            if self.field(value.field).is_none() {
                return Some(format!("{id} has no field"));
            }
            if !names.insert((value.field, value.name.to_ascii_lowercase())) {
                return Some(format!("{id} has the name of another one"));
            }
            if !rising(&value.photos) || !value.things.is_sorted_by(|a, b| a < b) {
                return Some(format!("{id} has something twice"));
            }
            for thing in value.things.iter() {
                if thing.values().any(|other| self.value(other).is_none()) {
                    return Some(format!("{id} has {thing:?}, which is gone"));
                }
            }
            let mut outer = around.get(&id);
            for step in 0.. {
                let Some(next) = outer else { break };
                if *next == id || step > self.values.len() {
                    return Some(format!("{id} is inside of itself"));
                }
                outer = around.get(next);
            }
            let mut open: Vec<&Union> = value.unions.iter().collect();
            while let Some(union) = open.pop() {
                if !ids.insert(union.id) {
                    return Some(format!("{} is there twice", union.id));
                }
                let has = |photo: &PhotoId| union.photos.binary_search(photo).is_ok();
                if !rising(&union.photos) || !rising(&union.shared) {
                    return Some(format!("{} has something twice", union.id));
                }
                if !union.shared.iter().all(has) {
                    return Some(format!("{} shares what it does not have", union.id));
                }
                open.extend(&union.inner);
            }
        }
        for field in self.fields.iter().filter(|field| field.exclusive) {
            let mut seen = HashSet::new();
            let mut photos = self.values_of(field.id).into_iter();
            if photos.any(|value| value.photos.iter().any(|photo| !seen.insert(*photo))) {
                return Some(format!("a photo has two values of {}", field.name));
            }
        }
        None
    }
}

fn sorted(photos: &[PhotoId]) -> Vec<PhotoId> {
    let mut photos = photos.to_vec();
    photos.sort_unstable();
    photos.dedup();
    photos
}

impl Catalog {
    /// Does all of these steps, or none of them if one is not possible.
    pub fn change_merges(&self, steps: Vec<Step>) -> Reply<()> {
        self.command(move |w| {
            let mut target = (*w.state.fields).clone();
            let before = target.fault();
            for step in &steps {
                target.apply(step)?;
            }
            // Better no change than a broken library.
            if let Some(fault) = target
                .fault()
                .filter(|fault| before.as_ref() != Some(fault))
            {
                memories_log::warn!("changes of merged groups were refused: {fault}");
                return Err(Error::Database("the groups would not fit together".into()));
            }
            w.restore_fields(Arc::new(target))
        })
    }
}

/// Format 25.
pub(crate) fn upgrade(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "BEGIN;
         -- Groups that have become part of others.
         CREATE TABLE merged (
             id INTEGER PRIMARY KEY,
             target INTEGER NOT NULL REFERENCES thing(id) ON DELETE CASCADE,
             -- It was part of this one, which was merged later.
             within INTEGER REFERENCES merged(id) ON DELETE CASCADE,
             position INTEGER NOT NULL,
             name TEXT NOT NULL,
             color INTEGER NOT NULL,
             at INTEGER NOT NULL,
             -- One in each line, as `Thing::text` writes them.
             things TEXT NOT NULL,
             shared_things TEXT NOT NULL
         ) STRICT;
         CREATE INDEX merged_target ON merged(target);
         CREATE INDEX merged_within ON merged(within);
         CREATE TABLE merged_photo (
             merged INTEGER NOT NULL REFERENCES merged(id) ON DELETE CASCADE,
             photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
             -- The other group had it as well.
             shared INTEGER NOT NULL,
             PRIMARY KEY (merged, photo)
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX merged_photo_photo ON merged_photo(photo);
         PRAGMA user_version = 25;
         COMMIT;",
    )?;
    Ok(())
}

/// Format 26. One that was merged into another is no part of it for the database, because
/// that only follows such parts for a limited number of steps.
pub(crate) fn keep_holders(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "BEGIN;
         CREATE TABLE new_merged (
             id INTEGER PRIMARY KEY,
             target INTEGER NOT NULL REFERENCES thing(id) ON DELETE CASCADE,
             -- It was part of this one, which was merged later.
             within INTEGER,
             position INTEGER NOT NULL,
             name TEXT NOT NULL,
             color INTEGER NOT NULL,
             at INTEGER NOT NULL,
             -- One in each line, as `Thing::text` writes them.
             things TEXT NOT NULL,
             shared_things TEXT NOT NULL,
             -- What had it, each with the number of the value and whether only it had that.
             held TEXT NOT NULL
         ) STRICT;
         INSERT INTO new_merged
             SELECT id, target, within, position, name, color, at, things, shared_things, ''
             FROM merged;
         CREATE TABLE new_merged_photo (
             merged INTEGER NOT NULL REFERENCES new_merged(id) ON DELETE CASCADE,
             photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
             -- The other group had it as well.
             shared INTEGER NOT NULL,
             PRIMARY KEY (merged, photo)
         ) STRICT, WITHOUT ROWID;
         INSERT INTO new_merged_photo SELECT merged, photo, shared FROM merged_photo;
         DROP TABLE merged_photo;
         DROP TABLE merged;
         ALTER TABLE new_merged RENAME TO merged;
         ALTER TABLE new_merged_photo RENAME TO merged_photo;
         CREATE INDEX merged_target ON merged(target);
         CREATE INDEX merged_photo_photo ON merged_photo(photo);
         PRAGMA user_version = 26;
         COMMIT;",
    )?;
    Ok(())
}

/// What was merged into values, instead of what is stored.
pub(crate) fn store<'a>(
    db: &Connection,
    values: impl Iterator<Item = &'a Value> + Clone,
) -> Result<(), Error> {
    // One may have gone from a value to another.
    for value in values.clone() {
        db.execute("DELETE FROM merged WHERE target = ?1", [value.id])?;
    }
    for value in values {
        insert(db, value.id, None, &value.unions)?;
    }
    Ok(())
}

fn insert(db: &Connection, target: u32, within: Option<u32>, all: &[Union]) -> Result<(), Error> {
    let text = |things: &[Thing]| {
        let lines: Vec<String> = things.iter().map(Thing::text).collect();
        lines.join("\n")
    };
    for (position, union) in all.iter().enumerate() {
        db.execute(
            "INSERT INTO merged (id, target, within, position, name, color, at, things, shared_things, held)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                union.id,
                target,
                within,
                position as i64,
                union.name,
                union.color,
                union.at,
                text(&union.things),
                text(&union.shared_things),
                held_text(&union.held)
            ],
        )?;
        {
            // Photos removed in the meantime are skipped.
            let mut insert = db.prepare_cached(
                "INSERT INTO merged_photo (merged, photo, shared)
                 SELECT ?1, id, ?3 FROM photo WHERE id = ?2",
            )?;
            for photo in union.photos.iter() {
                let shared = union.shared.binary_search(photo).is_ok();
                insert.execute(params![union.id, photo.0 as i64, shared])?;
            }
        }
        insert(db, target, Some(union.id), &union.inner)?;
    }
    Ok(())
}

/// Such as `12 1 field:1=7`.
fn held_text(held: &[Held]) -> String {
    let line = |h: &Held| format!("{} {} {}", h.by, h.only as u8, h.thing.text());
    held.iter().map(line).collect::<Vec<_>>().join("\n")
}

fn read_held(text: &str) -> Vec<Held> {
    let line = |line: &str| {
        let mut parts = line.splitn(3, ' ');
        Some(Held {
            by: parts.next()?.parse().ok()?,
            only: parts.next()? == "1",
            thing: Thing::from_text(parts.next()?)?,
        })
    };
    text.split('\n').filter_map(line).collect()
}

pub(crate) fn load(db: &Connection, values: &mut [Value]) -> Result<(), Error> {
    let mut select = db.prepare(
        "SELECT id, target, within, name, color, at, things, shared_things, held FROM merged
         ORDER BY position, id",
    )?;
    let mut photos =
        db.prepare("SELECT photo, shared FROM merged_photo WHERE merged = ?1 ORDER BY photo")?;
    let things = |text: String| -> Vec<Thing> {
        let lines = text.split('\n').filter(|line| !line.is_empty());
        lines.filter_map(Thing::from_text).collect()
    };
    let mut of_values: BTreeMap<u32, Vec<Union>> = BTreeMap::new();
    let mut within: BTreeMap<u32, Vec<Union>> = BTreeMap::new();
    let mut rows = select.query([])?;
    while let Some(row) = rows.next()? {
        let mut union = Union {
            id: row.get(0)?,
            name: row.get(3)?,
            color: row.get(4)?,
            at: row.get(5)?,
            things: things(row.get(6)?),
            shared_things: things(row.get(7)?),
            held: read_held(&row.get::<_, String>(8)?),
            ..Default::default()
        };
        let (mut all, mut shared) = (Vec::new(), Vec::new());
        let mut rows = photos.query([union.id])?;
        while let Some(row) = rows.next()? {
            let photo = PhotoId(row.get::<_, i64>(0)? as u64);
            all.push(photo);
            if row.get(1)? {
                shared.push(photo);
            }
        }
        (union.photos, union.shared) = (Arc::new(all), Arc::new(shared));
        match row.get(2)? {
            Some(outer) => within.entry(outer).or_default().push(union),
            None => of_values.entry(row.get(1)?).or_default().push(union),
        }
    }
    fn fill(union: &mut Union, within: &mut BTreeMap<u32, Vec<Union>>) {
        union.inner = within.remove(&union.id).unwrap_or_default();
        union.inner.iter_mut().for_each(|inner| fill(inner, within));
    }
    for value in values {
        let mut unions = of_values.remove(&value.id).unwrap_or_default();
        unions.iter_mut().for_each(|union| fill(union, &mut within));
        value.unions = Arc::new(unions);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Field;

    /// Small numbers that look random, the same every time.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % sides.max(1) as u64) as usize
        }

        fn one<T: Copy>(&mut self, all: &[T]) -> Option<T> {
            let index = self.roll(all.len());
            all.get(index).copied()
        }

        fn photos(&mut self) -> Vec<PhotoId> {
            let count = self.roll(6);
            let photos = (0..count).map(|_| PhotoId(self.roll(12) as u64 + 1));
            sorted(&photos.collect::<Vec<_>>())
        }
    }

    /// More of them with `MEMORIES_CHAOS=100`.
    fn rounds(usual: u64) -> u64 {
        let times = std::env::var("MEMORIES_CHAOS").ok();
        usual * times.and_then(|times| times.parse().ok()).unwrap_or(1)
    }

    fn seed(number: u64) -> u64 {
        number.wrapping_mul(0x9E37_79B9_7F4A_7C15)
    }

    fn value(id: u32, field: u32, photos: &[u64]) -> Value {
        Value {
            id,
            field,
            name: format!("V{id}"),
            photos: Arc::new(photos.iter().copied().map(PhotoId).collect()),
            things: Default::default(),
            color: 0,
            unions: Default::default(),
        }
    }

    fn fields(values: Vec<Value>) -> Fields {
        let field = |id, exclusive| Field {
            id,
            name: format!("F{id}"),
            exclusive,
        };
        Fields {
            fields: vec![field(GROUP, false), field(4, true), field(5, false)],
            values,
        }
    }

    /// As the program does it: in one at most, and never in itself.
    fn nest(all: &mut Fields, inner: u32, outer: Option<u32>) {
        let one = graph::value(GROUP, inner);
        if let Some(outer) = outer {
            let around = all.all_around(&graph::value(GROUP, outer));
            if outer == inner || around.contains(&inner) {
                return;
            }
        }
        for value in &mut all.values {
            if value.things.contains(&one) {
                Arc::make_mut(&mut value.things).retain(|thing| *thing != one);
            }
        }
        if let Some(outer) = outer {
            tag(all, outer, one);
        }
    }

    fn tag(all: &mut Fields, value: u32, thing: Thing) {
        let things = Arc::make_mut(&mut all.value_mut(value).unwrap().things);
        things.push(thing);
        things.sort_unstable();
        things.dedup();
    }

    fn outer(all: &Fields, id: u32) -> Option<u32> {
        all.all_around(&graph::value(GROUP, id)).first().copied()
    }

    fn unions(all: &Fields) -> Vec<u32> {
        let unions = all.values.iter().flat_map(|value| value.unions.iter());
        unions.map(|union| union.id).collect()
    }

    /// All values that are there or were merged.
    fn everyone(all: &Fields) -> Vec<u32> {
        let mut out: Vec<u32> = all.values.iter().map(|value| value.id).collect();
        let mut open: Vec<&Union> = all.values.iter().flat_map(|v| v.unions.iter()).collect();
        while let Some(union) = open.pop() {
            out.push(union.id);
            open.extend(&union.inner);
        }
        out.sort_unstable();
        out
    }

    /// For messages that people can read: photos, and what each value has.
    fn brief(all: &Fields) -> Vec<String> {
        let line = |value: &Value| {
            let photos: Vec<u64> = value.photos.iter().map(|photo| photo.0).collect();
            let things: Vec<String> = value.things.iter().map(Thing::text).collect();
            let merged: Vec<u32> = value.unions.iter().map(|union| union.id).collect();
            let (id, field) = (value.id, value.field);
            format!("{id} in {field}: {photos:?} {things:?} {merged:?}")
        };
        all.values.iter().map(line).collect()
    }

    fn photos(all: &Fields) -> HashSet<PhotoId> {
        let photos = all.values.iter().flat_map(|value| value.photos.iter());
        photos.copied().collect()
    }

    fn some_library(dice: &mut Dice) -> Fields {
        let mut values = Vec::new();
        for id in 1..=12 {
            let field = [GROUP, GROUP, GROUP, 4, 5][dice.roll(5)];
            let mut own = value(id, field, &[]);
            own.photos = Arc::new(dice.photos());
            if field == 4 {
                // A photo has one of these at most.
                let taken: Vec<&Value> = values.iter().filter(|v: &&Value| v.field == 4).collect();
                let mut free = (*own.photos).clone();
                free.retain(|photo| !taken.iter().any(|v| v.photos.contains(photo)));
                own.photos = Arc::new(free);
            }
            values.push(own);
        }
        let mut all = fields(values);
        for _ in 0..8 {
            relate(&mut all, dice);
        }
        all
    }

    fn relate(all: &mut Fields, dice: &mut Dice) {
        let of = |field| -> Vec<u32> {
            let values = all.values.iter().filter(|value| value.field == field);
            values.map(|value| value.id).collect()
        };
        let (groups, tags) = (of(GROUP), of(5));
        let (Some(inner), around) = (dice.one(&groups), dice.one(&groups)) else {
            return;
        };
        match (dice.roll(3), dice.one(&tags)) {
            (0, Some(tag_)) => tag(all, tag_, graph::value(GROUP, inner)),
            (1, _) => nest(all, inner, None),
            _ => nest(all, inner, around),
        }
    }

    /// Whatever is done in whatever order, everything fits together, no value and no photo is
    /// lost, and it comes to an end.
    #[test]
    fn no_order_of_changes_breaks_anything() {
        let mut done = [0; 5];
        for number in 1..=rounds(1500) {
            let mut dice = Dice(seed(number));
            let mut all = some_library(&mut dice);
            assert_eq!(all.fault(), None, "{number}: from the start");
            for turn in 0..40 {
                let values: Vec<u32> = all.values.iter().map(|value| value.id).collect();
                let one = dice.one(&values).unwrap();
                let step = match dice.roll(6) {
                    0 | 1 => Step::Merge(one, dice.one(&values).unwrap()),
                    2 => Step::Separate(dice.one(&unions(&all)).unwrap_or(99)),
                    3 => Step::Lead(dice.one(&unions(&all)).unwrap_or(99)),
                    4 => {
                        let own = all.value(one).unwrap().unions.iter();
                        let own: Vec<u32> = own.map(|union| union.id).collect();
                        let from = dice.one(&own).filter(|_| dice.roll(3) > 0);
                        Step::Attribute(one, dice.photos(), from)
                    }
                    _ => {
                        // What the user does elsewhere in the meantime.
                        relate(&mut all, &mut dice);
                        assert_eq!(all.fault(), None, "{number}/{turn}: the test itself");
                        continue;
                    }
                };
                let before = all.clone();
                let result = all.apply(&step);
                assert_eq!(
                    all.fault(),
                    None,
                    "{number}/{turn}: {step:?} {:#?} {:#?}",
                    brief(&before),
                    brief(&all)
                );
                assert_eq!(
                    everyone(&all),
                    everyone(&before),
                    "{number}/{turn}: {step:?}"
                );
                assert_eq!(photos(&all), photos(&before), "{number}/{turn}: {step:?}");
                match result {
                    Ok(()) => {
                        let kind = match step {
                            Step::Merge(..) => 0,
                            Step::Separate(_) => 1,
                            Step::Lead(_) => 2,
                            _ => 3,
                        };
                        done[kind] += 1;
                    }
                    Err(_) => {
                        assert_eq!(all, before, "a step that is not possible changes nothing");
                        done[4] += 1;
                    }
                }
            }
        }
        // All of them did happen.
        assert!(done.iter().all(|count| *count > 1000), "{done:?}");
    }

    /// Separating at once is the opposite of merging: with all photos, tags, and groups inside
    /// and around.
    #[test]
    fn separating_takes_a_merge_back() {
        let mut merged = 0;
        for number in 1..=rounds(4000) {
            let mut dice = Dice(seed(number));
            let start = some_library(&mut dice);
            let ids: Vec<u32> = start.values.iter().map(|value| value.id).collect();
            let (a, b) = (dice.one(&ids).unwrap(), dice.one(&ids).unwrap());
            let mut all = start.clone();
            if all.apply(&Step::Merge(a, b)).is_err() {
                continue;
            }
            assert_ne!(all, start);
            all.apply(&Step::Separate(a)).unwrap();
            assert_eq!(brief(&all), brief(&start), "{number}: {a} into {b}");
            assert_eq!(all, start);
            merged += 1;
        }
        assert!(merged > 500, "{merged}");
    }

    /// The same after several merges, in the opposite order.
    #[test]
    fn many_merges_are_taken_back_one_by_one() {
        for number in 1..=rounds(1000) {
            let mut dice = Dice(seed(number));
            let start = some_library(&mut dice);
            let mut all = start.clone();
            let mut steps = Vec::new();
            for _ in 0..12 {
                let ids: Vec<u32> = all.values.iter().map(|value| value.id).collect();
                let (a, b) = (dice.one(&ids).unwrap(), dice.one(&ids).unwrap());
                let before = all.clone();
                if all.apply(&Step::Merge(a, b)).is_ok() {
                    steps.push((a, before));
                }
            }
            while let Some((a, before)) = steps.pop() {
                all.apply(&Step::Separate(a)).unwrap();
                assert_eq!(brief(&all), brief(&before), "{number}: {a}");
                assert_eq!(all, before, "also what it remembers");
            }
            assert_eq!(all, start);
        }
    }

    #[test]
    fn steps_that_make_no_sense_are_refused() {
        let start = fields(vec![
            value(1, 1, &[1]),
            value(2, 1, &[2]),
            value(3, 5, &[3]),
        ]);
        let mut all = start.clone();
        let some = vec![PhotoId(1)];
        for step in [
            Step::Merge(1, 1),
            Step::Merge(1, 3),
            Step::Merge(1, 9),
            Step::Merge(9, 1),
            Step::Separate(1),
            Step::Separate(9),
            Step::Lead(2),
            Step::Attribute(9, some.clone(), None),
            Step::Attribute(1, some.clone(), Some(2)),
            Step::Take(9, some),
        ] {
            assert!(all.apply(&step).is_err(), "{step:?}");
            assert_eq!(all, start);
        }
    }

    #[test]
    fn a_group_returns_to_where_it_was() {
        let ids = 1..=5;
        let mut start = fields(ids.map(|id| value(id, GROUP, &[id as u64])).collect());
        // 1 is around 2, which is around 3. 4 is around 5.
        nest(&mut start, 2, Some(1));
        nest(&mut start, 3, Some(2));
        nest(&mut start, 5, Some(4));
        let mut all = start.clone();
        all.apply(&Step::Merge(3, 5)).unwrap();
        assert_eq!(outer(&all, 5), Some(4), "it stays where it is");
        all.apply(&Step::Separate(3)).unwrap();
        assert_eq!((outer(&all, 3), outer(&all, 5)), (Some(2), Some(4)));
        // The user moves it in the meantime.
        all.apply(&Step::Merge(2, 5)).unwrap();
        assert_eq!(outer(&all, 3), Some(5));
        nest(&mut all, 5, None);
        nest(&mut all, 1, Some(5));
        all.apply(&Step::Separate(2)).unwrap();
        assert_eq!(all.fault(), None);
        assert_eq!((outer(&all, 1), outer(&all, 2)), (Some(5), Some(1)));
        assert_eq!(outer(&all, 3), Some(2));
    }

    #[test]
    fn faults_are_found() {
        let good = || {
            let mut all = fields((1..=3).map(|id| value(id, GROUP, &[1, 2])).collect());
            all.apply(&Step::Merge(3, 2)).unwrap();
            all
        };
        assert_eq!(good().fault(), None);
        let one = |id| graph::value(GROUP, id);
        let faults: [fn(&mut Fields); 6] = [
            |all| all.values[1].name = "v1".into(),
            |all| all.values[1].id = 1,
            |all| all.values[1].photos = Arc::new(vec![PhotoId(2), PhotoId(2)]),
            |all| Arc::make_mut(&mut all.values[1].unions)[0].id = 1,
            |all| Arc::make_mut(&mut all.values[1].unions)[0].photos = Default::default(),
            |all| all.values[1].field = 77,
        ];
        for (i, fault) in faults.iter().enumerate() {
            let mut all = good();
            fault(&mut all);
            assert!(all.fault().is_some(), "{i}");
        }
        let mut all = good();
        tag(&mut all, 1, one(9));
        assert!(all.fault().unwrap().contains("gone"));
        let mut all = good();
        tag(&mut all, 1, one(2));
        tag(&mut all, 2, one(1));
        assert!(all.fault().unwrap().contains("inside of itself"));
        let mut all = good();
        tag(&mut all, 1, one(1));
        assert!(all.fault().unwrap().contains("inside of itself"));
    }

    /// Each into the next one: what was merged is as deep as that.
    #[test]
    fn a_long_chain_of_merges_is_stored_and_taken_apart() {
        const COUNT: u32 = 1500;
        let dir = tempfile::tempdir().unwrap();
        let c = Catalog::open(&dir.path().join("c.db")).unwrap();
        let mut all = (*c.snapshot().fields).clone();
        let first = all.values.last().unwrap().id + 1;
        let ids: Vec<u32> = (first..first + COUNT).collect();
        all.values
            .extend(ids.iter().map(|id| value(*id, GROUP, &[])));
        for pair in ids.windows(2) {
            all.apply(&Step::Merge(pair[0], pair[1])).unwrap();
        }
        c.restore_fields(Arc::new(all.clone())).wait().unwrap();
        drop(c);
        let c = Catalog::open(&dir.path().join("c.db")).unwrap();
        assert_eq!(*c.snapshot().fields, all);
        let steps = ids.iter().rev().skip(1).map(|id| Step::Separate(*id));
        c.change_merges(steps.collect()).wait().unwrap();
        let fields = c.snapshot().fields;
        assert_eq!(fields.fault(), None);
        assert!(ids.iter().all(|id| fields.value(*id).is_some()));
        assert!(unions(&fields).is_empty());
        c.remove_value(ids[0]).wait().unwrap();
    }

    #[test]
    fn a_change_is_done_completely_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let c = Catalog::open(&dir.path().join("c.db")).unwrap();
        let mut all = (*c.snapshot().fields).clone();
        let first = all.values.last().unwrap().id + 1;
        all.values
            .extend([first, first + 1].map(|id| value(id, GROUP, &[])));
        c.restore_fields(Arc::new(all.clone())).wait().unwrap();
        let steps = vec![Step::Merge(first, first + 1), Step::Separate(9999)];
        assert!(c.change_merges(steps).wait().is_err());
        assert_eq!(*c.snapshot().fields, all);
        drop(c);
        let c = Catalog::open(&dir.path().join("c.db")).unwrap();
        assert_eq!(*c.snapshot().fields, all);
    }

    #[test]
    fn what_had_a_group_survives_as_text() {
        let held = vec![
            Held {
                by: 12,
                thing: graph::value(GROUP, 7),
                only: true,
            },
            Held {
                by: 3,
                thing: Thing::Search("a b 1=2".into()),
                only: false,
            },
        ];
        assert_eq!(read_held(&held_text(&held)), held);
        assert_eq!(read_held("nonsense\n1 2"), []);
    }
}
