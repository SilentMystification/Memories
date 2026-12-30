//! Random changes of everything that a catalog knows. After each of them, what is in memory
//! must be what a program finds that opens the same file. `MEMORIES_CHAOS=100` tries more.

use memories_catalog::{
    Batch, Came, Catalog, Clock, Condition, FaceTold, Fact, Fields, Found, FoundFace, Located,
    NewPhoto, OnVolume, RawFile, Relink, Snapshot, Step, Union,
};
use memories_core::{Edit, FolderId, PhotoId};
use memories_testkit::Rng;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

struct Random(Rng);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0.below(n as u64) as usize
    }

    fn one<T: Clone>(&mut self, all: &[T]) -> Option<T> {
        (!all.is_empty()).then(|| all[self.below(all.len())].clone())
    }

    fn some<T: Clone + Ord>(&mut self, all: &[T]) -> Vec<T> {
        let mut out: Vec<T> = Vec::new();
        for _ in 0..self.below(5) {
            // Each once, in any order.
            out.extend(self.one(all).filter(|one| !out.contains(one)));
        }
        out
    }

    fn maybe<T>(&mut self, value: impl FnOnce(&mut Self) -> T) -> Option<T> {
        (self.below(2) == 0).then(|| value(self))
    }

    fn name(&mut self) -> String {
        self.one(&["One", "one", "Two", "Drei", "", "ÄÖ"])
            .unwrap()
            .into()
    }

    fn raw(&mut self) -> RawFile {
        RawFile {
            path: format!("{}.arw", self.below(6)),
            file_size: 5000 + self.below(3) as u64,
            modified: self.below(4) as i64,
        }
    }

    fn photo(&mut self) -> NewPhoto {
        let end = self.one(&["jpg", "png", "mp4", "mpo"]).unwrap();
        NewPhoto {
            serial: None,
            path: format!("{}.{end}", self.below(6)),
            raw: self.maybe(Self::raw),
            file_size: 1000 + self.below(3) as u64,
            modified: self.below(4) as i64,
            taken: self.maybe(|r| r.below(1000) as i64 * 1000),
            device: self.maybe(Self::name),
            location: self.maybe(|r| [r.below(90) as i32, r.below(180) as i32]),
            width: self.below(4) as u32 * 100,
            height: self.below(4) as u32 * 100,
            duration: self.below(2) as u32 * 500,
            shot: Default::default(),
            lens: self.maybe(Self::name),
            caption: self.maybe(Self::name),
        }
    }

    fn edit(&mut self) -> Edit {
        let mut edit = Edit::default();
        for _ in 0..self.below(4) {
            edit = edit.turned(self.below(2) == 0);
        }
        if self.below(2) == 0 {
            edit.crop[self.below(2)] = 9000;
            edit.light.contrast = self.below(50) as i8;
        }
        edit
    }

    fn face(&mut self) -> FoundFace {
        FoundFace {
            rect: std::array::from_fn(|i| 1000 * (i as u16 / 2 * 9 + self.below(9) as u16)),
            sure: self.below(101) as u8,
        }
    }
}

/// Without photos that are gone. Memory can keep their numbers, which are not used again.
fn fields(snapshot: &Snapshot) -> Fields {
    let there = |photo: &PhotoId| snapshot.photos.position(*photo).is_some();
    fn unions(all: &mut [Union], there: &dyn Fn(&PhotoId) -> bool) {
        for union in all {
            Arc::make_mut(&mut union.photos).retain(there);
            Arc::make_mut(&mut union.shared).retain(there);
            unions(&mut union.inner, there);
        }
    }
    let mut fields = (*snapshot.fields).clone();
    for value in &mut fields.values {
        Arc::make_mut(&mut value.photos).retain(there);
        let all: &mut Vec<Union> = Arc::make_mut(&mut value.unions);
        unions(all, &there);
    }
    fields
}

