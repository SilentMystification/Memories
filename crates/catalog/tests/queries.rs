//! Each query of the catalog by itself, above all with what it must not find.

use memories_catalog::{
    By, Catalog, Clause, Error, Given, NewPhoto, RawFile, Relink, Thing, Unlocated,
};
use memories_core::{FolderId, PhotoId};
use std::path::{Path, PathBuf};

fn photo(path: &str) -> NewPhoto {
    NewPhoto {
        serial: None,
        path: path.into(),
        raw: None,
        file_size: 1000,
        modified: 5,
        taken: None,
        device: None,
        location: None,
        width: 600,
        height: 400,
        duration: 0,
        shot: Default::default(),
        lens: None,
        caption: None,
    }
}

fn raw(path: &str, file_size: u64) -> RawFile {
    RawFile {
        path: path.into(),
        file_size,
        modified: 7,
    }
}

fn with_raw(path: &str, raw_path: &str) -> NewPhoto {
    NewPhoto {
        serial: None,
        raw: Some(raw(raw_path, 30)),
        ..photo(path)
    }
}

struct Library {
    dir: tempfile::TempDir,
    catalog: Catalog,
}

impl Library {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(&dir.path().join("c.db")).unwrap();
        Self { dir, catalog }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join("c.db")
    }

    fn folder(&self, path: &str) -> FolderId {
        self.catalog.add_folder(path.into()).wait().unwrap()
    }

    fn put(&self, folder: FolderId, photos: Vec<NewPhoto>) -> Vec<PhotoId> {
        self.catalog.put_photos(folder, photos).wait().unwrap()
    }

    fn key(&self, photo: PhotoId) -> u64 {
        let photos = self.catalog.snapshot().photos;
        photos.source_key[photos.position(photo).unwrap()]
    }

    fn hash(&self, photo: PhotoId, hash: u8) {
        let hashes = vec![(photo, self.key(photo), [hash; 16])];
        self.catalog.set_hashes(hashes).wait().unwrap();
    }

    /// Marks one as missing, as a scan does.
    fn lose(&self, folder: FolderId, photo: PhotoId) {
        let mut files = self.catalog.files(folder).unwrap();
        files.retain(|file| file.id == photo);
        assert_eq!(files.len(), 1);
        self.catalog
            .set_missing(folder, files, true)
            .wait()
            .unwrap();
    }

    /// For what the program itself never does, and to look into the tables.
    fn sql(&self, sql: &str) {
        let db = rusqlite::Connection::open(self.path()).unwrap();
        db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
        db.execute_batch(sql).unwrap();
    }

    fn number(&self, sql: &str) -> i64 {
        let db = rusqlite::Connection::open(self.path()).unwrap();
        db.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// What is in memory is also on the disk.
    fn check_stored(&self) {
        let (now, stored) = (
            self.catalog.snapshot(),
            Catalog::open(&self.path()).unwrap().snapshot(),
        );
        assert_eq!(now.folders, stored.folders);
        assert_eq!(now.photos, stored.photos);
        assert_eq!(now.fields, stored.fields);
        assert_eq!(
            self.number("SELECT count(*) FROM pragma_foreign_key_check"),
            0
        );
    }
}

