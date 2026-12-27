//! Thousands of random changes, compared after each of them with a second implementation
//! that is as simple as possible. The disk must say the same as the memory, too.

use memories_catalog::{By, Catalog, Clause, Fields, Given, NewPhoto, Snapshot, Thing};
use memories_core::{FolderId, PhotoId};
use memories_testkit::Rng;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

type Photos = BTreeSet<PhotoId>;

#[derive(Clone, Debug, PartialEq)]
struct Value {
    /// In lower case, which is how fields are told apart.
    field: String,
    name: String,
    photos: Photos,
    things: BTreeSet<Thing>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Said {
    fields: BTreeMap<String, String>,
    values: BTreeMap<u32, Value>,
}

#[derive(Default)]
struct Model {
    folders: BTreeMap<u32, u32>,
    photos: BTreeMap<PhotoId, (u32, u32)>,
    said: Said,
    /// Of the source: by field and value.
    given: BTreeMap<(String, String), Photos>,
}

const FIXED: [&str; 5] = ["group", "rating", "color", "keyword", "flag"];

fn exclusive(field: &str) -> bool {
    ["rating", "color", "flag"].contains(&field)
}

fn said(fields: &Fields) -> Said {
    let name = |id| fields.field(id).unwrap().name.clone();
    let own = fields.fields.iter();
    let values = fields.values.iter().map(|v| {
        let value = Value {
            field: name(v.field).to_lowercase(),
            name: v.name.clone(),
            photos: v.photos.iter().copied().collect(),
            things: v.things.iter().cloned().collect(),
        };
        assert!(v.photos.is_sorted_by(|a, b| a < b), "sorted, each once");
        assert!(v.things.is_sorted_by(|a, b| a < b), "sorted, each once");
        (v.id, value)
    });
    Said {
        fields: own
            .map(|f| (f.name.to_lowercase(), f.name.clone()))
            .collect(),
        values: values.collect(),
    }
}

impl Model {
    fn named(&self, field: &str, name: &str) -> Option<u32> {
        let mut all = self.said.values.iter();
        all.find(|(_, v)| v.field == field && v.name.eq_ignore_ascii_case(name))
            .map(|(id, _)| *id)
    }

    /// `id` is what the catalog says, which must be right.
    fn assign(&mut self, photos: &[PhotoId], field: &str, name: &str, id: u32) {
        let key = field.to_lowercase();
        match self.named(&key, name) {
            Some(known) => assert_eq!(known, id),
            None => assert!(!self.said.values.contains_key(&id)),
        }
        self.said.fields.entry(key.clone()).or_insert(field.into());
        for value in self.said.values.values_mut() {
            if value.field == key && exclusive(&key) {
                value.photos.retain(|photo| !photos.contains(photo));
            }
        }
        let new = Value {
            field: key,
            name: name.into(),
            photos: Photos::new(),
            things: BTreeSet::new(),
        };
        let value = self.said.values.entry(id).or_insert(new);
        value.photos.extend(photos);
    }

    fn remove_value(&mut self, id: u32) {
        let field = self.said.values.remove(&id).unwrap().field;
        for value in self.said.values.values_mut() {
            value.things.retain(|thing| !about(thing, id));
        }
        let mut left = self.said.values.values();
        if !FIXED.contains(&field.as_str()) && !left.any(|v| v.field == field) {
            self.said.fields.remove(&field);
        }
    }

    fn merge(&mut self, from: u32, to: u32) {
        let old = self.said.values.remove(&from).unwrap();
        let other = self.said.values.get_mut(&to).unwrap();
        other.photos.extend(old.photos);
        other.things.extend(old.things);
        for value in self.said.values.values_mut() {
            let things = std::mem::take(&mut value.things).into_iter();
            value.things = things.map(|thing| pointed(thing, from, to)).collect();
        }
    }

    fn forget_folder(&mut self, folder: u32) {
        self.photos.retain(|_, (of, _)| *of != folder);
        self.forget_photos();
    }

    fn forget_photos(&mut self) {
        let photos = &self.photos;
        let known = |photo: &PhotoId| photos.contains_key(photo);
        let values = self.said.values.values_mut().map(|v| &mut v.photos);
        for all in values.chain(self.given.values_mut()) {
            all.retain(known);
        }
    }

