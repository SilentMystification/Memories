//! What the user says about photos: groups, stars, colors and tags. All of them
//! are values of a field, and all fields work the same.

use crate::graph::{self, Thing};
use crate::unions::{self, Step, Union};
use crate::writer::change;
use crate::writer::{Catalog, Reply, Writer};
use crate::Error;
use crate::{marks, trips};
use memories_core::PhotoId;
use rusqlite::{params, Connection, OptionalExtension};
use std::sync::Arc;

pub const SCHEMA: &str = "
CREATE TABLE field (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    -- A photo has at most one value, and the values have an order of their own.
    exclusive INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE value (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    field INTEGER NOT NULL REFERENCES field(id) ON DELETE CASCADE,
    name TEXT NOT NULL COLLATE NOCASE,
    UNIQUE (field, name)
) STRICT;
CREATE TABLE member (
    value INTEGER NOT NULL REFERENCES value(id) ON DELETE CASCADE,
    photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    PRIMARY KEY (value, photo)
) STRICT, WITHOUT ROWID;
CREATE INDEX member_photo ON member(photo);
INSERT INTO field (id, name, exclusive) VALUES (1, 'Group', 0), (2, 'Rating', 1), (3, 'Color', 1);
INSERT INTO value (field, name) VALUES
    (2, '★'), (2, '★★'), (2, '★★★'), (2, '★★★★'), (2, '★★★★★'),
    (3, 'Red'), (3, 'Yellow'), (3, 'Green'), (3, 'Blue'), (3, 'Purple');
";

/// Up to format 12. Keywords are a field like others, but anything can have them: see
/// [`Value::things`]. The user may have made a field with this name before.
pub const KEYWORDS: &str = "
INSERT OR IGNORE INTO field (name) VALUES ('Keyword');
CREATE TABLE tagged (
    value INTEGER NOT NULL REFERENCES value(id) ON DELETE CASCADE,
    thing TEXT NOT NULL,
    PRIMARY KEY (value, thing)
) STRICT, WITHOUT ROWID;
";
pub const KEYWORD: &str = "Keyword";

/// Picked or rejected, at most one of them. The user may have made a field with this
/// name before.
pub const FLAGS: &str = "
INSERT OR IGNORE INTO field (name) VALUES ('Flag');
UPDATE field SET exclusive = 1 WHERE name = 'Flag';
INSERT OR IGNORE INTO value (field, name) SELECT id, 'Picked' FROM field WHERE name = 'Flag';
INSERT OR IGNORE INTO value (field, name) SELECT id, 'Rejected' FROM field WHERE name = 'Flag';
";
pub const FLAG: &str = "Flag";
pub const PICKED: &str = "Picked";
pub const REJECTED: &str = "Rejected";
pub const STATUS: &str = "Status";
/// Which one of several devices of the same model took a photo, such as "Andrew's iPhone 13".
/// The model stays as the camera. Made when it is first used, and a photo has one at most.
pub const DEVICE_NAME: &str = "Device name";

/// Fields that every library has.
pub const GROUP: u32 = 1;
pub const RATING: u32 = 2;
pub const COLOR: u32 = 3;

/// Longest name of a field or value, in characters.
const LONGEST: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub id: u32,
    pub name: String,
    /// A photo has at most one value.
    pub exclusive: bool,
}