#[test]
fn files_and_paths() {
    let l = Library::new();
    let (a, b) = (l.folder("/a"), l.folder("/b"));
    let of_a = l.put(a, vec![with_raw("x/1.jpg", "x/1.nef"), photo("2.jpg")]);
    let of_b = l.put(b, vec![photo("2.jpg")]);
    let c = &l.catalog;
    let mut paths = c.paths().unwrap();
    paths.sort();
    let expected = [
        (of_a[0], "x/1.jpg".to_owned()),
        (of_a[1], "2.jpg".to_owned()),
        (of_b[0], "2.jpg".to_owned()),
    ];
    assert_eq!(paths, expected);
    assert_eq!(
        c.photo_path(of_b[0]).unwrap(),
        Path::new("/b").join("2.jpg")
    );
    assert!(matches!(c.photo_path(PhotoId(99)), Err(Error::NotFound)));
    let raw_path = Path::new("/a").join("x/1.nef");
    assert_eq!(c.raw_path(of_a[0]).unwrap(), Some(raw_path));
    assert_eq!(c.raw_path(of_a[1]).unwrap(), None);
    assert_eq!(c.raw_path(PhotoId(99)).unwrap(), None);
    assert!(c.has_raw(of_a[0]).unwrap() && !c.has_raw(of_a[1]).unwrap());

    let files = c.files(a).unwrap();
    assert_eq!(files.len(), 2);
    let first = files.iter().find(|f| f.id == of_a[0]).unwrap();
    assert_eq!((first.file_size, first.modified), (1000, 5));
    assert_eq!(first.raw, Some(raw("x/1.nef", 30)));
    assert_eq!(c.files(FolderId(99)).unwrap(), []);

    // Files that are missing are still known, but their RAW files are not looked for.
    assert_eq!(c.raw_files(a).unwrap(), [(of_a[0], raw("x/1.nef", 30))]);
    l.lose(a, of_a[0]);
    assert_eq!(c.raw_files(a).unwrap(), []);
    let missing = |f: &memories_catalog::FileRecord| f.missing;
    assert_eq!(c.files(a).unwrap().iter().filter(|f| missing(f)).count(), 1);
    assert!(!c.files(b).unwrap().iter().any(missing));
    l.check_stored();
}

#[test]
fn only_the_same_file_becomes_missing() {
    let l = Library::new();
    let (a, b) = (l.folder("/a"), l.folder("/b"));
    let ids = l.put(a, vec![photo("1"), photo("2")]);
    let files = l.catalog.files(a).unwrap();
    let set = |folder, files: Vec<_>, missing| {
        let done = l.catalog.set_missing(folder, files, missing).wait();
        done.unwrap();
        l.catalog.snapshot().photos.missing.to_vec()
    };
    assert_eq!(set(b, files.clone(), true), [false, false], "other folder");
    let mut renamed = files.clone();
    renamed.iter_mut().for_each(|f| f.path.push('x'));
    assert_eq!(set(a, renamed, true), [false, false], "other name");
    let first = files.iter().find(|f| f.id == ids[0]).unwrap().clone();
    assert_eq!(set(a, vec![first.clone()], true), [true, false]);
    l.check_stored();
    assert_eq!(set(a, vec![first], false), [false, false]);
    l.check_stored();
}

#[test]
fn files_of_the_same_size() {
    let l = Library::new();
    let (a, b) = (l.folder("/a"), l.folder("/b"));
    let ids = l.put(a, vec![photo("1"), photo("2"), photo("3")]);
    let other = NewPhoto {
        serial: None,
        file_size: 1001,
        ..photo("4")
    };
    let other = l.put(b, vec![photo("1"), other]);
    for id in [ids[0], ids[1], other[0], other[1]] {
        l.hash(id, id.0 as u8);
    }
    let same = |size| {
        let mut known = l.catalog.same_size(size).unwrap();
        known.sort_by_key(|k| k.id);
        known
            .iter()
            .map(|k| (k.id, k.folder, k.hash[0]))
            .collect::<Vec<_>>()
    };
    let entry = |id: PhotoId, folder| (id, folder, id.0 as u8);
    // The third has no hash yet.
    let all = [entry(ids[0], a), entry(ids[1], a), entry(other[0], b)];
    assert_eq!(same(1000), all);
    assert_eq!(same(1001), [entry(other[1], b)]);
    assert_eq!(same(1), []);
    // Those that are missing may have been moved, so they are what is looked for.
    l.lose(a, ids[0]);
    assert_eq!(same(1000), all);
}