    /// As the comment of `Catalog::apply_source` says it.
    fn apply_source(&mut self, seen: &[PhotoId], given: &[Given], fields: &Fields) {
        let mut new: BTreeMap<(String, String), (&Given, Photos)> = BTreeMap::new();
        for one in given {
            let key = (one.field.to_lowercase(), one.value.to_lowercase());
            let entry = new.entry(key).or_insert((one, Photos::new()));
            entry.1.extend(&one.photos);
        }
        for ((field, name), had) in &mut self.given {
            let now = new.get(&(field.clone(), name.clone()));
            for photo in seen {
                if had.contains(photo) && !now.is_some_and(|(_, now)| now.contains(photo)) {
                    had.remove(photo);
                    for value in self.said.values.values_mut() {
                        if value.field == *field && value.name.eq_ignore_ascii_case(name) {
                            value.photos.remove(photo);
                        }
                    }
                }
            }
        }
        for ((field, key), (one, photos)) in new {
            let name = &one.value;
            let had = self.given.entry((field.clone(), key)).or_default();
            let mut photos: Vec<PhotoId> = photos.difference(had).copied().collect();
            had.extend(&photos);
            photos.retain(|photo| {
                let mut values = self.said.values.values();
                !values.any(|v| {
                    let same = exclusive(&field) || v.name.eq_ignore_ascii_case(name);
                    v.field == field && same && v.photos.contains(photo)
                })
            });
            if !photos.is_empty() {
                let id = self.named(&field, name);
                // A new one: the number is checked by the comparison that follows.
                let id = id.unwrap_or_else(|| {
                    let of = |v: &&memories_catalog::Value| {
                        fields.field(v.field).unwrap().name.to_lowercase() == field
                    };
                    let mut all = fields.values.iter().filter(of);
                    all.find(|v| v.name.eq_ignore_ascii_case(name)).unwrap().id
                });
                self.assign(&photos, &one.field, name, id);
            }
        }
    }

    fn check(&self, snapshot: &Snapshot) {
        let photos = &snapshot.photos;
        let ids = photos.id.iter().zip(photos.folder.iter());
        let ids: Vec<(PhotoId, u32)> = ids.map(|(id, folder)| (*id, folder.0)).collect();
        let expected = self.photos.iter().map(|(id, (folder, _))| (*id, *folder));
        assert_eq!(ids, expected.collect::<Vec<_>>());
        let mut now = said(&snapshot.fields);
        // The memory may still have those that were removed.
        for value in now.values.values_mut() {
            value.photos.retain(|photo| self.photos.contains_key(photo));
        }
        assert_eq!(now, self.said);
    }
}

fn about(thing: &Thing, value: u32) -> bool {
    pointed(thing.clone(), value, u32::MAX) != *thing
}

fn pointed(thing: Thing, from: u32, to: u32) -> Thing {
    let Thing::Group(mut clauses) = thing else {
        return thing;
    };
    for clause in &mut clauses {
        if matches!(clause.by, By::Field(_)) && clause.key == i64::from(from) {
            clause.key = to.into();
        }
    }
    Thing::Group(clauses)
}

struct Random(Rng);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0.below(n as u64) as usize
    }

    fn of<T: Clone>(&mut self, all: &[T]) -> Option<T> {
        (!all.is_empty()).then(|| all[self.below(all.len())].clone())
    }

    /// Several, now and then none or the same one twice.
    fn some<T: Clone>(&mut self, all: &[T]) -> Vec<T> {
        let count = self.below(5);
        (0..count).filter_map(|_| self.of(all)).collect()
    }

    fn name(&mut self) -> (&'static str, &'static str) {
        let names: &[&str] = &["Rome", "rome", "Italy", "ITALY", "Sun", "x"];
        let (field, names) = self
            .of(&[
                ("Group", names),
                ("Keyword", names),
                ("Person", names),
                ("person", names),
                ("Place", names),
                ("Rating", &["★", "★★★", "★★★★★"]),
                ("Color", &["red", "Blue", "Own"]),
                ("Flag", &["Picked", "Rejected"]),
            ])
            .unwrap();
        (field, self.of(names).unwrap())
    }

    fn thing(&mut self, values: &[u32]) -> Thing {
        if self.below(4) == 0 {
            let words = self.of(&["beach", "Beach", "is:picked 2019"]).unwrap();
            return Thing::Search(words.into());
        }
        let clauses = (0..1 + self.below(3)).map(|_| match self.below(4) {
            0 => Clause {
                by: By::Other("day".into()),
                key: self.below(3) as i64 - 1,
            },
            1 => Clause {
                by: By::Field(1),
                key: i64::MAX,
            },
            _ => Clause {
                by: By::Field(1 + self.below(3) as u32),
                key: self.of(values).map_or(i64::MAX, i64::from),
            },
        });
        Thing::Group(clauses.collect())
    }
}