/// All but the number of the state.
fn same(memory: &Snapshot, disk: &Snapshot, what: &str) {
    assert_eq!(memory.folders, disk.folders, "folders after {what}");
    assert_eq!(memory.devices, disk.devices, "devices after {what}");
    assert_eq!(memory.lenses, disk.lenses, "lenses after {what}");
    let sides = [fields(memory), fields(disk)];
    assert_eq!(sides[0].fields, sides[1].fields, "fields after {what}");
    for (one, other) in sides[0].values.iter().zip(&sides[1].values) {
        assert_eq!(one, other, "a value after {what}");
    }
    assert_eq!(sides[0], sides[1], "values after {what}");
    assert_eq!(memory.clocks, disk.clocks, "clocks after {what}");
    assert_eq!(memory.imports, disk.imports, "imports after {what}");
    let (memory, disk) = (&*memory.photos, &*disk.photos);
    macro_rules! columns {
        ($($name:ident)*) => {
            $(assert_eq!(memory.$name, disk.$name, "{} after {what}", stringify!($name));)*
        };
    }
    columns!(id folder taken device location width height source_key content file_size);
    columns!(raw_size duration kinds name fingerprint picture condition missing import shot);
    columns!(lens edited facts pairs notes faces captions);
    assert_eq!(memory, disk, "photos after {what}");
}