#[test]
fn a_moved_file_has_to_be_the_same() {
    let l = Library::new();
    let (a, b) = (l.folder("/a"), l.folder("/b"));
    let ids = l.put(a, vec![photo("1"), photo("2")]);
    l.put(b, vec![photo("taken")]);
    l.hash(ids[0], 1);
    l.hash(ids[1], 2);
    let known = |id| {
        let all = l.catalog.same_size(1000).unwrap();
        all.into_iter().find(|k| k.id == id).unwrap()
    };
    let link = |known, path: &str| Relink {
        known,
        folder: b,
        path: path.into(),
        raw: Some(raw("new.nef", 40)),
        modified: 9,
    };
    let (first, second) = (known(ids[0]), known(ids[1]));
    let mut other_hash = first.clone();
    other_hash.hash = [2; 16];
    let mut other_path = first.clone();
    other_path.path = "3".into();
    let mut other_folder = first.clone();
    other_folder.folder = b;
    let wrong = [other_hash, other_path, other_folder].map(|k| link(k, "new"));
    let done = l.catalog.relink(wrong.to_vec()).wait().unwrap();
    assert_eq!(done, [false; 3]);
    // There is another photo already.
    let links = vec![link(first, "taken"), link(second, "new")];
    assert_eq!(l.catalog.relink(links).wait().unwrap(), [false, true]);
    let path = |id| l.catalog.photo_path(id).unwrap();
    assert_eq!(path(ids[0]), Path::new("/a").join("1"));
    assert_eq!(path(ids[1]), Path::new("/b").join("new"));
    assert_eq!(l.catalog.raw_path(ids[0]).unwrap(), None);
    let raw_path = Path::new("/b").join("new.nef");
    assert_eq!(l.catalog.raw_path(ids[1]).unwrap(), Some(raw_path));
    l.check_stored();
}

#[test]
fn raw_files_that_wait_for_a_hash() {
    let l = Library::new();
    let (a, b) = (l.folder("/a"), l.folder("/b"));
    let photos = ["1", "2", "3", "4"].map(|n| with_raw(n, &format!("{n}.nef")));
    let ids = l.put(a, photos.to_vec());
    l.put(a, vec![photo("without")]);
    let far = l.put(b, vec![with_raw("5", "5.nef")])[0];
    let waiting = |after: u64, limit| {
        let all = l.catalog.unhashed_raw_files(PhotoId(after), limit).unwrap();
        all.into_iter().map(|(id, ..)| id).collect::<Vec<_>>()
    };
    assert_eq!(waiting(0, 9), [ids[0], ids[1], ids[2], ids[3], far]);
    assert_eq!(waiting(0, 2), ids[..2]);
    assert_eq!(waiting(ids[1].0, 2), ids[2..]);
    assert_eq!(waiting(far.0, 2), []);
    let hashed = l.catalog.set_raw_hash(ids[1], raw("2.nef", 30), [2; 16]);
    hashed.wait().unwrap();
    l.lose(a, ids[2]);
    l.catalog.set_folder_offline(b, true).wait().unwrap();
    assert_eq!(waiting(0, 9), [ids[0], ids[3]]);
    l.catalog.set_folder_offline(b, false).wait().unwrap();
    assert_eq!(waiting(0, 9), [ids[0], ids[3], far]);

    // Of the same size: those with a hash that are there.
    for id in [ids[2], far] {
        let path = format!("{}.nef", if id == far { 5 } else { 3 });
        let hashed = l.catalog.set_raw_hash(id, raw(&path, 30), [id.0 as u8; 16]);
        hashed.wait().unwrap();
    }
    let mut same = l.catalog.same_raw_size(30).unwrap();
    same.sort_by_key(|k| k.id);
    let same: Vec<_> = same
        .iter()
        .map(|k| (k.id, k.folder, k.path.as_str()))
        .collect();
    assert_eq!(same, [(ids[1], a, "2.nef"), (far, b, "5.nef")]);
    assert_eq!(l.catalog.same_raw_size(31).unwrap(), []);
    // Another size or path is another file.
    for other in [raw("1.nef", 31), raw("x.nef", 30)] {
        l.catalog
            .set_raw_hash(ids[0], other, [1; 16])
            .wait()
            .unwrap();
    }
    assert!(waiting(0, 9).contains(&ids[0]));
}