fn photo(number: u32, modified: i64) -> NewPhoto {
    NewPhoto {
        serial: None,
        path: format!("{number}.jpg"),
        raw: None,
        file_size: 1000,
        modified,
        taken: None,
        device: None,
        location: None,
        width: 6,
        height: 4,
        duration: 0,
        shot: Default::default(),
        lens: None,
        caption: None,
    }
}

fn check_disk(path: &Path, model: &Model) {
    model.check(&Catalog::open(path).unwrap().snapshot());
    let db = rusqlite::Connection::open(path).unwrap();
    let mut broken = db.prepare("PRAGMA foreign_key_check").unwrap();
    assert!(!broken.exists([]).unwrap());
    let whole = db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0));
    assert_eq!(whole.unwrap(), "ok");
    // Every thing is linked, and is there once.
    let things: BTreeSet<&Thing> = model.said.values.values().flat_map(|v| &v.things).collect();
    let sql = "SELECT count(*) FROM thing WHERE kind != 1";
    let count: i64 = db.query_row(sql, [], |r| r.get(0)).unwrap();
    assert_eq!(count, things.len() as i64);
}

fn run(seed: u64, steps: usize) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let mut catalog = Catalog::open(&path).unwrap();
    let mut random = Random(Rng(seed));
    let mut model = Model {
        said: said(&catalog.snapshot().fields),
        ..Model::default()
    };
    let source = catalog.add_source("/l".into(), true).wait().unwrap();
    let mut states: Vec<(Arc<Fields>, Said)> = Vec::new();
    let mut done: HashMap<usize, usize> = HashMap::new();
    let mut highest = 0;
    for step in 0..steps {
        let photos: Vec<PhotoId> = model.photos.keys().copied().collect();
        let values: Vec<u32> = model.said.values.keys().copied().collect();
        let action = random.below(16);
        *done.entry(action).or_default() += 1;
        match action {
            0 | 1 => {
                let place = random.below(3) as u32;
                let folder = catalog.add_folder(format!("/{place}").into());
                let folder = folder.wait().unwrap().0;
                let known = model.folders.insert(place, folder);
                assert!(known.is_none_or(|known| known == folder));
                let numbers: Vec<u32> = random.some(&(0..12).collect::<Vec<_>>());
                let new = numbers.iter().map(|n| photo(*n, step as i64)).collect();
                let ids = catalog.put_photos(FolderId(folder), new).wait().unwrap();
                for (id, number) in ids.into_iter().zip(numbers) {
                    let mut all = model.photos.iter();
                    let same = all.find(|(_, at)| **at == (folder, number));
                    match same.map(|(known, _)| *known) {
                        Some(known) => assert_eq!(known, id),
                        None => assert!(id.0 > highest, "numbers are not used again"),
                    }
                    highest = highest.max(id.0);
                    model.photos.insert(id, (folder, number));
                }
            }
            2 if random.below(4) == 0 => {
                let places: Vec<u32> = model.folders.keys().copied().collect();
                if let Some(place) = random.of(&places) {
                    let folder = model.folders.remove(&place).unwrap();
                    catalog.remove_folder(FolderId(folder)).wait().unwrap();
                    model.forget_folder(folder);
                }
            }
            2..=5 => {
                let (photos, (field, name)) = (random.some(&photos), random.name());
                let id = catalog.assign(photos.clone(), field, name).wait().unwrap();
                model.assign(&photos, field, name, id);
            }
            6 => {
                let photos = random.some(&photos);
                if let Some(value) = random.of(&values) {
                    catalog.unassign(photos.clone(), value).wait().unwrap();
                    let value = model.said.values.get_mut(&value).unwrap();
                    value.photos.retain(|photo| !photos.contains(photo));
                }
            }
            7 => {
                let photos = random.some(&photos);
                let fields = catalog.snapshot().fields;
                let field = random.of(&fields.fields).unwrap();
                catalog.clear(photos.clone(), field.id).wait().unwrap();
                for value in model.said.values.values_mut() {
                    if value.field == field.name.to_lowercase() {
                        value.photos.retain(|photo| !photos.contains(photo));
                    }
                }
            }
            8 | 9 => {
                // Also about values that were deleted, which is refused.
                let mut any = values.clone();
                any.extend((1..=5).map(|n| n * 7));
                let (thing, (field, name)) = (random.thing(&any), random.name());
                let gone = |id: &u32| !values.contains(id) && about(&thing, *id);
                let refused = any.iter().any(gone);
                match catalog.tag(thing.clone(), field, name).wait() {
                    Ok(id) => {
                        assert!(!refused);
                        model.assign(&[], field, name, id);
                        let value = model.said.values.get_mut(&id).unwrap();
                        value.things.insert(thing);
                    }
                    Err(error) => assert!(refused, "{error}"),
                }
            }
            10 => {
                let all = model.said.values.iter();
                let all = all.flat_map(|(id, v)| v.things.iter().map(|t| (*id, t.clone())));
                let mut all: Vec<_> = all.collect();
                // Something that it does not have.
                all.extend(random.of(&values).map(|id| (id, random.thing(&values))));
                if let Some((id, thing)) = random.of(&all) {
                    catalog.untag(thing.clone(), id).wait().unwrap();
                    model
                        .said
                        .values
                        .get_mut(&id)
                        .unwrap()
                        .things
                        .remove(&thing);
                }
            }
            11 | 12 => {
                let Some(id) = random.of(&values) else {
                    continue;
                };
                let (name, merge) = (random.name().1, random.below(2) == 0);
                let field = model.said.values[&id].field.clone();
                let other = model.named(&field, name).filter(|other| *other != id);
                let renamed = catalog.rename_value(id, name, merge).wait();
                match other {
                    Some(other) if merge => {
                        renamed.unwrap();
                        model.merge(id, other);
                    }
                    Some(_) => assert!(renamed.is_err()),
                    None => {
                        renamed.unwrap();
                        model.said.values.get_mut(&id).unwrap().name = name.into();
                    }
                }
            }
            13 if random.below(3) == 0 => {
                if let Some(id) = random.of(&values) {
                    catalog.remove_value(id).wait().unwrap();
                    model.remove_value(id);
                }
            }
            13 | 14 => {
                if let Some((fields, said)) = random.of(&states) {
                    catalog.restore_fields(fields).wait().unwrap();
                    model.said = said;
                    model.forget_photos();
                }
            }
            _ => {
                let seen: Vec<PhotoId> = photos
                    .iter()
                    .copied()
                    .filter(|_| random.below(4) != 0)
                    .collect();
                let given: Vec<Given> = (0..random.below(6))
                    .map(|_| {
                        let (field, value) = random.name();
                        Given {
                            field: field.into(),
                            value: value.into(),
                            photos: random.some(&seen),
                        }
                    })
                    .collect();
                let applied = catalog.apply_source(source, seen.clone(), given.clone(), "".into());
                applied.wait().unwrap();
                model.apply_source(&seen, &given, &catalog.snapshot().fields);
            }
        }
        let snapshot = catalog.snapshot();
        model.check(&snapshot);
        states.push((snapshot.fields, model.said.clone()));
        if step % 20 == 0 {
            check_disk(&path, &model);
        }
        if step % 97 == 0 {
            drop(catalog);
            catalog = Catalog::open(&path).unwrap();
        }
    }
    check_disk(&path, &model);
    assert_eq!(done.len(), 16, "each kind of change was tried");
}

#[test]
fn random_changes_do_what_a_simple_model_does() {
    std::thread::scope(|scope| {
        for seed in 1..=6 {
            // The seed is in the message of a failure.
            let name = format!("seed {seed}");
            let thread = std::thread::Builder::new().name(name);
            thread.spawn_scoped(scope, move || run(seed, 500)).unwrap();
        }
    });
}