fn run(seed: u64, steps: usize) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let mut catalog = Catalog::open(&path).unwrap();
    let mut random = Random(Rng(seed));
    let mut done: BTreeSet<&str> = BTreeSet::new();
    let mut before: Vec<Snapshot> = Vec::new();
    let mut gone: Vec<PhotoId> = Vec::new();
    for step in 0..steps {
        let now = catalog.snapshot();
        let r = &mut random;
        // Some that do not exist, or not any more.
        let mut photos: Vec<PhotoId> = now.photos.id.to_vec();
        photos.extend(r.one(&gone));
        let folders: Vec<FolderId> = now.folders.iter().map(|folder| folder.id).collect();
        let mut values: Vec<u32> = now.fields.values.iter().map(|value| value.id).collect();
        values.push(r.below(200) as u32);
        let faces: Vec<u32> = now.photos.faces.keys().copied().collect();
        let devices: Vec<u32> = now.devices.iter().map(|device| device.id).collect();
        let lenses: Vec<u32> = now.lenses.iter().map(|lens| lens.id).collect();
        let row = |photo: PhotoId| now.photos.position(photo);
        let folder = r.one(&folders);
        // Refusing a change is fine, if nothing of it happens.
        let (what, refused) = match r.below(30) {
            0 => {
                let path = format!("/{}", r.below(4));
                (
                    "add_folder",
                    catalog.add_folder(path.into()).wait().is_err(),
                )
            }
            1 if step % 3 == 0 => match folder {
                Some(folder) => (
                    "remove_folder",
                    catalog.remove_folder(folder).wait().is_err(),
                ),
                None => continue,
            },
            2 => match folder {
                Some(folder) => {
                    let to = format!("/moved {}", r.below(4));
                    let moved = catalog.move_folder(folder, to.into()).wait();
                    ("move_folder", moved.is_err())
                }
                None => continue,
            },
            3 => match folder {
                Some(folder) => {
                    let on = r.below(2) == 0;
                    let first = catalog.set_folder_enabled(folder, on).wait();
                    let second = catalog.set_folder_offline(folder, r.below(2) == 0).wait();
                    ("folder switches", first.is_err() || second.is_err())
                }
                None => continue,
            },
            4 => match folder {
                Some(folder) => {
                    let volume = r.maybe(|r| OnVolume {
                        id: r.name(),
                        path: "photos".into(),
                    });
                    let set = catalog.set_folder_volume(folder, volume).wait();
                    ("set_folder_volume", set.is_err())
                }
                None => continue,
            },
            5 => match (folder, r.one(&folders)) {
                (Some(inner), Some(outer)) if inner != outer => {
                    let below = ["", "inner/"][r.below(2)].to_owned();
                    let absorbed = catalog.absorb_folder(inner, outer, below).wait();
                    ("absorb_folder", absorbed.is_err())
                }
                _ => continue,
            },
            6..=9 => match folder {
                Some(folder) => {
                    let mut new: Vec<NewPhoto> = (0..r.below(4)).map(|_| r.photo()).collect();
                    new.sort_by(|a, b| a.path.cmp(&b.path));
                    new.dedup_by(|a, b| a.path == b.path);
                    let put = match r.maybe(|r| r.below(3) as i64) {
                        None => catalog.put_photos(folder, new),
                        Some(at) => {
                            let batch = Batch {
                                number: at as u64,
                                at: 1000 * at,
                                came: r.one(&[Came::Found, Came::Copied, Came::Moved]).unwrap(),
                            };
                            catalog.import_photos(folder, new, batch)
                        }
                    };
                    ("put_photos", put.wait().is_err())
                }
                None => continue,
            },
            10 => match folder {
                Some(folder) => {
                    let files = catalog.files(folder).unwrap();
                    let some = files.into_iter().filter(|_| r.below(2) == 0).collect();
                    let set = catalog.set_missing(folder, some, r.below(2) == 0).wait();
                    ("set_missing", set.is_err())
                }
                None => continue,
            },
            11 => {
                let known = catalog.same_size(1000 + r.below(3) as u64).unwrap();
                match (r.one(&known), folder) {
                    (Some(known), Some(folder)) => {
                        let link = Relink {
                            known,
                            folder,
                            path: format!("{}.jpg", r.below(8)),
                            raw: r.maybe(Random::raw),
                            modified: r.below(4) as i64,
                        };
                        ("relink", catalog.relink(vec![link]).wait().is_err())
                    }
                    _ => continue,
                }
            }
            12 => {
                let some = r.some(&photos).into_iter();
                let all = some.map(|photo| {
                    let key = row(photo).map_or(0, |row| now.photos.source_key[row]);
                    (photo, key, [r.below(3) as u8; 16])
                });
                let set = catalog.set_hashes(all.collect()).wait();
                ("set_hashes", set.is_err())
            }
            13 => {
                let some = r.some(&photos).into_iter();
                let prints = some.map(|photo| (photo, r.below(4) as u128)).collect();
                (
                    "set_fingerprints",
                    catalog.set_fingerprints(prints).wait().is_err(),
                )
            }
            14 => {
                let mut all: Vec<PhotoId> = now.photos.id.to_vec();
                all.retain(|_| r.below(2) == 0);
                let sets = all.chunks(2).map(<[_]>::to_vec).collect();
                ("set_pictures", catalog.set_pictures(sets).wait().is_err())
            }
            15 => {
                let some = r.some(&photos).into_iter().filter_map(|photo| {
                    let row = row(photo)?;
                    let kinds = [Condition::Good, Condition::Damaged];
                    Some(Found {
                        photo,
                        source_key: now.photos.source_key[row],
                        before: now.photos.condition[row],
                        condition: r.one(&kinds).unwrap(),
                    })
                });
                let set = catalog.set_conditions(some.collect()).wait();
                ("set_conditions", set.is_err())
            }
            16 => {
                let mut found = Vec::new();
                for photo in r.some(&photos) {
                    let Some(row) = row(photo) else { continue };
                    found.push(Located {
                        photo,
                        source_key: now.photos.source_key[row],
                        location: r.maybe(|r| [r.below(90) as i32, 5]),
                        size: r.maybe(|r| (300, 200 + r.below(2) as u32)),
                        shot: Default::default(),
                        lens: r.maybe(Random::name),
                        caption: r.maybe(Random::name),
                    });
                }
                ("set_located", catalog.set_located(found).wait().is_err())
            }
            17 | 18 => {
                let some = r.some(&photos).into_iter();
                let edits = some.map(|photo| (photo, r.edit())).collect();
                ("set_edits", catalog.set_edits(edits).wait().is_err())
            }
            19 => {
                let mut facts = Vec::new();
                for photo in r.some(&photos) {
                    let fact = Fact {
                        device: r.one(&devices).filter(|_| step % 2 == 0),
                        taken: r.maybe(|r| r.below(9) as i64 * 777),
                        lens: r.one(&lenses).filter(|_| step % 3 == 0),
                        place: r.maybe(|r| [r.below(9) as i32, 5]),
                    };
                    facts.push((photo, fact));
                }
                ("set_facts", catalog.set_facts(facts).wait().is_err())
            }
            20 => {
                let some = r.some(&photos).into_iter();
                let notes = some.map(|photo| (photo, r.maybe(|r| Arc::from(r.name()))));
                (
                    "set_notes",
                    catalog.set_notes(notes.collect()).wait().is_err(),
                )
            }
            21 => {
                let clocks = (0..r.below(3)).filter_map(|_| {
                    let device = r.one(&devices)?;
                    let shift = r.below(9) as i64 * 60 - 200;
                    Some(match r.below(2) {
                        0 => Clock::always(device, shift),
                        _ => Clock {
                            device,
                            first: 0,
                            last: 400_000,
                            shift,
                        },
                    })
                });
                let clocks: Vec<Clock> = clocks.collect();
                (
                    "set_clocks",
                    catalog.set_clocks(Arc::new(clocks)).wait().is_err(),
                )
            }
            22 => {
                let pairs = r.some(&photos);
                match pairs[..] {
                    [a, b, ..] if a != b => {
                        let same = r.maybe(|r| r.below(2) == 0);
                        ("tell_same", catalog.tell_same(a, b, same).wait().is_err())
                    }
                    _ => {
                        let mut all: Vec<PhotoId> = now.photos.id.to_vec();
                        all.retain(|_| r.below(2) == 0);
                        let pairs = all.windows(2).map(|p| (p[0], p[1], 40)).collect();
                        ("set_possible", catalog.set_possible(pairs).wait().is_err())
                    }
                }
            }
            23 => {
                let mut looked: Vec<memories_catalog::Looked> = Vec::new();
                for photo in r.some(&photos) {
                    if looked.iter().any(|(other, ..)| *other == photo) {
                        continue;
                    }
                    let key = row(photo).map_or(0, |row| now.photos.source_key[row]);
                    let faces = (0..r.below(3)).map(|_| r.face()).collect::<Vec<_>>();
                    looked.push((photo, key, faces));
                }
                ("set_faces", catalog.set_faces(looked).wait().is_err())
            }
            24 => {
                let told = r.some(&faces).into_iter().map(|face| {
                    let told = FaceTold {
                        person: r.one(&values).filter(|_| step % 2 == 0),
                        not: r.some(&values).into_iter().collect(),
                        ignored: r.below(3) == 0,
                    };
                    (face, told)
                });
                let told: BTreeMap<u32, FaceTold> = told.collect();
                let told = catalog.tell_faces(told.into_iter().collect()).wait();
                ("tell_faces", told.is_err())
            }
            25 if step % 5 == 0 => (
                "forget_faces",
                catalog.forget_faces(step % 2 == 0).wait().is_err(),
            ),
            26 | 27 => {
                let field = r.one(&["Person", "Group", "Rating", "Status"]).unwrap();
                let (photos, name) = (r.some(&photos), format!("V{}", r.below(5)));
                (
                    "assign",
                    catalog.assign(photos, field, &name).wait().is_err(),
                )
            }
            28 => {
                let value = r.one(&values).unwrap();
                match r.below(4) {
                    0 => {
                        let set = catalog.color_value(value, r.below(6) as u8).wait();
                        ("color_value", set.is_err())
                    }
                    1 => ("remove_value", catalog.remove_value(value).wait().is_err()),
                    2 => {
                        let steps = [Step::Separate(value), Step::Lead(value)];
                        let changed = catalog.change_merges(vec![steps[r.below(2)].clone()]);
                        ("change_merges", changed.wait().is_err())
                    }
                    _ => {
                        let name = format!("V{}", r.below(5));
                        let renamed = catalog.rename_value(value, &name, true).wait();
                        ("rename_value", renamed.is_err())
                    }
                }
            }
            29 => match r.one(&before) {
                Some(old) => {
                    let restored = catalog.restore_fields(old.fields.clone()).wait();
                    ("restore_fields", restored.is_err())
                }
                None => continue,
            },
            _ => continue,
        };
        done.insert(what);
        let after = catalog.snapshot();
        let text = format!("{what}, step {step} of seed {seed}, refused: {refused}");
        if refused {
            same(&after, &now, &text);
        }
        same(&after, &Catalog::open_again(&path), &text);
        let rows = after.photos.len();
        assert_eq!(after.photos.taken.len(), rows);
        assert!(
            after.photos.id.to_vec().is_sorted_by(|a, b| a < b),
            "{text}"
        );
        assert_eq!(after.fields.fault(), None, "{text}");
        let lost = now.photos.id.iter().copied();
        gone.extend(lost.filter(|photo| after.photos.position(*photo).is_none()));
        before.push(after);
        if step % 50 == 49 {
            drop(catalog);
            catalog = Catalog::open(&path).unwrap();
        }
    }
    assert!(done.len() > 25 || steps < 400, "only {done:?}");
}

/// What another program would find.
trait Again {
    fn open_again(path: &std::path::Path) -> Snapshot;
}

impl Again for Catalog {
    fn open_again(path: &std::path::Path) -> Snapshot {
        Self::open(path).unwrap().snapshot()
    }
}

#[test]
fn memory_and_disk_always_say_the_same() {
    let times = std::env::var("MEMORIES_CHAOS").ok();
    let times: u64 = times.and_then(|times| times.parse().ok()).unwrap_or(1);
    std::thread::scope(|scope| {
        for thread in 0..4 {
            scope.spawn(move || {
                for round in 0..2 * times {
                    run(1 + thread + 4 * round, 150);
                }
            });
        }
    });
}