#[test]
fn photos_whose_location_was_never_looked_for() {
    let l = Library::new();
    let (a, b) = (l.folder("/a"), l.folder("/b"));
    let ids = l.put(a, ["1", "2", "3", "4"].map(photo).to_vec());
    let far = l.put(b, vec![photo("5")])[0];
    let waiting = |after: u64, limit| {
        let all = l.catalog.unlocated(PhotoId(after), limit).unwrap();
        all.into_iter().map(|u| u.photo).collect::<Vec<_>>()
    };
    assert_eq!(waiting(0, 9), [], "new photos bring it with them");
    // As after the upgrade of an old library.
    l.sql("UPDATE photo SET located = 0");
    assert_eq!(waiting(0, 9), [ids[0], ids[1], ids[2], ids[3], far]);
    assert_eq!(waiting(0, 3), ids[..3]);
    assert_eq!(waiting(ids[0].0, 2), ids[1..3]);
    let first = l.catalog.unlocated(PhotoId(0), 1).unwrap();
    let expected = Unlocated {
        photo: ids[0],
        path: Path::new("/a").join("1"),
        source_key: l.key(ids[0]),
    };
    assert_eq!(first, [expected]);

    let at = [52_500_000, -13_400_000];
    let found = vec![
        (ids[0], l.key(ids[0]), Some(at)),
        (ids[1], l.key(ids[1]), None),
        // About an older version of the file.
        (ids[2], l.key(ids[2]) ^ 1, Some(at)),
        (PhotoId(99), 0, Some(at)),
    ];
    l.catalog.set_located(located(found)).wait().unwrap();
    assert_eq!(waiting(0, 9), [ids[2], ids[3], far]);
    let none = memories_catalog::NO_LOCATION;
    let known = l.catalog.snapshot().photos.location.to_vec();
    assert_eq!(known, [at, none, none, none, none]);
    l.lose(a, ids[2]);
    l.catalog.set_folder_offline(b, true).wait().unwrap();
    assert_eq!(waiting(0, 9), [ids[3]]);
    l.check_stored();
}

#[test]
fn a_folder_becomes_part_of_the_one_around_it() {
    let l = Library::new();
    let (inner, outer, other) = (l.folder("/p/in"), l.folder("/p"), l.folder("/o"));
    let known = l.put(outer, vec![photo("in/both.jpg"), photo("top.jpg")]);
    let ids = l.put(
        inner,
        vec![photo("both.jpg"), with_raw("x/1.jpg", "x/1.nef")],
    );
    let far = l.put(other, vec![with_raw("1.jpg", "1.nef")])[0];
    // The RAW file of a photo in another folder is in the inner one.
    let hashed = l.catalog.set_raw_hash(far, raw("1.nef", 30), [4; 16]);
    hashed.wait().unwrap();
    let moved = vec![(far, [4; 16], inner, raw("far.nef", 30))];
    assert_eq!(l.catalog.attach_raw(moved).wait().unwrap(), [true]);
    let rome = l.catalog.assign(ids.clone(), "Group", "Rome");
    let rome = rome.wait().unwrap();

    let done = l.catalog.absorb_folder(inner, outer, "in/".into());
    done.wait().unwrap();
    let path = |id| l.catalog.photo_path(id).unwrap();
    assert_eq!(path(ids[1]), Path::new("/p").join("in/x/1.jpg"));
    assert_eq!(path(known[0]), Path::new("/p").join("in/both.jpg"));
    // It was there twice, and the outer one stays.
    assert!(matches!(l.catalog.photo_path(ids[0]), Err(Error::NotFound)));
    let raw_path = |id| l.catalog.raw_path(id).unwrap().unwrap();
    assert_eq!(raw_path(ids[1]), Path::new("/p").join("in/x/1.nef"));
    assert_eq!(raw_path(far), Path::new("/p").join("in/far.nef"));
    let now = l.catalog.snapshot();
    assert_eq!(
        now.folders.iter().map(|f| f.id).collect::<Vec<_>>(),
        [outer, other]
    );
    assert_eq!(now.photos.id.to_vec(), [known[0], known[1], ids[1], far]);
    assert_eq!(now.photos.folder.to_vec(), [outer, outer, outer, other]);
    let stored = Catalog::open(&l.path()).unwrap().snapshot();
    assert_eq!((stored.folders, stored.photos), (now.folders, now.photos));
    assert_eq!(*stored.fields.value(rome).unwrap().photos, [ids[1]]);
}

