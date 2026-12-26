//! Which groups have become part of others. The one that is left has all photos, and remembers
//! which came from where, so that they can be separated again. The others cannot be found by
//! their names any more.

use crate::fields::{add, remove, Fields, Value};
use crate::graph::Thing;
use crate::writer::{Catalog, Reply, Writer};
use crate::Error;
use memories_core::PhotoId;
use rusqlite::{params, Connection};
use std::collections::BTreeMap;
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
    pub things: Vec<Thing>,
    pub shared_things: Vec<Thing>,
    /// What was merged into it before.
    pub inner: Vec<Union>,
}

impl Union {
    /// It is about another value now.
    fn point(&mut self, from: u32, to: u32) {
        for things in [&mut self.things, &mut self.shared_things] {
            for thing in things.iter_mut() {
                *thing = thing.pointed(from, to);
            }
            things.sort_unstable();
            things.dedup();
        }
        self.inner
            .iter_mut()
            .for_each(|inner| inner.point(from, to));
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

    /// Remembers that another one becomes part of this one. Before it gets the photos.
    pub(crate) fn absorb(&mut self, old: &Value) {
        let own = self.own_photos();
        let is_own = |thing: &&Thing| {
            let from = |union: &Union| {
                union.things.contains(thing) && !union.shared_things.contains(thing)
            };
            self.things.contains(thing) && !self.unions.iter().any(from)
        };
        let mut union = Union {
            id: old.id,
            name: old.name.clone(),
            color: old.color,
            at: crate::backup::now().unwrap_or(0),
            shared: Arc::new(both(&old.photos, &own, true)),
            photos: old.photos.clone(),
            shared_things: old.things.iter().filter(is_own).cloned().collect(),
            things: old.things.to_vec(),
            inner: old.unions.to_vec(),
        };
        union.point(old.id, self.id);
        let unions = Arc::make_mut(&mut self.unions);
        unions.iter_mut().for_each(|u| u.point(old.id, self.id));
        unions.push(union);
    }

    /// The opposite. `None` if nothing with this number is part of it.
    fn release(&mut self, id: u32) -> Option<Value> {
        let index = self.unions.iter().position(|union| union.id == id)?;
        let union = Arc::make_mut(&mut self.unions).remove(index);
        let photos = both(&union.photos, &self.photos, true);
        // What the user has added to both stays in both.
        let mut only = Arc::new(both(&photos, &union.shared, false));
        let mut things = union.things;
        things.retain(|thing| self.things.contains(thing));
        let mut taken = things.clone();
        taken.retain(|thing| !union.shared_things.contains(thing));
        for other in self.unions.iter() {
            remove(&mut only, &other.photos);
            taken.retain(|thing| !other.things.contains(thing));
        }
        remove(&mut self.photos, &only);
        if !taken.is_empty() {
            Arc::make_mut(&mut self.things).retain(|thing| !taken.contains(thing));
        }
        Some(Value {
            id: union.id,
            field: self.field,
            name: union.name,
            photos: Arc::new(photos),
            things: Arc::new(things),
            color: union.color,
            unions: Arc::new(union.inner),
        })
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
    fn swap(&mut self, id: u32) -> Result<(), Error> {
        let index = self.unions.iter().position(|union| union.id == id);
        let index = index.ok_or(Error::NotFound)?;
        let own = self.own_photos();
        let others = |things: &[Thing], unions: &[Union]| -> Vec<Thing> {
            let from = |thing: &&Thing| {
                let only = |u: &Union| u.things.contains(thing) && !u.shared_things.contains(thing);
                !unions.iter().any(only)
            };
            things.iter().filter(from).cloned().collect()
        };
        let things = others(&self.things, &self.unions);
        let unions = Arc::make_mut(&mut self.unions);
        let union = unions.remove(index);
        let mut rest = std::mem::take(unions);
        let shared_things = things.iter().filter(|t| union.things.contains(t));
        let new = Union {
            id: union.id,
            name: std::mem::replace(&mut self.name, union.name),
            color: std::mem::replace(&mut self.color, union.color),
            at: union.at,
            shared: Arc::new(both(&own, &union.photos, true)),
            shared_things: shared_things.cloned().collect(),
            photos: Arc::new(own),
            things,
            // Those that were merged into this one before, as far as it is known.
            inner: Vec::new(),
        };
        for other in &mut rest {
            other.shared = Arc::new(both(&other.photos, &union.photos, true));
            other.shared_things = other.things.clone();
            other.shared_things.retain(|t| union.things.contains(t));
        }
        rest.extend(union.inner);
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
}

impl Catalog {
    /// Makes a value of its own again of one that was merged into another. It gets the photos
    /// that came from it, if the other still has them. If its name is used by now, it gets a
    /// number behind it.
    pub fn separate(&self, id: u32) -> Reply<()> {
        self.command(move |w| {
            let into = w.state.fields.merged_into(id).ok_or(Error::NotFound)?.id;
            let mut target = (*w.state.fields).clone();
            let known = target.values_mut().find(|value| value.id == into);
            let mut value = known.and_then(|v| v.release(id)).ok_or(Error::NotFound)?;
            let name = value.name.clone();
            let mut number = 2;
            while target.with_name(value.field, &value.name).is_some() {
                value.name = format!("{name} {number}");
                number += 1;
            }
            let at = target.values.partition_point(|other| other.id < id);
            target.values.insert(at, value);
            w.restore_fields(Arc::new(target))
        })
    }

    /// Says from which merged value some photos of a value came, or `None` if they are its
    /// own. That decides where they go when the two are separated.
    pub fn attribute(&self, value: u32, mut photos: Vec<PhotoId>, from: Option<u32>) -> Reply<()> {
        self.command(move |w| {
            photos.sort_unstable();
            photos.dedup();
            w.change_value(value, |known| known.attribute(&photos, from))
        })
    }

    /// Of two that were merged, the other one leads: its name is used.
    pub fn lead(&self, id: u32) -> Reply<()> {
        self.command(move |w| {
            let into = w.state.fields.merged_into(id).ok_or(Error::NotFound)?.id;
            w.change_value(into, |known| known.swap(id))
        })
    }
}

impl Writer {
    fn change_value(
        &mut self,
        value: u32,
        change: impl FnOnce(&mut Value) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut target = (*self.state.fields).clone();
        let known = target.values_mut().find(|known| known.id == value);
        change(known.ok_or(Error::NotFound)?)?;
        self.restore_fields(Arc::new(target))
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
            "INSERT INTO merged (id, target, within, position, name, color, at, things, shared_things)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                union.id,
                target,
                within,
                position as i64,
                union.name,
                union.color,
                union.at,
                text(&union.things),
                text(&union.shared_things)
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

pub(crate) fn load(db: &Connection, values: &mut [Value]) -> Result<(), Error> {
    let mut select = db.prepare(
        "SELECT id, target, within, name, color, at, things, shared_things FROM merged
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