impl Field {
    /// How the user sees it. Keywords are called tags on the screen,
    /// and a device is a camera.
    pub fn shown(&self) -> &str {
        match self.name.as_str() {
            KEYWORD => "Tag",
            DEVICE_NAME => "Camera name",
            name => name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value {
    pub id: u32,
    pub field: u32,
    pub name: String,
    /// Sorted. Can include photos that no longer exist.
    pub photos: Arc<Vec<PhotoId>>,
    /// Other things that have it, such as a day or a place. Sorted.
    pub things: Arc<Vec<Thing>>,
    /// That the user has given to the group itself, from 1. 0 for none. Only the UI knows how
    /// they look.
    pub color: u8,
    /// Of groups, from 1: no other one of this library ever has the same. 0 for values of other
    /// fields.
    pub number: u32,
    /// Of groups: that the user has chosen, from 1. 0 for the one that follows from the number.
    /// Only the UI knows how they look.
    pub emblem: u8,
    /// Of groups that are trips.
    pub trip: Option<crate::Trip>,
    /// What was merged into it, the oldest first.
    pub unions: Arc<Vec<Union>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fields {
    pub fields: Vec<Field>,
    /// Sorted by ID.
    pub values: Vec<Value>,
}

impl Fields {
    pub fn field(&self, id: u32) -> Option<&Field> {
        self.fields.iter().find(|field| field.id == id)
    }

    /// The groups around the one that this stands for, from the inside.
    pub(crate) fn all_around(&self, group: &Thing) -> Vec<u32> {
        let mut out = Vec::new();
        let mut inner = group.clone();
        let has = |inner: &Thing, out: &[u32]| {
            let mut values = self.values.iter();
            let outer = values.find(|v| v.field == GROUP && v.things.contains(inner))?;
            (!out.contains(&outer.id)).then_some(outer.id)
        };
        while let Some(outer) = has(&inner, &out) {
            out.push(outer);
            inner = graph::value(GROUP, outer);
        }
        out
    }

    pub fn value(&self, id: u32) -> Option<&Value> {
        let i = self.values.binary_search_by_key(&id, |v| v.id).ok()?;
        Some(&self.values[i])
    }

    fn named(&self, name: &str) -> Option<u32> {
        let mut fields = self.fields.iter();
        fields
            .find(|field| field.name.eq_ignore_ascii_case(name))
            .map(|field| field.id)
    }

    /// The field for keywords.
    pub fn keywords(&self) -> Option<u32> {
        self.named(KEYWORD)
    }

    /// The field for picked and rejected photos.
    pub fn flags(&self) -> Option<u32> {
        self.named(FLAG)
    }

    /// The field for what the user still wants to do with a photo.
    pub fn status(&self) -> Option<u32> {
        self.named(STATUS)
    }

    /// The value that has a name already, compared as the database does it.
    pub fn with_name(&self, field: u32, name: &str) -> Option<&Value> {
        let name = cleaned(name)?;
        let mut values = self.values.iter().filter(|value| value.field == field);
        values.find(|value| value.name.eq_ignore_ascii_case(&name))
    }

    /// Values of a field in the order they are shown in.
    pub fn values_of(&self, field: u32) -> Vec<&Value> {
        let mut values: Vec<&Value> = self.values.iter().filter(|v| v.field == field).collect();
        if !self.field(field).is_some_and(|field| field.exclusive) {
            values.sort_by_cached_key(|value| natural(&value.name));
        }
        values
    }

    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut Value> {
        self.values.iter_mut()
    }
}

/// Sorts names as people do: without case, and numbers by their value.
fn natural(name: &str) -> Vec<(u8, u64, String)> {
    let lower = name.to_lowercase();
    let mut out = Vec::new();
    let mut rest = lower.as_str();
    while let Some(first) = rest.chars().next() {
        let digits = first.is_ascii_digit();
        let end = rest.find(|c: char| c.is_ascii_digit() != digits);
        let (part, next) = rest.split_at(end.unwrap_or(rest.len()));
        out.push(match part.parse() {
            Ok(number) if digits => (0, number, String::new()),
            _ => (1, 0, part.to_owned()),
        });
        rest = next;
    }
    out
}

/// A name in the form it is stored in. `None` if nothing is left.
pub(crate) fn cleaned(name: &str) -> Option<String> {
    let words: Vec<&str> = name.split_whitespace().collect();
    let name: String = words.join(" ").chars().take(LONGEST).collect();
    (!name.is_empty()).then_some(name)
}

pub(crate) fn add(photos: &mut Arc<Vec<PhotoId>>, new: &[PhotoId]) {
    let photos = Arc::make_mut(photos);
    photos.extend(new);
    photos.sort_unstable();
    photos.dedup();
}

/// `gone` is sorted.
pub(crate) fn remove(photos: &mut Arc<Vec<PhotoId>>, gone: &[PhotoId]) {
    let affected = |photo: &PhotoId| gone.binary_search(photo).is_ok();
    // Others are shared with published states, so they are not copied.
    if photos.iter().any(affected) {
        Arc::make_mut(photos).retain(|photo| !affected(photo));
    }
}

impl Catalog {
    /// Gives photos a value, which is created if it is new, as is its field.
    /// Returns the value.
    pub fn assign(&self, mut photos: Vec<PhotoId>, field: &str, value: &str) -> Reply<u32> {
        let names = cleaned(field).zip(cleaned(value));
        self.command(move |w| {
            let (field, value) = names.ok_or(Error::NotFound)?;
            photos.sort_unstable();
            photos.dedup();
            w.assign(&photos, field, value)
        })
    }

    /// Makes a field without any value, so that it can be chosen before a photo has one.
    /// Returns the one that is there if it has this name already.
    pub fn add_field(&self, name: &str) -> Reply<u32> {
        let name = cleaned(name);
        self.command(move |w| {
            let field = w.field_named(&name.ok_or(Error::NotFound)?)?;
            let id = field.id;
            let fields = Arc::make_mut(&mut w.state.fields);
            if fields.field(id).is_none() {
                fields.fields.push(field);
            }
            Ok(id)
        })
    }

    /// Gives a value to something else than photos. Creates it like
    /// [`Catalog::assign`].
    pub fn tag(&self, thing: Thing, field: &str, value: &str) -> Reply<u32> {
        let names = cleaned(field).zip(cleaned(value));
        self.command(move |w| {
            let (field, value) = names.ok_or(Error::NotFound)?;
            // A group of a value that was deleted a moment ago.
            if !thing.values().all(|v| w.state.fields.value(v).is_some()) {
                return Err(Error::NotFound);
            }
            let id = w.or_as_before(|w| {
                let id = w.assign(&[], field, value)?;
                graph::link(&w.db, &thing, id)?;
                Ok(id)
            })?;
            w.change_things(id, |things| {
                if let Err(at) = things.binary_search(&thing) {
                    things.insert(at, thing);
                }
            });
            Ok(id)
        })
    }

    /// Takes it away again.
    pub fn untag(&self, thing: Thing, value: u32) -> Reply<()> {
        self.command(move |w| {
            graph::unlink(&w.db, &thing, value)?;
            w.change_things(value, |things| things.retain(|other| *other != thing));
            Ok(())
        })
    }

    /// Takes a value away from photos.
    pub fn unassign(&self, mut photos: Vec<PhotoId>, value: u32) -> Reply<()> {
        self.command(move |w| {
            photos.sort_unstable();
            w.unassign(&photos, value)
        })
    }

    /// Takes all values of a field away from photos.
    pub fn clear(&self, mut photos: Vec<PhotoId>, field: u32) -> Reply<()> {
        self.command(move |w| {
            photos.sort_unstable();
            let values: Vec<u32> = w
                .state
                .fields
                .values_of(field)
                .iter()
                .map(|v| v.id)
                .collect();
            w.drop_members(&photos, &values)?;
            for known in Arc::make_mut(&mut w.state.fields).values_mut() {
                if known.field == field {
                    remove(&mut known.photos, &photos);
                }
            }
            Ok(())
        })
    }

    /// Changes the name of a value. If the field has one with the new name, the
    /// two become one.
    ///
    /// Only with `merge`; [`Step::Separate`] takes them apart again. Otherwise it fails with
    /// [`Error::NameTaken`] and changes nothing.
    pub fn rename_value(&self, value: u32, name: &str, merge: bool) -> Reply<()> {
        let name = cleaned(name);
        self.command(move |w| {
            let name = name.ok_or(Error::NotFound)?;
            let old = w.state.fields.value(value).ok_or(Error::NotFound)?.clone();
            let sql = "SELECT id FROM thing
                       WHERE kind = 1 AND field = ?1 AND name = ?2 AND id != ?3";
            let other: Option<u32> =
                w.db.query_row(sql, params![old.field, name, value], |r| r.get(0))
                    .optional()?;
            if other.is_some() && !merge {
                return Err(Error::NameTaken);
            }
            let Some(other) = other else {
                w.db.execute(
                    "UPDATE thing SET name = ?1 WHERE id = ?2",
                    params![name, value],
                )?;
                let fields = Arc::make_mut(&mut w.state.fields);
                if let Some(known) = fields.values_mut().find(|v| v.id == value) {
                    known.name = name;
                }
                return Ok(());
            };
            let mut target = (*w.state.fields).clone();
            target.apply(&Step::Merge(value, other))?;
            w.restore_fields(Arc::new(target))
        })
    }

    /// Goes back to an earlier state of all fields and values, with the same numbers.
    /// Photos that no longer exist are left out.
    pub fn restore_fields(&self, target: Arc<Fields>) -> Reply<()> {
        self.command(move |w| w.restore_fields(target))
    }

    /// Gives a group a color of its own, or takes it away with 0. Its photos have nothing to do
    /// with it.
    pub fn color_value(&self, value: u32, color: u8) -> Reply<()> {
        self.command(move |w| {
            w.state.fields.value(value).ok_or(Error::NotFound)?;
            let sql = "UPDATE thing SET color = ?1 WHERE id = ?2";
            w.db.execute(sql, params![color, value])?;
            let fields = Arc::make_mut(&mut w.state.fields);
            if let Some(known) = fields.values_mut().find(|known| known.id == value) {
                known.color = color;
            }
            Ok(())
        })
    }

    /// Forgets a value. Its photos stay. A field of the user goes with its last
    /// value.
    pub fn remove_value(&self, value: u32) -> Reply<()> {
        self.command(move |w| {
            let field = w.state.fields.value(value).ok_or(Error::NotFound)?.field;
            w.db.execute("DELETE FROM thing WHERE id = ?1", [value])?;
            graph::forget_unlinked(&w.db)?;
            let fixed = field <= COLOR || {
                let known = &w.state.fields;
                let kept = [known.keywords(), known.flags(), known.status()];
                kept.contains(&Some(field))
            };
            let last = w.state.fields.values_of(field).len() == 1 && !fixed;
            if last {
                w.db.execute("DELETE FROM field WHERE id = ?1", [field])?;
            }
            let fields = Arc::make_mut(&mut w.state.fields);
            fields.values.retain(|v| v.id != value);
            for known in fields.values_mut() {
                if known.things.iter().any(|thing| thing.needs(value)) {
                    Arc::make_mut(&mut known.things).retain(|thing| !thing.needs(value));
                }
            }
            fields.fields.retain(|f| !last || f.id != field);
            Ok(())
        })
    }
}

impl Writer {
    /// Writes down all links as they are in memory now. There are few of them.
    pub(crate) fn restore_fields(&mut self, mut target: Arc<Fields>) -> Result<(), Error> {
        let now = self.state.fields.clone();
        let db = &self.db;
        let gone = |value: &&Value| target.value(value.id).is_none();
        for value in now.values.iter().filter(gone) {
            db.execute("DELETE FROM thing WHERE id = ?1", [value.id])?;
        }
        for field in now.fields.iter().filter(|f| target.field(f.id).is_none()) {
            db.execute("DELETE FROM field WHERE id = ?1", [field.id])?;
        }
        for field in target.fields.iter().filter(|f| now.field(f.id).is_none()) {
            let sql = "INSERT INTO field (id, name, exclusive) VALUES (?1, ?2, ?3)";
            db.execute(sql, params![field.id, field.name, field.exclusive])?;
        }
        // Names that are given up come first, because another value may need them.
        let known = |value: &Value| now.value(value.id).cloned();
        // Two may even have changed theirs, so all of them get one first that is longer
        // than any other can be.
        let renamed = |value: &&Value| known(value).is_some_and(|old| old.name != value.name);
        let renamed: Vec<&Value> = target.values.iter().filter(renamed).collect();
        let sql = "UPDATE thing SET name = ?1 WHERE id = ?2";
        for value in &renamed {
            let free = format!("{:0>1$}", value.id, LONGEST + 1);
            db.execute(sql, params![free, value.id])?;
        }
        for value in &renamed {
            db.execute(sql, params![value.name, value.id])?;
        }
        let mut take = db.prepare_cached("DELETE FROM member WHERE value = ?1 AND photo = ?2")?;
        let mut give = db.prepare_cached(
            "INSERT OR IGNORE INTO member (value, photo) SELECT ?1, id FROM photo WHERE id = ?2",
        )?;
        for value in &target.values {
            let old = known(value);
            if old.is_none() {
                let sql = "INSERT INTO thing (id, field, name) VALUES (?1, ?2, ?3)";
                db.execute(sql, params![value.id, value.field, value.name])?;
            }
            if old.as_ref().map_or(0, |old| old.color) != value.color {
                let sql = "UPDATE thing SET color = ?1 WHERE id = ?2";
                db.execute(sql, params![value.color, value.id])?;
            }
            if old.as_ref().is_some_and(|old| old.emblem != value.emblem) {
                marks::set_emblem(db, value.id, value.emblem)?;
            }
            if old.as_ref().and_then(|old| old.trip.as_ref()) != value.trip.as_ref() {
                trips::store(db, value.id, value.trip.as_ref())?;
            }
            let photos = old.map(|old| old.photos).unwrap_or_default();
            let missing = |all: &[PhotoId], photo: &PhotoId| all.binary_search(photo).is_err();
            for photo in photos.iter().filter(|photo| missing(&value.photos, photo)) {
                take.execute(params![value.id, photo.0 as i64])?;
            }
            for photo in value.photos.iter().filter(|photo| missing(&photos, photo)) {
                give.execute(params![value.id, photo.0 as i64])?;
            }
        }
        drop((take, give));
        let linked = |fields: &Fields| -> Vec<(u32, Arc<Vec<Thing>>)> {
            let values = fields
                .values
                .iter()
                .filter(|value| !value.things.is_empty());
            values.map(|v| (v.id, v.things.clone())).collect()
        };
        // What was about a value that was deleted now went with it.
        let same = linked(&now) == linked(&target) && !now.values.iter().any(|v| gone(&v));
        let changed = |value: &&Value| {
            now.value(value.id)
                .map_or(!value.unions.is_empty(), |old| old.unions != value.unions)
        };
        unions::store(&self.db, target.values.iter().filter(changed))?;
        marks::load(&self.db, Arc::make_mut(&mut target))?;
        self.state.fields = target;
        if !same {
            self.store_things()?;
        }
        Ok(())
    }

    fn store_things(&self) -> Result<(), Error> {
        let values = self.state.fields.values.iter();
        graph::replace(&self.db, values.map(|value| (value.id, &value.things[..])))
    }

    /// For commands of several steps: if a later one fails, the changes that the earlier
    /// ones made in memory are taken back, as those on the disk are.
    pub(crate) fn or_as_before<T>(
        &mut self,
        run: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let before = self.state.fields.clone();
        let result = run(self);
        if result.is_err() {
            self.state.fields = before;
        }
        result
    }

    fn change_things(&mut self, value: u32, change: impl FnOnce(&mut Vec<Thing>)) {
        let fields = Arc::make_mut(&mut self.state.fields);
        if let Some(known) = fields.values_mut().find(|known| known.id == value) {
            change(Arc::make_mut(&mut known.things));
        }
    }

    /// `photos` is sorted.
    pub(crate) fn unassign(&mut self, photos: &[PhotoId], value: u32) -> Result<(), Error> {
        self.drop_members(photos, &[value])?;
        for known in Arc::make_mut(&mut self.state.fields).values_mut() {
            if known.id == value {
                remove(&mut known.photos, photos);
            }
        }
        Ok(())
    }

    fn drop_members(&self, photos: &[PhotoId], values: &[u32]) -> Result<(), Error> {
        let sql = "DELETE FROM member WHERE value = ?1 AND photo = ?2";
        let mut delete = self.db.prepare_cached(sql)?;
        for value in values {
            // Most photos do not have it.
            let known = self.state.fields.value(*value);
            let has =
                |photo: &&PhotoId| known.is_some_and(|v| v.photos.binary_search(photo).is_ok());
            for photo in photos.iter().filter(has) {
                delete.execute(params![value, photo.0 as i64])?;
            }
        }
        Ok(())
    }

    /// The field on the disk with this name, which is made if there is none.
    fn field_named(&self, name: &str) -> Result<Field, Error> {
        let exclusive = name.eq_ignore_ascii_case(DEVICE_NAME);
        let sql = "INSERT OR IGNORE INTO field (name, exclusive) VALUES (?1, ?2)";
        self.db.execute(sql, params![name, exclusive])?;
        let sql = "SELECT id, name, exclusive FROM field WHERE name = ?1";
        let field = self.db.query_row(sql, [name], |r| {
            Ok(Field {
                id: r.get(0)?,
                name: r.get(1)?,
                exclusive: r.get(2)?,
            })
        })?;
        Ok(field)
    }

    pub(crate) fn assign(
        &mut self,
        photos: &[PhotoId],
        field: String,
        value: String,
    ) -> Result<u32, Error> {
        let field = self.field_named(&field)?;
        let db = &self.db;
        let sql = "INSERT OR IGNORE INTO thing (field, name) VALUES (?1, ?2)";
        db.execute(sql, params![field.id, value])?;
        let sql = "SELECT id, name FROM thing WHERE kind = 1 AND field = ?1 AND name = ?2";
        let (id, name): (u32, String) = db.query_row(sql, params![field.id, value], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        // At most one value of some fields.
        let others: Vec<u32> = if field.exclusive {
            let values = self.state.fields.values_of(field.id);
            values.iter().map(|v| v.id).filter(|v| *v != id).collect()
        } else {
            Vec::new()
        };
        self.drop_members(photos, &others)?;
        {
            // Photos removed in the meantime are skipped.
            let mut insert = self.db.prepare_cached(
                "INSERT OR IGNORE INTO member (value, photo) SELECT ?1, id FROM photo WHERE id = ?2",
            )?;
            for photo in photos {
                insert.execute(params![id, photo.0 as i64])?;
            }
        }
        let fields = Arc::make_mut(&mut self.state.fields);
        if fields.field(field.id).is_none() {
            fields.fields.push(field.clone());
        }
        let new = fields.value(id).is_none();
        if new {
            // New IDs are the highest.
            fields.values.push(Value {
                id,
                field: field.id,
                name,
                photos: Default::default(),
                things: Default::default(),
                color: 0,
                number: 0,
                emblem: 0,
                trip: None,
                unions: Default::default(),
            });
        }
        if new && field.id == GROUP {
            marks::load(&self.db, fields)?;
        }
        for known in fields.values_mut() {
            if known.id == id {
                add(&mut known.photos, photos);
            } else if others.contains(&known.id) {
                remove(&mut known.photos, photos);
            }
        }
        Ok(id)
    }
}

/// Format 21.
pub(crate) fn add_colors(db: &Connection, to: i64) -> Result<(), Error> {
    change(
        db,
        to,
        "ALTER TABLE thing ADD COLUMN color INTEGER NOT NULL DEFAULT 0;",
    )?;
    Ok(())
}

pub(crate) fn load(db: &Connection) -> Result<Fields, Error> {
    let fields = db
        .prepare("SELECT id, name, exclusive FROM field ORDER BY id")?
        .query_map([], |r| {
            Ok(Field {
                id: r.get(0)?,
                name: r.get(1)?,
                exclusive: r.get(2)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let mut values: Vec<Value> = db
        .prepare("SELECT id, field, name, color FROM thing WHERE kind = 1 ORDER BY id")?
        .query_map([], |r| {
            Ok(Value {
                id: r.get(0)?,
                field: r.get(1)?,
                name: r.get(2)?,
                photos: Default::default(),
                things: Default::default(),
                color: r.get(3)?,
                number: 0,
                emblem: 0,
                trip: None,
                unions: Default::default(),
            })
        })?
        .collect::<Result<_, _>>()?;
    let mut select = db.prepare("SELECT photo FROM member WHERE value = ?1 ORDER BY photo")?;
    for value in &mut values {
        let photos = select.query_map([value.id], |r| Ok(PhotoId(r.get::<_, i64>(0)? as u64)))?;
        value.photos = Arc::new(photos.collect::<Result<_, _>>()?);
    }
    let mut linked = graph::load(db)?.into_iter().peekable();
    for value in &mut values {
        let mut things = Vec::new();
        while let Some((_, thing)) = linked.next_if(|(id, _)| *id <= value.id) {
            things.push(thing);
        }
        value.things = Arc::new(things);
    }
    unions::load(db, &mut values)?;
    let mut fields = Fields { fields, values };
    marks::load(db, &mut fields)?;
    trips::load(db, &mut fields)?;
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_sort_naturally() {
        let mut names = ["Trip 10", "trip 9", "Anna", "10", "9", "Trip"];
        names.sort_by_key(|name| natural(name));
        assert_eq!(names, ["9", "10", "Anna", "Trip", "trip 9", "Trip 10"]);
        assert_eq!(cleaned("  a \n b "), Some("a b".into()));
        assert_eq!(cleaned(" \t"), None);
    }
}