#[test]
fn settings_and_places_are_replaced() {
    let l = Library::new();
    let c = &l.catalog;
    assert_eq!(c.setting("a").unwrap(), None);
    for (name, value) in [("a", "1"), ("A", "2"), ("a", "3"), ("b", "")] {
        c.save_setting(name.into(), value.into()).wait().unwrap();
    }
    let get = |name| c.setting(name).unwrap();
    assert_eq!(get("a").as_deref(), Some("3"));
    assert_eq!(get("A").as_deref(), Some("2"));
    assert_eq!(get("b").as_deref(), Some(""));
    c.save_places("day".into(), vec![1]).wait().unwrap();
    assert_eq!(c.places("day").unwrap(), [1]);
    assert_eq!(c.places("da").unwrap(), [0; 0]);
}

#[test]
fn slots_are_replaced_and_go_with_their_photo() {
    let l = Library::new();
    let (a, b) = (l.folder("/a"), l.folder("/b"));
    let ids = [l.put(a, vec![photo("1")])[0], l.put(b, vec![photo("1")])[0]];
    let save = |slots| l.catalog.save_slots("day".into(), slots).wait().unwrap();
    // Places are hashes, so they use all 64 bits.
    save(vec![(ids[0], u64::MAX, 1), (ids[1], 0, 2)]);
    save(vec![(ids[0], u64::MAX, 8)]);
    let mut slots = l.catalog.slots("day").unwrap();
    slots.sort_unstable();
    assert_eq!(slots, [(ids[0], u64::MAX, 8), (ids[1], 0, 2)]);
    l.catalog.remove_folder(a).wait().unwrap();
    assert_eq!(l.catalog.slots("day").unwrap(), [(ids[1], 0, 2)]);
}

#[test]
fn sources_are_remembered() {
    let l = Library::new();
    let c = &l.catalog;
    let id = c.add_source("/l.lrcat".into(), false).wait().unwrap();
    let other = c.add_source("/m.lrcat".into(), true).wait().unwrap();
    let roots = vec!["C:/Photos/".to_owned(), "/Volumes/a b".to_owned()];
    c.set_source_roots(id, roots.clone()).wait().unwrap();
    c.apply_source(id, vec![], vec![], "9".into())
        .wait()
        .unwrap();
    let source = |id| {
        let all = c.sources().unwrap();
        all.into_iter().find(|s| s.id == id).unwrap()
    };
    let known = source(id);
    assert_eq!((known.linked, known.stamp.as_str()), (false, "9"));
    assert_eq!(
        (known.roots, known.path),
        (roots.clone(), "/l.lrcat".into())
    );
    assert_eq!(
        (source(other).roots, source(other).stamp),
        (vec![], String::new())
    );
    // Again: it is read again, and remembers what it knew.
    assert_eq!(c.add_source("/l.lrcat".into(), true).wait().unwrap(), id);
    let known = source(id);
    assert_eq!((known.linked, known.stamp.as_str()), (true, ""));
    assert_eq!(known.roots, roots);
    c.set_source_roots(id, vec![]).wait().unwrap();
    assert!(source(id).roots.is_empty());
    let unknown = c.apply_source(99, vec![], vec![], "9".into()).wait();
    assert!(matches!(unknown, Err(Error::NotFound)));
}

