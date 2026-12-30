//! Things and the links between them.
//!
//! Everything that the library knows besides photos is a thing: values such as groups,
//! keywords and stars, groups that are only on the screen, such as a day or the days of a
//! camera, and saved searches. A link says how one belongs to another. New kinds of things
//! and links need no new tables.
//!
//! Photos have tables of their own (`photo`, `member`), because there are millions.

use crate::Error;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;

/// `kind` of a thing. Values have 1.
const GROUP: i64 = 2;
const SEARCH: i64 = 3;

/// `kind` of a link: the source has the target, which is a value.
const HAS: i64 = 1;

const SCHEMA: &str = "
-- The numbers of values are those that they always had.
CREATE TABLE thing (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind INTEGER NOT NULL DEFAULT 1,
    -- Of values.
    field INTEGER REFERENCES field(id) ON DELETE CASCADE,
    -- Of values, and the words of searches. Groups are told by their conditions.
    name TEXT NOT NULL COLLATE NOCASE
) STRICT;
CREATE UNIQUE INDEX thing_value ON thing(field, name) WHERE kind = 1;
CREATE INDEX thing_kind ON thing(kind) WHERE kind != 1;
CREATE TABLE link (
    kind INTEGER NOT NULL,
    source INTEGER NOT NULL REFERENCES thing(id) ON DELETE CASCADE,
    target INTEGER NOT NULL REFERENCES thing(id) ON DELETE CASCADE,
    PRIMARY KEY (kind, source, target)
) STRICT, WITHOUT ROWID;
CREATE INDEX link_target ON link(target);
-- A photo belongs to a group if all of them are true for it. If one is about a value, that
-- is the target, and otherwise there is only the key.
CREATE TABLE condition (
    thing INTEGER NOT NULL REFERENCES thing(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    criterion TEXT NOT NULL,
    key INTEGER NOT NULL,
    target INTEGER REFERENCES thing(id) ON DELETE CASCADE,
    PRIMARY KEY (thing, position)
) STRICT, WITHOUT ROWID;
CREATE INDEX condition_target ON condition(target) WHERE target IS NOT NULL;
-- Without one of its conditions, a group would be a larger one.
CREATE TRIGGER condition_gone AFTER DELETE ON condition BEGIN
    DELETE FROM thing WHERE id = old.thing;
END;
";

/// What a condition is about.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum By {
    /// A field. The key is the number of a value, or something else for photos without
    /// one.
    Field(u32),
    /// Only the engine knows what it means.
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Clause {
    pub by: By,
    pub key: i64,
}

/// Something besides photos that can have a value.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Thing {
    /// All photos for which this is true, also those that come later.
    Group(Vec<Clause>),
    /// What these words find.
    Search(String),
}

impl Clause {
    /// The value that it is about.
    pub fn value(&self) -> Option<u32> {
        match self.by {
            By::Field(_) => u32::try_from(self.key).ok(),
            By::Other(_) => None,
        }
    }

    fn criterion(&self) -> String {
        match &self.by {
            By::Field(id) => format!("field:{id}"),
            By::Other(name) => name.clone(),
        }
    }

    fn new(criterion: &str, key: i64) -> Self {
        let field = criterion
            .strip_prefix("field:")
            .and_then(|id| id.parse().ok());
        let by = field.map_or_else(|| By::Other(criterion.into()), By::Field);
        Self { by, key }
    }
}

/// What stands for a value.
pub(crate) fn value(field: u32, value: u32) -> Thing {
    Thing::Group(vec![Clause {
        by: By::Field(field),
        key: value.into(),
    }])
}

impl Thing {
    /// The same after one value has become another.
    pub(crate) fn pointed(&self, from: u32, to: u32) -> Self {
        self.mapped(|id| if id == from { to } else { id })
    }

    /// The same with other numbers for the values in it.
    pub(crate) fn mapped(&self, other: impl Fn(u32) -> u32) -> Self {
        let Self::Group(conditions) = self else {
            return self.clone();
        };
        let mut conditions = conditions.clone();
        for condition in &mut conditions {
            if let Some(value) = condition.value() {
                condition.key = other(value).into();
            }
        }
        Self::Group(conditions)
    }