/// Two programs say the same. Each takes away only what it has given itself.
#[test]
fn sources_do_not_mix() {
    let l = Library::new();
    let folder = l.folder("/p");
    let ids = l.put(folder, vec![photo("1"), photo("2")]);
    let c = &l.catalog;
    let one = c.add_source("/1".into(), true).wait().unwrap();
    let two = c.add_source("/2".into(), true).wait().unwrap();
    let dog = |photos: &[PhotoId]| {
        vec![Given {
            field: "Keyword".into(),
            value: "Dog".into(),
            photos: photos.to_vec(),
        }]
    };
    let apply = |id, given| {
        let done = c.apply_source(id, ids.clone(), given, "x".into());
        done.wait().unwrap()
    };
    assert_eq!(apply(one, dog(&ids[..1])), 1);
    assert_eq!(apply(two, dog(&ids[1..])), 1);
    let has = || {
        let fields = c.snapshot().fields;
        let dog = fields.values.iter().find(|v| v.name == "Dog").unwrap();
        dog.photos.to_vec()
    };
    assert_eq!(apply(two, vec![]), 1);
    assert_eq!(has(), ids[..1]);
    assert_eq!(apply(one, vec![]), 1);
    assert_eq!(has(), []);
    l.check_stored();
}

#[test]
fn values_are_found_by_name() {
    let l = Library::new();
    let assign = |field, name| l.catalog.assign(vec![], field, name).wait().unwrap();
    let rome = assign("Group", "Rome  2019");
    let person = assign("Person", "Rome 2019");
    let special = assign("Group", "Übung");
    let fields = l.catalog.snapshot().fields;
    let find = |field, name| fields.with_name(field, name).map(|v| v.id);
    let own = fields.value(person).unwrap().field;
    assert_eq!(find(1, " rome 2019 "), Some(rome));
    assert_eq!(find(own, "ROME 2019"), Some(person));
    assert_eq!(find(1, "Rome"), None);
    assert_eq!(find(1, "  "), None);
    // The same as the database does it: only for the letters from A to Z.
    assert_eq!(
        find(1, "ÜBUNG"),
        Some(special).filter(|s| *s == assign("Group", "ÜBUNG"))
    );
    assert_eq!(find(1, "ÜBung"), Some(special));
}

/// Names go into the database as they are, whatever is in them.
#[test]
fn odd_names_are_only_names() {
    let l = Library::new();
    let folder = l.folder("/it's; DROP TABLE photo;--");
    let names = [
        "a'b.jpg",
        "\"q\".jpg",
        "100%.jpg",
        "a_b.jpg",
        "axb.jpg",
        "; DROP TABLE photo;--",
        "NULL",
        "日本 🦀.jpg",
        "e\u{301}.jpg",
        "é.jpg",
        "A'B.JPG",
    ];
    let ids = l.put(folder, names.map(photo).to_vec());
    let mut all: Vec<String> = l
        .catalog
        .paths()
        .unwrap()
        .into_iter()
        .map(|p| p.1)
        .collect();
    let mut expected = names.map(str::to_owned).to_vec();
    all.sort();
    expected.sort();
    assert_eq!(all, expected);
    let values: Vec<u32> = names
        .iter()
        .zip(&ids)
        .map(|(name, id)| {
            let search = Thing::Search((*name).into());
            let value = l.catalog.assign(vec![*id], "Group", name).wait().unwrap();
            assert_eq!(l.catalog.tag(search, "Group", name).wait().unwrap(), value);
            value
        })
        .collect();
    let fields = l.catalog.snapshot().fields;
    for (i, value) in values.iter().enumerate() {
        // The last one has the name of the first, but for the case.
        let same: Vec<PhotoId> = (0..ids.len())
            .filter(|j| names[*j].eq_ignore_ascii_case(names[i]))
            .map(|j| ids[j])
            .collect();
        assert_eq!(*fields.value(*value).unwrap().photos, same, "{}", names[i]);
    }
    l.check_stored();
}

fn clause(name: &str, key: i64) -> Clause {
    let field = name.strip_prefix("field:").map(|id| id.parse().unwrap());
    Clause {
        by: field.map_or_else(|| By::Other(name.into()), By::Field),
        key,
    }
}