    /// The values that are part of what it is.
    pub(crate) fn values(&self) -> impl Iterator<Item = u32> + '_ {
        let conditions = match self {
            Self::Group(conditions) => &conditions[..],
            Self::Search(_) => &[],
        };
        conditions.iter().filter_map(Clause::value)
    }

    pub(crate) fn needs(&self, value: u32) -> bool {
        self.values().any(|other| other == value)
    }

    /// Such as `device=3/field:4=17`.
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Group(conditions) => {
                let part = |c: &Clause| format!("{}={}", c.criterion(), c.key);
                conditions.iter().map(part).collect::<Vec<_>>().join("/")
            }
            // Each is one line.
            Self::Search(words) => format!("search:{}", words.replace('\n', " ")),
        }
    }

    /// From the text that formats up to 12 had, and merged groups have.
    pub(crate) fn from_text(text: &str) -> Option<Self> {
        if let Some(words) = text.strip_prefix("search:") {
            return Some(Self::Search(words.into()));
        }
        let part = |part: &str| {
            let (criterion, key) = part.rsplit_once('=')?;
            Some(Clause::new(criterion, key.parse().ok()?))
        };
        let conditions = text.split('/').map(part);
        conditions.collect::<Option<_>>().map(Self::Group)
    }
}

fn conditions(db: &Connection, thing: i64) -> Result<Vec<Clause>, Error> {
    let sql = "SELECT criterion, coalesce(target, key) FROM condition WHERE thing = ?1
               ORDER BY position";
    let mut select = db.prepare_cached(sql)?;
    let rows = select.query_map([thing], |r| {
        Ok(Clause::new(&r.get::<_, String>(0)?, r.get(1)?))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The number of a thing, if it is there.
fn find(db: &Connection, thing: &Thing) -> Result<Option<i64>, Error> {
    match thing {
        Thing::Search(words) => {
            // Large and small letters are the same to the search, but not to the user.
            // `kind != 1` lets the database use the index that leaves out all values.
            let sql = "SELECT id FROM thing
                       WHERE kind = ?1 AND kind != 1 AND name = ?2 COLLATE BINARY";
            let mut select = db.prepare_cached(sql)?;
            Ok(select
                .query_row(params![SEARCH, words], |r| r.get(0))
                .optional()?)
        }
        Thing::Group(wanted) => {
            let sql = "SELECT id FROM thing WHERE kind = ?1 AND kind != 1";
            let mut select = db.prepare_cached(sql)?;
            let mut rows = select.query([GROUP])?;
            while let Some(r) = rows.next()? {
                let id = r.get(0)?;
                if conditions(db, id)? == *wanted {
                    return Ok(Some(id));
                }
            }
            Ok(None)
        }
    }
}

fn make(db: &Connection, thing: &Thing) -> Result<i64, Error> {
    match find(db, thing)? {
        Some(id) => Ok(id),
        None => create(db, thing),
    }
}

fn create(db: &Connection, thing: &Thing) -> Result<i64, Error> {
    let (kind, name) = match thing {
        Thing::Search(words) => (SEARCH, words.as_str()),
        Thing::Group(_) => (GROUP, ""),
    };
    db.execute(
        "INSERT INTO thing (kind, name) VALUES (?1, ?2)",
        params![kind, name],
    )?;
    let id = db.last_insert_rowid();
    if let Thing::Group(conditions) = thing {
        let sql = "INSERT INTO condition (thing, position, criterion, key, target)
                   VALUES (?1, ?2, ?3, ?4, ?5)";
        let mut insert = db.prepare_cached(sql)?;
        for (position, condition) in conditions.iter().enumerate() {
            let (criterion, target) = (condition.criterion(), condition.value());
            insert.execute(params![
                id,
                position as i64,
                criterion,
                condition.key,
                target
            ])?;
        }
    }
    Ok(id)
}

/// Gives a value to a thing.
pub(crate) fn link(db: &Connection, thing: &Thing, value: u32) -> Result<(), Error> {
    connect(db, make(db, thing)?, value)
}

fn connect(db: &Connection, source: i64, value: u32) -> Result<(), Error> {
    let sql = "INSERT OR IGNORE INTO link (kind, source, target) VALUES (?1, ?2, ?3)";
    db.prepare_cached(sql)?
        .execute(params![HAS, source, value])?;
    Ok(())
}

/// Takes it away again, and the thing if it has nothing left.
pub(crate) fn unlink(db: &Connection, thing: &Thing, value: u32) -> Result<(), Error> {
    if let Some(source) = find(db, thing)? {
        let sql = "DELETE FROM link WHERE kind = ?1 AND source = ?2 AND target = ?3";
        db.execute(sql, params![HAS, source, value])?;
        forget_unlinked(db)?;
    }
    Ok(())
}

/// Forgets what has nothing any more, except for values.
pub(crate) fn forget_unlinked(db: &Connection) -> Result<(), Error> {
    let sql = "DELETE FROM thing WHERE kind > 1 AND kind != 1
               AND NOT EXISTS (SELECT 1 FROM link WHERE kind = ?1 AND source = thing.id)";
    db.execute(sql, [HAS])?;
    Ok(())
}

/// Makes the links to exactly these: for each value, what has it.
pub(crate) fn replace<'a>(
    db: &Connection,
    all: impl Iterator<Item = (u32, &'a [Thing])>,
) -> Result<(), Error> {
    db.execute("DELETE FROM link WHERE kind = ?1", [HAS])?;
    db.execute("DELETE FROM thing WHERE kind > 1 AND kind != 1", [])?;
    // Nothing is there now, so nothing has to be looked for.
    let mut made: HashMap<&Thing, i64> = HashMap::new();
    for (value, things) in all {
        for thing in things {
            let source = match made.get(thing) {
                Some(id) => *id,
                None => create(db, thing)?,
            };
            made.insert(thing, source);
            connect(db, source, value)?;
        }
    }
    Ok(())
}

/// What has each value, by its number. Sorted.
pub(crate) fn load(db: &Connection) -> Result<Vec<(u32, Thing)>, Error> {
    let sql = "SELECT link.target, thing.id, thing.kind, thing.name FROM link
               JOIN thing ON thing.id = link.source WHERE link.kind = ?1";
    let mut select = db.prepare(sql)?;
    let mut rows = select.query([HAS])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let thing = match r.get(2)? {
            GROUP => Thing::Group(conditions(db, r.get(1)?)?),
            SEARCH => Thing::Search(r.get(3)?),
            // From a newer version of the program.
            _ => continue,
        };
        out.push((r.get(0)?, thing));
    }
    out.sort();
    Ok(out)
}

/// Upgrades format 12, in which values had a table and all other things were texts.
pub(crate) fn upgrade(db: &Connection, to: i64) -> Result<(), Error> {
    // Tables that others refer to are replaced. The references are checked at the end.
    db.pragma_update(None, "foreign_keys", false)?;
    let done = convert(db, to);
    if done.is_err() {
        let _ = db.execute_batch("ROLLBACK");
    }
    db.pragma_update(None, "foreign_keys", true)?;
    done
}

fn convert(db: &Connection, to: i64) -> Result<(), Error> {
    db.execute_batch(&format!(
        "BEGIN; {SCHEMA}
         INSERT INTO thing (id, kind, field, name) SELECT id, 1, field, name FROM value;
         CREATE TABLE new_member (
             value INTEGER NOT NULL REFERENCES thing(id) ON DELETE CASCADE,
             photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
             PRIMARY KEY (value, photo)
         ) STRICT, WITHOUT ROWID;
         INSERT INTO new_member SELECT value, photo FROM member ORDER BY value, photo;
         DROP TABLE member;
         ALTER TABLE new_member RENAME TO member;
         CREATE INDEX member_photo ON member(photo);
         -- Numbers of deleted values are not used again.
         INSERT INTO sqlite_sequence (name, seq)
             SELECT 'thing', 0 WHERE NOT EXISTS
                 (SELECT 1 FROM sqlite_sequence WHERE name = 'thing');
         UPDATE sqlite_sequence SET seq = max(seq, coalesce(
             (SELECT seq FROM sqlite_sequence WHERE name = 'value'), 0)) WHERE name = 'thing';"
    ))?;
    let texts: Vec<(u32, String)> = db
        .prepare("SELECT value, thing FROM tagged")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let exists = |value: u32| -> Result<bool, Error> {
        let sql = "SELECT 1 FROM thing WHERE id = ?1 AND kind = 1";
        Ok(db.query_row(sql, [value], |_| Ok(())).optional()?.is_some())
    };
    for (value, text) in texts {
        // Those about a value that was deleted since held no photos any more.
        let Some(thing) = Thing::from_text(&text) else {
            continue;
        };
        let mut whole = true;
        for value in thing.values() {
            whole &= exists(value)?;
        }
        if whole {
            link(db, &thing, value)?;
        }
    }
    db.execute_batch("DROP TABLE tagged; DROP TABLE value;")?;
    let broken = db.prepare("PRAGMA foreign_key_check")?.exists([])?;
    if broken {
        return Err(Error::Database("the library could not be converted".into()));
    }
    db.execute_batch(&format!("PRAGMA user_version = {to}; COMMIT;"))?;
    Ok(())
}