#[test]
fn the_graph_holds_each_thing_once() {
    let l = Library::new();
    let c = &l.catalog;
    let count = |table: &str| l.number(&format!("SELECT count(*) FROM {table}"));
    let others = || l.number("SELECT count(*) FROM thing WHERE kind != 1");
    let rome = c.assign(vec![], "Group", "Rome").wait().unwrap();
    let of_rome = Thing::Group(vec![clause("field:1", rome.into()), clause("day", 5)]);
    let turned = Thing::Group(vec![clause("day", 5), clause("field:1", rome.into())]);
    let search = Thing::Search("rome".into());
    let capital = Thing::Search("Rome".into());
    let tag = |thing: &Thing, word| c.tag(thing.clone(), "Keyword", word).wait().unwrap();
    let sun = tag(&of_rome, "Sun");
    let sea = tag(&of_rome, "Sea");
    assert_eq!((others(), count("link"), count("condition")), (1, 2, 2));
    tag(&turned, "Sun");
    tag(&search, "Sun");
    tag(&capital, "Sun");
    assert_eq!((others(), count("link"), count("condition")), (4, 5, 4));
    let things = c.snapshot().fields.value(sun).unwrap().things.to_vec();
    let mut expected = vec![of_rome.clone(), turned.clone(), search, capital.clone()];
    expected.sort();
    assert_eq!(things, expected);
    l.check_stored();

    // One that is still linked stays, and one without links goes.
    c.untag(of_rome.clone(), sun).wait().unwrap();
    assert_eq!((others(), count("link")), (4, 4));
    c.untag(of_rome.clone(), sun).wait().unwrap();
    c.untag(capital, sun).wait().unwrap();
    assert_eq!((others(), count("link")), (3, 3));
    // Whatever is about a value goes with it, with all of its conditions.
    c.remove_value(rome).wait().unwrap();
    assert_eq!((others(), count("link"), count("condition")), (1, 1, 0));
    assert_eq!(c.snapshot().fields.value(sea).unwrap().things.len(), 0);
    l.check_stored();
    c.remove_value(sun).wait().unwrap();
    assert_eq!((others(), count("link")), (0, 0), "nothing has it any more");
}

/// A group of a value that was deleted a moment ago.
#[test]
fn what_is_gone_gets_no_keyword() {
    let l = Library::new();
    let c = &l.catalog;
    let rome = c.assign(vec![], "Group", "Rome").wait().unwrap();
    c.remove_value(rome).wait().unwrap();
    let before = c.snapshot().fields;
    let of_rome = Thing::Group(vec![clause("field:1", rome.into())]);
    assert!(c.tag(of_rome, "Weather", "Sun").wait().is_err());
    // Not in the state that later commands publish either.
    c.save_setting("a".into(), "b".into()).wait().unwrap();
    assert_eq!(c.snapshot().fields, before);
    l.check_stored();
}

#[test]
fn two_values_can_change_their_names_back() {
    let l = Library::new();
    let c = &l.catalog;
    let assign = |name| c.assign(vec![], "Group", name).wait().unwrap();
    let rename = |id, name| c.rename_value(id, name, false).wait().unwrap();
    let (a, b) = (assign("Rome"), assign("Italy"));
    let before = c.snapshot().fields;
    rename(a, "x");
    rename(b, "Rome");
    rename(a, "Italy");
    let after = c.snapshot().fields;
    for state in [&before, &after, &before] {
        c.restore_fields(state.clone()).wait().unwrap();
        assert_eq!(c.snapshot().fields, *state);
        l.check_stored();
    }
}

fn located(all: Vec<(PhotoId, u64, Option<[i32; 2]>)>) -> Vec<memories_catalog::Located> {
    let one = |(photo, source_key, location)| memories_catalog::Located {
        photo,
        source_key,
        location,
        size: None,
        shot: Default::default(),
        lens: None,
        caption: None,
    };
    all.into_iter().map(one).collect()
}
