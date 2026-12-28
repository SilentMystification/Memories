use memories_catalog::{
    directory_key, fields, By, Catalog, Clause, Clock, Condition, Error, Found, Given, Kind,
    NewPhoto, OnVolume, Pair, RawFile, Relink, Step, Thing, DIRECTORY, NO_DATE, NO_DEVICE,
    NO_LOCATION,
};
use memories_core::{FolderId, PhotoId};
use memories_testkit::catalog::synthetic_catalog;
use std::sync::Arc;
use std::time::Instant;

fn photo(path: &str) -> NewPhoto {
    NewPhoto {
        serial: None,
        path: path.into(),
        raw: None,
        file_size: 1000,
        modified: 5,
        taken: Some(1_700_000_000),
        device: Some("Camera One".into()),
        location: Some([52_500_000, -13_400_000]),
        width: 6000,
        height: 4000,
        duration: 0,
        shot: Default::default(),
        lens: None,
        caption: None,
    }
}

#[test]
fn survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/photos".into()).wait().unwrap();
    assert_eq!(catalog.add_folder("/photos".into()).wait().unwrap(), folder);
    let mut plain = photo("sub/b.jpg");
    (plain.taken, plain.device) = (None, None);
    plain.duration = 12_500;
    let ids = catalog
        .put_photos(folder, vec![photo("a.jpg"), plain])
        .wait()
        .unwrap();
    catalog.save_setting("theme".into(), "ember".into());
    let before = catalog.snapshot();
    assert_eq!(before.photos.id, ids);
    assert_eq!(before.photos.taken, [1_700_000_000, NO_DATE]);
    assert_eq!(before.photos.device[1], NO_DEVICE);
    assert_eq!(before.photos.duration, [0, 12_500]);
    assert_eq!(
        before.device_name(before.photos.device[0]),
        Some("Camera One")
    );
    drop(catalog);

    let catalog = Catalog::open(&path).unwrap();
    let after = catalog.snapshot();
    assert_eq!(after.photos, before.photos);
    assert_eq!(after.folders, before.folders);
    assert_eq!(after.devices, before.devices);
    assert_eq!(catalog.setting("theme").unwrap().as_deref(), Some("ember"));
    let file = catalog.photo_path(ids[1]).unwrap();
    assert_eq!(file, std::path::Path::new("/photos").join("sub/b.jpg"));
}

#[test]
fn updating_a_file_keeps_its_id() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(&dir.path().join("c.db")).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let ids = catalog.put_photos(folder, vec![photo("a"), photo("b")]);
    let ids = ids.wait().unwrap();
    let files = catalog.files(folder).unwrap();
    let gone = vec![files[0].clone()];
    catalog.set_missing(folder, gone, true).wait().unwrap();
    let old = catalog.snapshot();
    assert_eq!(old.shown(), [1]);
    let mut changed = photo("a");
    changed.modified = 6;
    let again = catalog.put_photos(folder, vec![changed]).wait().unwrap();
    assert_eq!(again, [ids[0]]);
    let new = catalog.snapshot();
    assert_eq!(new.shown(), [0, 1]);
    assert_ne!(new.photos.source_key[0], old.photos.source_key[0]);
    assert!(new.version > old.version);
    assert_eq!(catalog.files(folder).unwrap()[0].modified, 6);
}

#[test]
fn the_photo_shown_instead_gets_the_position() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(&dir.path().join("c.db")).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let ids = catalog.put_photos(folder, vec![photo("a"), photo("b")]);
    let ids = ids.wait().unwrap();
    let (a, b) = (ids[0], ids[1]);
    let slots = vec![(a, 7, 1), (a, 8, 2), (b, 7, 5)];
    catalog.save_slots("x".into(), slots).wait().unwrap();
    // The last one does not exist.
    let pairs = vec![(a, b), (b, PhotoId(99))];
    catalog.hand_over(pairs).wait().unwrap();
    assert_eq!(catalog.slots("x").unwrap(), [(b, 7, 1), (b, 8, 2)]);
}

#[test]
fn folders_can_be_disabled_offline_or_removed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let a = catalog.add_folder("/a".into()).wait().unwrap();
    let b = catalog.add_folder("/b".into()).wait().unwrap();
    catalog.put_photos(a, vec![photo("1")]).wait().unwrap();
    let id = catalog.put_photos(b, vec![photo("1")]).wait().unwrap()[0];
    catalog.set_folder_enabled(a, false).wait().unwrap();
    catalog.set_folder_offline(b, true).wait().unwrap();
    assert_eq!(
        catalog.snapshot().shown(),
        [1],
        "offline photos stay visible"
    );
    drop(catalog);

    let catalog = Catalog::open(&path).unwrap();
    let folders = catalog.snapshot().folders;
    assert_eq!((folders[0].enabled, folders[0].offline), (false, false));
    assert_eq!((folders[1].enabled, folders[1].offline), (true, true));
    catalog
        .save_slots("x".into(), vec![(id, 0, 3)])
        .wait()
        .unwrap();
    catalog.remove_folder(b).wait().unwrap();
    assert_eq!(catalog.snapshot().photos.len(), 1);
    assert_eq!(catalog.slots("x").unwrap(), []);
    // IDs are not reused, or old thumbnails would appear on new photos.
    let next = catalog.put_photos(a, vec![photo("2")]).wait().unwrap()[0];
    assert!(next > id);
}

#[test]
fn folders_follow_their_disks() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("c.db");
    let catalog = Catalog::open(&file).unwrap();
    let add = |path: &str| catalog.add_folder(path.into()).wait().unwrap();
    let (a, b, c) = (add("/e/x"), add("/f/x"), add("/g/x"));
    let on = |id: &str| {
        Some(OnVolume {
            id: id.into(),
            path: "x".into(),
        })
    };
    let set = |folder, id| catalog.set_folder_volume(folder, on(id)).wait().unwrap();
    let follow = |folder, path: &str| catalog.follow_volume(folder, path.into()).wait().unwrap();
    let paths = || {
        let folders = catalog.snapshot().folders;
        let paths = folders.iter().map(|f| f.path.to_str().unwrap().to_owned());
        paths.collect::<Vec<_>>()
    };
    set(a, "one");
    set(b, "two");
    // Two disks have swapped their letters.
    assert!(follow(a, "/f/x"));
    assert_eq!(paths(), ["/f/x", "/e/x", "/g/x"]);
    assert!(follow(b, "/h/x"));
    // Nothing is known about the disk of the folder that is there.
    assert!(!follow(a, "/g/x"));
    // The same folder was added a second time.
    set(c, "one");
    assert!(!follow(a, "/g/x"));
    assert!(!follow(a, "/f/x"), "it is there already");
    assert_eq!(paths(), ["/f/x", "/h/x", "/g/x"]);
    // The user knows better.
    catalog.move_folder(c, "/k".into()).wait().unwrap();
    let before = catalog.snapshot().folders;
    assert_eq!((&before[0].volume, &before[2].volume), (&on("one"), &None));
    drop(catalog);
    assert_eq!(Catalog::open(&file).unwrap().snapshot().folders, before);
}

#[test]
fn a_failed_command_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(&dir.path().join("c.db")).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let bad = catalog.put_photos(FolderId(99), vec![photo("x")]);
    let good = catalog.put_photos(folder, vec![photo("y")]);
    assert!(matches!(bad.wait(), Err(Error::Database(_))));
    let good = good.wait().unwrap();
    assert_eq!(catalog.snapshot().photos.id, good);
    assert_eq!(catalog.files(folder).unwrap().len(), 1);
    assert!(matches!(
        catalog.set_folder_enabled(FolderId(99), true).wait(),
        Err(Error::NotFound)
    ));
    assert!(matches!(
        catalog.photo_path(PhotoId(99)),
        Err(Error::NotFound)
    ));
}

#[test]
fn moved_files_keep_their_photo() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let a = catalog.add_folder("/a".into()).wait().unwrap();
    let b = catalog.add_folder("/b".into()).wait().unwrap();
    let ids = catalog.put_photos(a, vec![photo("1"), photo("2")]);
    let ids = ids.wait().unwrap();
    assert_eq!(catalog.same_size(1000).unwrap(), [], "no hash yet");
    let key = catalog.snapshot().photos.source_key[0];
    let hashes = vec![(ids[0], key, [7; 16]), (ids[1], key + 1, [8; 16])];
    catalog.set_hashes(hashes).wait().unwrap();
    // The second hash belongs to another version of the file.
    let known = catalog.same_size(1000).unwrap();
    assert_eq!(known.len(), 1);
    let stale = catalog.files(a).unwrap();

    let link = |path: &str| Relink {
        known: known[0].clone(),
        folder: b,
        path: path.into(),
        raw: None,
        modified: 99,
    };
    // Two copies were found. Only one can be the moved photo.
    let done = catalog.relink(vec![link("x/new"), link("y/new")]).wait();
    assert_eq!(done.unwrap(), [true, false]);
    // A scan that started before the move does not hide the photo again.
    catalog.set_missing(a, stale, true).wait().unwrap();
    let after = catalog.snapshot().photos;
    assert_eq!((after.folder[0], after.missing[0]), (b, false));
    assert_eq!(after.source_key[0], key, "thumbnails stay valid");
    assert!(after.missing[1]);
    drop(catalog);
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.snapshot().photos, after);

    // Changed contents need a new hash.
    catalog.put_photos(b, vec![photo("x/new")]).wait().unwrap();
    assert_eq!(catalog.same_size(1000).unwrap(), []);
}

#[test]
fn slots_are_kept_per_layout() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(&dir.path().join("c.db")).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let ids = catalog.put_photos(folder, vec![photo("a"), photo("b")]);
    let ids = ids.wait().unwrap();
    catalog.save_slots(
        "day".into(),
        vec![
            (ids[1], 0, 4),
            (ids[0], 0, 2),
            (ids[0], 7, 5),
            (PhotoId(99), 0, 1),
        ],
    );
    catalog
        .save_slots("device".into(), vec![(ids[0], 0, 9)])
        .wait()
        .unwrap();
    let mut day = catalog.slots("day").unwrap();
    day.sort_unstable();
    assert_eq!(day, [(ids[0], 0, 2), (ids[0], 7, 5), (ids[1], 0, 4)]);
    assert_eq!(catalog.slots("device").unwrap(), [(ids[0], 0, 9)]);
    assert!(catalog.places("day").unwrap().is_empty());
    for data in [vec![1, 2], vec![3]] {
        let saved = catalog.save_places("day".into(), data.clone());
        saved.wait().unwrap();
        assert_eq!(catalog.places("day").unwrap(), data);
    }
}

#[test]
fn raw_files_can_move_to_another_folder() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(&dir.path().join("c.db")).unwrap();
    let a = catalog.add_folder("/a".into()).wait().unwrap();
    let b = catalog.add_folder("/b".into()).wait().unwrap();
    let raw = |path: &str, modified| RawFile {
        path: path.into(),
        file_size: 30_000,
        modified,
    };
    let mut both = photo("1.jpg");
    both.raw = Some(raw("1.nef", 3));
    let id = catalog.put_photos(a, vec![both.clone()]).wait().unwrap()[0];
    let waiting = catalog.unhashed_raw_files(PhotoId(0), 9).unwrap();
    let expected = std::path::Path::new("/a").join("1.nef");
    assert_eq!(waiting, [(id, expected, raw("1.nef", 3))]);
    // The hash of an older version of the file is not taken.
    catalog
        .set_raw_hash(id, raw("1.nef", 2), [1; 16])
        .wait()
        .unwrap();
    assert_eq!(catalog.same_raw_size(30_000).unwrap(), []);
    catalog
        .set_raw_hash(id, raw("1.nef", 3), [9; 16])
        .wait()
        .unwrap();
    assert_eq!(catalog.unhashed_raw_files(PhotoId(0), 9).unwrap(), []);
    assert_eq!(catalog.same_raw_size(30_000).unwrap()[0].id, id);

    let moved = |hash| vec![(id, hash, b, raw("raw/1.nef", 4))];
    assert_eq!(catalog.attach_raw(moved([8; 16])).wait().unwrap(), [false]);
    assert_eq!(catalog.attach_raw(moved([9; 16])).wait().unwrap(), [true]);
    assert_eq!(catalog.raw_files(a).unwrap(), []);
    assert_eq!(catalog.raw_files(b).unwrap(), [(id, raw("raw/1.nef", 4))]);
    // A scan of the photo's own folder finds no RAW file there, and forgets
    // nothing because of that.
    both.raw = None;
    catalog.put_photos(a, vec![both]).wait().unwrap();
    assert_eq!(catalog.raw_files(b).unwrap().len(), 1);
    assert!(catalog.has_raw(id).unwrap());
    assert_eq!(catalog.files(a).unwrap()[0].raw, None);
    // Its size counts for the size of the library, also after a restart. So do the types.
    let names = |catalog: &Catalog| catalog.snapshot().photos.kinds[0].map(|kind| kind.name());
    assert_eq!(names(&catalog), [Some("JPG"), Some("NEF")]);
    assert_eq!(catalog.snapshot().photos.raw_size[0], 30_000);
    drop(catalog);
    let catalog = Catalog::open(&dir.path().join("c.db")).unwrap();
    assert_eq!(catalog.snapshot().photos.raw_size[0], 30_000);
    assert_eq!(names(&catalog), [Some("JPG"), Some("NEF")]);
    let kinds = ["a.JPEG", "b.hif", "c.Mpo", "d.txt", "e"].map(|path| Kind::of(path).name());
    assert_eq!(kinds, [Some("JPG"), Some("HEIC"), Some("MPO"), None, None]);
}

#[test]
fn remembers_copies() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let ids = catalog.put_photos(folder, ["a", "b", "c", "d"].map(photo).to_vec());
    let ids = ids.wait().unwrap();
    let print = u128::MAX - 5;
    catalog
        .set_fingerprints(vec![(ids[1], print)])
        .wait()
        .unwrap();
    let first = vec![vec![ids[0], ids[2]]];
    assert!(catalog.set_pictures(first.clone()).wait().unwrap());
    assert!(!catalog.set_pictures(first).wait().unwrap(), "nothing new");
    // A new search replaces the sets of the last one.
    let second = vec![vec![ids[1], ids[2], ids[3]]];
    assert!(catalog.set_pictures(second).wait().unwrap());
    let photos = catalog.snapshot().photos;
    assert_eq!(photos.picture, [0, ids[1].0, ids[1].0, ids[1].0]);
    drop(catalog);
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.snapshot().photos, photos);
    assert_eq!(photos.fingerprint, [0, print, 0, 0]);
    // A file with new contents has to be compared again. Until they are known,
    // or if they cannot be read, it is still the same picture.
    let mut changed = photo("b");
    changed.modified = 77;
    catalog.put_photos(folder, vec![changed]).wait().unwrap();
    let photos = catalog.snapshot().photos;
    assert_eq!((photos.content[1], photos.picture[1]), (0, ids[1].0));
    let hashes = vec![(ids[1], photos.source_key[1], [7; 16])];
    catalog.set_hashes(hashes).wait().unwrap();
    let photos = catalog.snapshot().photos;
    assert_eq!(photos.picture[1], 0);
    drop(catalog);
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.snapshot().photos, photos);
}

#[test]
fn remembers_damage_until_the_file_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let ids = catalog.put_photos(folder, vec![photo("a"), photo("b")]);
    let ids = ids.wait().unwrap();
    let key = catalog.snapshot().photos.source_key[0];
    let found = |photo, source_key, condition| Found {
        photo,
        source_key,
        before: Condition::Unknown,
        condition,
    };
    let conditions = vec![
        found(ids[0], key, Condition::Damaged),
        found(ids[1], key ^ 1, Condition::Unreadable),
    ];
    catalog.set_conditions(conditions).wait().unwrap();
    // A look that began earlier and took longer does not count any more.
    let late = vec![found(ids[0], key, Condition::Good)];
    catalog.set_conditions(late).wait().unwrap();
    drop(catalog);
    let catalog = Catalog::open(&path).unwrap();
    let known = catalog.snapshot().photos.condition.clone();
    // The second one was about an older version of the file.
    assert_eq!(known, [Condition::Damaged, Condition::Unknown]);
    let mut changed = photo("a");
    changed.modified = 77;
    catalog.put_photos(folder, vec![changed]).wait().unwrap();
    assert_eq!(catalog.snapshot().photos.condition[0], Condition::Unknown);
}

#[test]
fn photos_get_values_in_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let ids = catalog.put_photos(folder, ["a", "b", "c"].map(photo).to_vec());
    let ids = ids.wait().unwrap();
    let assign = |photos: &[PhotoId], field: &str, value: &str| {
        let reply = catalog.assign(photos.to_vec(), field, value);
        reply.wait().unwrap()
    };
    let photos_of = |value: u32| {
        let fields = catalog.snapshot().fields;
        fields.value(value).map(|v| v.photos.to_vec())
    };
    let rome = assign(&[ids[1], ids[0], ids[1]], "Group", " Rome ");
    assert_eq!(
        assign(&[ids[2]], "group", "ROME"),
        rome,
        "case does not matter"
    );
    assert_eq!(photos_of(rome).unwrap(), ids);
    // Several groups at a time, but one rating.
    let trips = assign(&[ids[0]], "Group", "Trips");
    let three = assign(&ids, "Rating", "★★★");
    let five = assign(&[ids[1]], "Rating", "★★★★★");
    assert_eq!(photos_of(three).unwrap(), [ids[0], ids[2]]);
    assert_eq!(photos_of(five).unwrap(), [ids[1]]);
    catalog.clear(vec![ids[0]], fields::RATING).wait().unwrap();
    assert_eq!(photos_of(three).unwrap(), [ids[2]]);
    // A field of the user exists as long as it has values.
    let anna = assign(&[ids[0]], "Person", "Anna");
    let person = catalog.snapshot().fields.value(anna).unwrap().field;
    let empty = catalog.assign(vec![ids[0]], "Person", "  ").wait();
    assert!(matches!(empty, Err(Error::NotFound)));

    catalog.unassign(vec![ids[2]], rome).wait().unwrap();
    assert_eq!(photos_of(rome).unwrap(), [ids[0], ids[1]]);
    let known = catalog.snapshot().fields;
    drop(catalog);
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.snapshot().fields, known);

    catalog.rename_value(rome, "Italy", true).wait().unwrap();
    assert_eq!(catalog.snapshot().fields.value(rome).unwrap().name, "Italy");
    // Two with the same name become one.
    catalog.rename_value(trips, "italy", true).wait().unwrap();
    let fields = catalog.snapshot().fields;
    assert_eq!(fields.value(trips), None);
    assert_eq!(*fields.value(rome).unwrap().photos, [ids[0], ids[1]]);
    catalog.remove_value(anna).wait().unwrap();
    assert_eq!(catalog.snapshot().fields.field(person), None);
    catalog.remove_value(rome).wait().unwrap();
    let left = catalog.snapshot();
    assert!(left.fields.field(fields::GROUP).is_some());
    assert_eq!(left.photos.len(), 3);
    drop(catalog);
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.snapshot().fields, left.fields);
}

#[test]
fn upgrades_the_first_format() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    catalog.put_photos(folder, vec![photo("a")]).wait().unwrap();
    let before = catalog.snapshot();
    let photo = before.photos.id[0];
    let empty = before.fields.clone();
    drop(catalog);
    let db = rusqlite::Connection::open(&path).unwrap();
    db.pragma_update(None, "foreign_keys", false).unwrap();
    db.execute_batch(memories_testkit::old::TO_FORMAT_12)
        .unwrap();
    db.execute_batch(
        "ALTER TABLE folder DROP COLUMN only;
         ALTER TABLE folder DROP COLUMN volume;
         ALTER TABLE folder DROP COLUMN volume_path;
         ALTER TABLE photo DROP COLUMN latitude;
         ALTER TABLE photo DROP COLUMN longitude;
         ALTER TABLE photo DROP COLUMN located;
         DROP TABLE given_photo;
         DROP TABLE given;
         DROP TABLE source;
         DROP TABLE tagged;
         DROP TABLE place;
         DROP TABLE member;
         DROP TABLE value;
         DROP TABLE field;
         DROP TABLE slot;
         CREATE TABLE slot (
             layout TEXT NOT NULL,
             photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
             slot INTEGER NOT NULL,
             PRIMARY KEY (layout, photo)
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX slot_photo ON slot(photo);
         INSERT INTO slot VALUES ('day', 1, 12);
         DROP INDEX photo_size;
         DROP INDEX photo_raw;
         ALTER TABLE photo DROP COLUMN raw_folder;
         ALTER TABLE photo DROP COLUMN raw_size;
         ALTER TABLE photo DROP COLUMN raw_modified;
         ALTER TABLE photo DROP COLUMN raw_hash;
         ALTER TABLE photo DROP COLUMN fingerprint;
         ALTER TABLE photo DROP COLUMN picture;
         ALTER TABLE photo DROP COLUMN condition;
         ALTER TABLE photo DROP COLUMN hash;
         ALTER TABLE photo DROP COLUMN source_key;
         PRAGMA user_version = 1;",
    )
    .unwrap();
    drop(db);
    for _ in 0..2 {
        let catalog = Catalog::open(&path).unwrap();
        // Where it was taken is read again from the file.
        let mut expected = memories_catalog::Columns::clone(&before.photos);
        expected.location = [NO_LOCATION].into_iter().collect();
        assert_eq!(*catalog.snapshot().photos, expected);
        assert_eq!(catalog.unlocated(PhotoId(0), 9).unwrap().len(), 1);
        assert_eq!(catalog.snapshot().fields, empty);
        assert_eq!(catalog.snapshot().folders, before.folders);
        assert_eq!(catalog.slots("day").unwrap(), [(photo, 0, 12)]);
    }
}

/// A library of the version before, with values of the user, one of which has the name
/// of the new field.
#[test]
fn upgrades_a_library_without_locations_and_keywords() {
    for own in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.db");
        let catalog = Catalog::open(&path).unwrap();
        let folder = catalog.add_folder("/p".into()).wait().unwrap();
        let photos = vec![photo("a"), photo("b"), photo("c")];
        let ids = catalog.put_photos(folder, photos).wait().unwrap();
        let field = if own { "KEYWORD" } else { "Person" };
        catalog
            .assign(ids[..1].to_vec(), "Group", "Rome")
            .wait()
            .unwrap();
        catalog
            .save_slots("day".into(), vec![(ids[1], 0, 7)])
            .wait()
            .unwrap();
        drop(catalog);
        let db = rusqlite::Connection::open(&path).unwrap();
        db.pragma_update(None, "foreign_keys", false).unwrap();
        db.execute_batch(memories_testkit::old::TO_FORMAT_12)
            .unwrap();
        db.pragma_update(None, "foreign_keys", true).unwrap();
        db.execute_batch(
            "ALTER TABLE photo DROP COLUMN latitude;
             ALTER TABLE photo DROP COLUMN longitude;
             ALTER TABLE photo DROP COLUMN located;
             DROP TABLE given_photo;
         DROP TABLE given;
         DROP TABLE source;
         DROP TABLE tagged;
             DELETE FROM field WHERE name = 'Keyword';
             PRAGMA user_version = 9;",
        )
        .unwrap();
        db.execute("INSERT INTO field (name) VALUES (?1)", [field])
            .unwrap();
        db.execute(
            "INSERT INTO value (field, name) SELECT id, 'Anna' FROM field WHERE name = ?1",
            [field],
        )
        .unwrap();
        drop(db);

        let catalog = Catalog::open(&path).unwrap();
        let snapshot = catalog.snapshot();
        let names = |snapshot: &memories_catalog::Snapshot| -> Vec<String> {
            let values = snapshot.fields.values.iter();
            let fixed = [snapshot.fields.flags(), snapshot.fields.status()];
            let own = values.filter(|v| v.id > 10 && !fixed.contains(&Some(v.field)));
            own.map(|value| value.name.clone()).collect()
        };
        assert_eq!(names(&snapshot), ["Rome", "Anna"]);
        let rome = snapshot.fields.values.iter().find(|v| v.name == "Rome");
        assert_eq!(*rome.unwrap().photos, ids[..1]);
        let flags = snapshot.fields.values_of(snapshot.fields.flags().unwrap());
        assert_eq!(flags.len(), 2);
        let keywords = snapshot.fields.keywords().unwrap();
        assert_eq!(snapshot.fields.values_of(keywords).len(), own as usize);
        assert_eq!(catalog.slots("day").unwrap(), [(ids[1], 0, 7)]);

        // The files are looked at once, in small parts.
        assert_eq!(snapshot.photos.location, [NO_LOCATION; 3]);
        let first = catalog.unlocated(PhotoId(0), 2).unwrap();
        assert_eq!(first[1].path, std::path::Path::new("/p").join("b"));
        assert_eq!(catalog.unlocated(first[1].photo, 2).unwrap().len(), 1);
        let at = Some([1, 2]);
        let found = vec![
            (ids[0], first[0].source_key, at),
            (ids[1], first[1].source_key, None),
            // This one has changed meanwhile.
            (ids[2], 5, at),
        ];
        catalog.set_located(located(found)).wait().unwrap();
        for _ in 0..2 {
            let now = catalog.snapshot().photos.location.clone();
            assert_eq!(now, [[1, 2], NO_LOCATION, NO_LOCATION]);
            let left = catalog.unlocated(PhotoId(0), 9).unwrap();
            assert_eq!(left.iter().map(|p| p.photo).collect::<Vec<_>>(), ids[2..]);
        }
        drop(catalog);
        let catalog = Catalog::open(&path).unwrap();
        assert_eq!(catalog.snapshot().photos.location[0], [1, 2]);
        assert_eq!(names(&catalog.snapshot()), ["Rome", "Anna"]);
    }
}

/// A group on the screen: conditions by the name of a criterion, or `field:` and a number.
fn group(clauses: &[(&str, i64)]) -> Thing {
    let clause = |&(name, key): &(&str, i64)| Clause {
        by: match name.strip_prefix("field:") {
            Some(id) => By::Field(id.parse().unwrap()),
            None => By::Other(name.into()),
        },
        key,
    };
    Thing::Group(clauses.iter().map(clause).collect())
}

#[test]
fn anything_can_have_a_keyword() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let field = catalog.snapshot().fields.keywords().unwrap();
    let (day, device) = (|key| group(&[("day", key)]), group(&[("device", 2)]));
    let tag = |thing: Thing, word: &str| {
        let tagged = catalog.tag(thing, fields::KEYWORD, word);
        tagged.wait().unwrap()
    };
    let beach = tag(day(5), "Beach");
    assert_eq!(tag(day(5), " beach "), beach, "the same again");
    assert_eq!(tag(device.clone(), "beach"), beach);
    let sea = tag(day(5), "Sea");
    tag(day(9), "Sea");
    let things = |catalog: &Catalog, value| {
        let snapshot = catalog.snapshot();
        let value = snapshot.fields.value(value);
        value.map(|value| value.things.to_vec())
    };
    assert_eq!(things(&catalog, beach).unwrap(), [day(5), device.clone()]);
    // Two become one, with all that they had.
    catalog.rename_value(sea, "BEACH", true).wait().unwrap();
    assert_eq!(things(&catalog, sea), None);
    let all = [day(5), day(9), device.clone()];
    assert_eq!(things(&catalog, beach).unwrap(), all);
    catalog.untag(day(9), beach).wait().unwrap();
    let left = catalog.snapshot().fields.clone();
    drop(catalog);
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.snapshot().fields, left);
    // The field stays without any keyword, unlike those that the user makes.
    catalog.remove_value(beach).wait().unwrap();
    assert_eq!(catalog.snapshot().fields.keywords(), Some(field));
    assert!(catalog.tag(day(1), "Keyword", " ").wait().is_err());
}

/// Keywords were given to a group, which then becomes part of another one.
#[test]
fn keywords_follow_a_group_that_gets_the_name_of_another() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let assign = |name| catalog.assign(Vec::new(), "Group", name).wait().unwrap();
    let (rome, italy) = (assign("Rome"), assign("Italy"));
    let tag = |thing: Thing| catalog.tag(thing, fields::KEYWORD, "Sun").wait().unwrap();
    let of = |value: u32| ("field:1", value.into());
    let sun = tag(group(&[of(rome), ("day", 5)]));
    tag(group(&[("day", rome.into())]));
    tag(group(&[of(rome)]));
    tag(group(&[of(italy)]));
    // Without one of that name, everything stays the same but the name.
    catalog.rename_value(rome, "Roma", false).wait().unwrap();
    let before = catalog.snapshot().fields.value(sun).unwrap().things.clone();
    assert_eq!(before.len(), 4);
    assert_eq!(catalog.snapshot().fields.value(rome).unwrap().name, "Roma");

    // Not by accident.
    let all = catalog.snapshot().fields;
    let refused = catalog.rename_value(rome, " ITALY ", false).wait();
    assert!(matches!(refused, Err(Error::NameTaken)));
    assert_eq!(catalog.snapshot().fields, all);
    // Another way to write its own name is no other group.
    catalog.rename_value(rome, "ROMA", false).wait().unwrap();

    catalog.rename_value(rome, "italy", true).wait().unwrap();
    let mut expected = [
        group(&[of(italy), ("day", 5)]),
        group(&[("day", rome.into())]),
        group(&[of(italy)]),
    ];
    expected.sort_unstable();
    let things = |catalog: &Catalog| {
        catalog
            .snapshot()
            .fields
            .value(sun)
            .unwrap()
            .things
            .to_vec()
    };
    assert_eq!(things(&catalog), expected);
    drop(catalog);
    assert_eq!(things(&Catalog::open(&path).unwrap()), expected);
}

#[test]
fn earlier_states_of_all_fields_come_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let photos = ["a", "b", "c"].map(photo).to_vec();
    let ids = catalog.put_photos(folder, photos).wait().unwrap();
    // One state after each step, with everything that a user can do.
    let mut states = vec![catalog.snapshot().fields];
    let sun = || {
        let fields = catalog.snapshot().fields;
        fields.values.iter().find(|v| v.name == "Sun").unwrap().id
    };
    let mut after = |ok: bool| {
        assert!(ok);
        states.push(catalog.snapshot().fields);
    };
    let assign = |photos: &[PhotoId], field: &str, value: &str| {
        catalog
            .assign(photos.to_vec(), field, value)
            .wait()
            .unwrap()
    };
    let rome = assign(&ids[..2], "Group", "Rome");
    after(true);
    let italy = assign(&ids[1..], "Group", "Italy");
    after(true);
    let anna = assign(&ids[..1], "Person", "Anna");
    after(true);
    assign(&ids, "Rating", "★★");
    after(true);
    assign(&ids[..1], "Rating", "★★★★★");
    after(true);
    for thing in [
        group(&[("field:1", rome.into())]),
        group(&[("device", 3), ("field:1", italy.into())]),
        group(&[("field:1", i64::MAX)]),
        Thing::Search("beach 2019".into()),
    ] {
        after(catalog.tag(thing, fields::KEYWORD, "Sun").wait().is_ok());
    }
    after(catalog.rename_value(rome, "Roma", false).wait().is_ok());
    after(catalog.rename_value(rome, "Italy", true).wait().is_ok());
    // The field goes with its last value.
    after(catalog.remove_value(anna).wait().is_ok());
    after(
        catalog
            .untag(Thing::Search("beach 2019".into()), sun())
            .wait()
            .is_ok(),
    );
    after(catalog.unassign(ids.clone(), italy).wait().is_ok());
    after(catalog.clear(ids.clone(), fields::RATING).wait().is_ok());
    // Keywords of the days of Italy go with it.
    after(catalog.remove_value(italy).wait().is_ok());

    let stored = || Catalog::open(&path).unwrap().snapshot().fields;
    let check = |state: &std::sync::Arc<memories_catalog::Fields>| {
        catalog.restore_fields(state.clone()).wait().unwrap();
        assert_eq!(catalog.snapshot().fields, *state);
        assert_eq!(stored(), *state, "on the disk as well");
    };
    states.iter().rev().for_each(check);
    states.iter().for_each(check);
    check(&states[0]);
    check(states.last().unwrap());

    // Photos that were removed meanwhile do not stop it.
    catalog.remove_folder(folder).wait().unwrap();
    catalog.restore_fields(states[2].clone()).wait().unwrap();
    assert!(stored().value(rome).unwrap().photos.is_empty());
}

/// Format 12 had texts for everything but photos that has a keyword.
#[test]
fn texts_become_things() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let photos = ["a", "b"].map(photo).to_vec();
    let ids = catalog.put_photos(folder, photos).wait().unwrap();
    let rome = catalog.assign(ids.clone(), "Group", "Rome").wait().unwrap();
    let gone = catalog.assign(ids, "Group", "Gone").wait().unwrap();
    let sun = catalog.assign(Vec::new(), "Keyword", "Sun").wait().unwrap();
    catalog.remove_value(gone).wait().unwrap();
    let before = catalog.snapshot().fields;
    drop(catalog);
    let db = rusqlite::Connection::open(&path).unwrap();
    db.pragma_update(None, "foreign_keys", false).unwrap();
    db.execute_batch(memories_testkit::old::TO_FORMAT_12)
        .unwrap();
    let none = i64::MAX;
    for (value, text) in [
        (sun, format!("location:town=2950159/field:1={rome}")),
        (sun, format!("field:1={none}/day=-5")),
        // About a value that was deleted, and something that nobody can read.
        (sun, format!("field:1={gone}/day=3")),
        (sun, "nonsense".into()),
        (rome, "search:beach day=5/2019".into()),
        (rome, "device=3".into()),
        (sun, "device=3".into()),
    ] {
        let sql = "INSERT INTO tagged (value, thing) VALUES (?1, ?2)";
        db.execute(sql, rusqlite::params![value, text]).unwrap();
    }
    drop(db);

    let catalog = Catalog::open(&path).unwrap();
    let after = catalog.snapshot().fields;
    let things = |value: u32| after.value(value).unwrap().things.to_vec();
    let device = group(&[("device", 3)]);
    let search = Thing::Search("beach day=5/2019".into());
    assert_eq!(things(rome), [device.clone(), search]);
    let mut expected = [
        group(&[("location:town", 2_950_159), ("field:1", rome.into())]),
        group(&[("field:1", none), ("day", -5)]),
        device,
    ];
    expected.sort();
    assert_eq!(things(sun), expected);
    // Those of the status are made anew.
    let kept = |fields: &memories_catalog::Fields| -> Vec<memories_catalog::Value> {
        let status = fields.status();
        let kept = fields.values.iter().filter(|v| Some(v.field) != status);
        kept.cloned().collect()
    };
    for (old, new) in kept(&before).iter().zip(&kept(&after)) {
        let of = |v: &memories_catalog::Value| (v.id, v.field, v.name.clone(), v.photos.clone());
        assert_eq!(of(old), of(new));
    }
    // The number of a deleted value is not used again.
    let new = catalog.assign(Vec::new(), "Group", "New").wait().unwrap();
    assert!(new > sun);
}

#[test]
fn single_files_of_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let add = |list| catalog.add_files("/p".into(), names(list)).wait().unwrap();
    let folder = add(&["b.jpg", "a.jpg"]);
    assert_eq!(add(&["c.jpg", "a.jpg"]), folder);
    let all = Some(names(&["a.jpg", "b.jpg", "c.jpg"]));
    assert_eq!(catalog.snapshot().folders[0].only, all);
    drop(catalog);

    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.snapshot().folders[0].only, all);
    // The whole folder includes them, and stays whole.
    assert_eq!(catalog.add_folder("/p".into()).wait().unwrap(), folder);
    assert_eq!(catalog.snapshot().folders[0].only, None);
    let reply = catalog.add_files("/p".into(), names(&["d.jpg"]));
    assert_eq!(reply.wait().unwrap(), folder);
    assert_eq!(catalog.snapshot().folders[0].only, None);
}

#[test]
fn refuses_a_newer_format() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    drop(Catalog::open(&path).unwrap());
    let db = rusqlite::Connection::open(&path).unwrap();
    db.pragma_update(None, "user_version", 99).unwrap();
    drop(db);
    assert!(matches!(Catalog::open(&path), Err(Error::NewerFormat(99))));
}

#[test]
fn goes_back_to_a_backup() {
    use memories_catalog::backup::{back_up, backups, restore, Reason, CATALOG};
    let dir = tempfile::tempdir().unwrap();
    let (library, folder) = (dir.path().join("library"), dir.path().join("backups"));
    std::fs::create_dir(&library).unwrap();
    let path = library.join(CATALOG);
    let catalog = Catalog::open(&path).unwrap();
    let photos = catalog.add_folder("/p".into()).wait().unwrap();
    let ids = catalog
        .put_photos(photos, vec![photo("a"), photo("b")])
        .wait()
        .unwrap();
    catalog.assign(ids.clone(), "Group", "Rome").wait().unwrap();
    let then = catalog.snapshot();

    // While it is open, and with changes that are not in the main file yet.
    let backup = back_up(&path, &folder, Reason::Usual).unwrap();
    let new = catalog.put_photos(photos, vec![photo("c")]).wait().unwrap()[0];
    let rome = then
        .fields
        .values
        .iter()
        .find(|v| v.name == "Rome")
        .unwrap()
        .id;
    catalog.remove_value(rome).wait().unwrap();
    drop(catalog);

    restore(&library, &folder, &backup).unwrap();
    let catalog = Catalog::open(&path).unwrap();
    let now = catalog.snapshot();
    assert_eq!((&now.photos, &now.fields), (&then.photos, &then.fields));
    // The number of a photo that is gone now is not given to another one.
    let other = catalog.put_photos(photos, vec![photo("d")]).wait().unwrap()[0];
    assert!(other > new, "{other:?} {new:?}");
    drop(catalog);

    // And back again.
    let before = backups(&folder);
    let before = before.iter().find(|b| b.reason == Reason::Restore).unwrap();
    restore(&library, &folder, &before.path).unwrap();
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.snapshot().photos.len(), 3);
    drop(catalog);

    // What is no backup changes nothing.
    let whole = std::fs::read(&backup).unwrap();
    let bad = dir.path().join("bad.db");
    let mut damaged = whole.clone();
    damaged[4096..12_288].fill(7);
    for bytes in [&b"nothing"[..], &[], &whole[..whole.len() / 2], &damaged] {
        std::fs::write(&bad, bytes).unwrap();
        let state = std::fs::read(&path).unwrap();
        assert!(restore(&library, &folder, &bad).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), state);
    }
    // A damaged library is no reason not to.
    std::fs::write(&path, "damaged").unwrap();
    restore(&library, &folder, &backup).unwrap();
    assert_eq!(Catalog::open(&path).unwrap().snapshot().photos.len(), 2);
    assert_eq!(
        std::fs::read(library.join("catalog-damaged.db")).unwrap(),
        b"damaged"
    );
}

/// What another program says is followed, but never against the user.
#[test]
fn a_source_is_followed_and_the_user_is_right() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(&dir.path().join("c.db")).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let photos = ["a", "b", "c", "d"].map(photo).to_vec();
    let ids = catalog.put_photos(folder, photos).wait().unwrap();
    let [a, b, c, d] = ids[..] else { panic!() };
    let id = catalog.add_source("/l.lrcat".into(), true).wait().unwrap();
    let given = |field: &str, value: &str, photos: &[PhotoId]| Given {
        field: field.into(),
        value: value.into(),
        photos: photos.to_vec(),
    };
    let who = |value: &str| -> Vec<PhotoId> {
        let fields = catalog.snapshot().fields;
        let mut values = fields.values.iter().filter(|v| v.name == value);
        let found = values.next().map_or(Vec::new(), |v| v.photos.to_vec());
        assert!(values.next().is_none());
        found
    };
    let apply = |seen: &[PhotoId], all: Vec<Given>| {
        let reply = catalog.apply_source(id, seen.to_vec(), all, "now".into());
        reply.wait().unwrap()
    };
    catalog.assign(vec![a], "Rating", "★★★★★").wait().unwrap();
    let first = || {
        vec![
            given("Rating", "★★★", &[a, b, c]),
            given("Keyword", "Dog", &[a, b]),
            given("Keyword", "dog", &[c]),
            given("Group", "Italy", &[b, d]),
        ]
    };
    assert_eq!(apply(&ids, first()), 4);
    assert_eq!(who("★★★★★"), [a], "there already");
    assert_eq!(who("★★★"), [b, c]);
    assert_eq!(who("Dog"), [a, b, c]);
    assert_eq!(apply(&ids, first()), 0);

    // The user changes things here, and then nothing changes there.
    let value = |name: &str| {
        let fields = catalog.snapshot().fields;
        fields.values.iter().find(|v| v.name == name).unwrap().id
    };
    catalog.unassign(vec![b], value("Dog")).wait().unwrap();
    catalog.assign(vec![c], "Rating", "★").wait().unwrap();
    catalog
        .rename_value(value("Italy"), "Rome", false)
        .wait()
        .unwrap();
    assert_eq!(apply(&ids, first()), 0);
    assert_eq!((who("Dog"), who("★")), (vec![a, c], vec![c]));
    assert_eq!((who("Rome"), who("Italy")), (vec![b, d], vec![]));

    // Changes there arrive, but not where the user has decided. One is not in it now.
    let second = vec![
        given("Rating", "★★★★", &[a, b, c]),
        given("Keyword", "Dog", &[b]),
        given("Keyword", "Cat", &[b]),
    ];
    assert_eq!(apply(&[a, b, c], second), 3);
    assert_eq!((who("★★★★"), who("★★★")), (vec![b], vec![]));
    assert_eq!((who("★★★★★"), who("★")), (vec![a], vec![c]));
    assert_eq!((who("Dog"), who("Cat")), (vec![], vec![b]));
    assert_eq!(who("Rome"), [b, d]);

    // It is all there after a start, and stays when the link ends.
    drop(catalog);
    let catalog = Catalog::open(&dir.path().join("c.db")).unwrap();
    let source = catalog.sources().unwrap().remove(0);
    assert_eq!((source.id, source.stamp.as_str()), (id, "now"));
    let before = catalog.snapshot().fields;
    catalog.remove_source(id).wait().unwrap();
    assert!(catalog.sources().unwrap().is_empty());
    assert_eq!(catalog.snapshot().fields, before);
}

/// Run with: cargo test --release -p memories-catalog -- --ignored --nocapture
#[test]
#[ignore = "measurement"]
fn measure_a_million_photos() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let photos: Vec<NewPhoto> = synthetic_catalog(1_000_000, 12, 1)
        .iter()
        .map(|p| NewPhoto {
            serial: None,
            path: format!("{}/IMG_{:07}.jpg", p.taken / 86_400, p.id),
            taken: Some(p.taken),
            device: Some(format!("Camera {}", p.device)),
            width: p.width,
            height: p.height,
            duration: 0,
            ..photo("")
        })
        .collect();
    let start = Instant::now();
    let replies: Vec<_> = photos
        .chunks(1000)
        .map(|chunk| catalog.put_photos(folder, chunk.to_vec()))
        .collect();
    for reply in replies {
        reply.wait().unwrap();
    }
    println!("insert: {:?}", start.elapsed());
    drop(catalog);
    let start = Instant::now();
    let catalog = Catalog::open(&path).unwrap();
    println!("load: {:?}", start.elapsed());
    let start = Instant::now();
    assert_eq!(catalog.snapshot().shown().len(), 1_000_000);
    println!("shown: {:?}", start.elapsed());
    let memory = || {
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let line = status.lines().find(|line| line.starts_with("VmRSS"));
        line.unwrap_or("memory unknown").to_owned()
    };
    println!("open: {}", memory());
    let kept: Vec<_> = (0..5)
        .map(|i| {
            let photo = catalog.snapshot().photos.id[i];
            catalog.assign(vec![photo], "Group", "Rome").wait().unwrap();
            catalog.snapshot()
        })
        .collect();
    println!(
        "{} snapshots kept, groups changed: {}",
        kept.len(),
        memory()
    );
    let kept: Vec<_> = (0..5)
        .map(|i| {
            let new = photo(&format!("new {i}"));
            catalog.put_photos(folder, vec![new]).wait().unwrap();
            catalog.snapshot()
        })
        .collect();
    println!("{} snapshots kept, photos added: {}", kept.len(), memory());
    drop(kept);
    println!("none kept: {}", memory());
    let ids = catalog.snapshot().photos.id.to_vec();
    let start = Instant::now();
    let reason = memories_catalog::backup::Reason::Usual;
    let backup = memories_catalog::backup::back_up(&path, dir.path(), reason).unwrap();
    let size = std::fs::metadata(backup).unwrap().len() >> 20;
    println!("backup: {size} MB, {:?}", start.elapsed());
    let source = catalog.add_source("/l.lrcat".into(), true).wait().unwrap();
    let all = || {
        let some = |field: &str, value: &str, nth: usize| Given {
            field: field.into(),
            value: value.into(),
            photos: ids.iter().step_by(nth).copied().collect(),
        };
        let mut all = vec![some("Rating", "★★★", 3), some("Flag", "Picked", 5)];
        all.extend((10..60).map(|i| some("Keyword", &format!("Word {i}"), i)));
        all
    };
    for what in ["everything from Lightroom", "nothing new from it"] {
        let start = Instant::now();
        let reply = catalog.apply_source(source, ids.clone(), all(), "x".into());
        println!(
            "{what}: {} photos, {:?}",
            reply.wait().unwrap(),
            start.elapsed()
        );
    }

    let ids = catalog.snapshot().photos.id.to_vec();
    let start = Instant::now();
    catalog.assign(ids.clone(), "Group", "All").wait().unwrap();
    println!("1M photos into a group: {:?}", start.elapsed());
    let start = Instant::now();
    catalog
        .assign(ids[..1].to_vec(), "Rating", "★")
        .wait()
        .unwrap();
    println!("one more star: {:?}", start.elapsed());
}

#[test]
fn a_wrong_clock_is_corrected_and_the_original_time_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let mut plain = photo("b");
    (plain.taken, plain.device) = (None, None);
    let new = catalog.put_photos(folder, vec![photo("a"), plain]);
    let ids = new.wait().unwrap();
    let taken = |catalog: &Catalog| catalog.snapshot().photos.taken.to_vec();
    let device = catalog.snapshot().photos.device[0];
    let clocks = Arc::new(vec![Clock::always(device, 3600)]);
    catalog.set_clocks(clocks.clone()).wait().unwrap();
    assert_eq!(taken(&catalog), [1_700_003_600, NO_DATE]);
    assert_eq!(catalog.original_taken(ids[0]).unwrap(), Some(1_700_000_000));
    assert_eq!(catalog.original_taken(ids[1]).unwrap(), None);

    // Also for photos that come or change later, and after a restart.
    let more = vec![photo("a"), photo("c")];
    catalog.put_photos(folder, more).wait().unwrap();
    let expected = [1_700_003_600, NO_DATE, 1_700_003_600];
    assert_eq!(taken(&catalog), expected);
    drop(catalog);
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(taken(&catalog), expected);
    assert_eq!(catalog.snapshot().clocks, clocks);

    catalog.set_clocks(Default::default()).wait().unwrap();
    assert_eq!(taken(&catalog), [1_700_000_000, NO_DATE, 1_700_000_000]);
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

#[test]
fn when_files_were_made_is_asked_once_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let new = vec![photo("a.jpg"), photo("b.jpg"), photo("c.jpg")];
    let ids = catalog.put_photos(folder, new).wait().unwrap();
    let waiting = |catalog: &Catalog, after| {
        let waiting = catalog.uncreated(after, 9).unwrap();
        waiting.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
    };
    assert_eq!(waiting(&catalog, PhotoId(0)), ids[..]);
    assert_eq!(waiting(&catalog, ids[1]), ids[2..]);
    assert!(catalog
        .snapshot()
        .photos
        .created
        .iter()
        .all(|&at| at == NO_DATE));

    // The second file did not say when it was made.
    let found = vec![(ids[0], Some(1_700_000_000)), (ids[1], None)];
    catalog.set_created(found).wait().unwrap();
    assert_eq!(waiting(&catalog, PhotoId(0)), ids[2..]);
    // A file that is read again is still the same file.
    let again = vec![photo("a.jpg")];
    catalog.put_photos(folder, again).wait().unwrap();
    let before = catalog.snapshot();
    drop(catalog);
    let catalog = Catalog::open(&path).unwrap();
    let photos = catalog.snapshot().photos;
    assert_eq!(photos.created, before.photos.created);
    // Kept as the time of this computer, which is less than a day from UTC.
    assert!((photos.created[0] - 1_700_000_000).abs() < 86_400);
    assert_eq!((photos.created[1], photos.created[2]), (NO_DATE, NO_DATE));
    assert_eq!(waiting(&catalog, PhotoId(0)), ids[2..]);
}

#[test]
fn each_photo_knows_the_directory_it_is_in() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let outer = catalog.add_folder("/p".into()).wait().unwrap();
    let inner = catalog.add_folder("/q".into()).wait().unwrap();
    let new = vec![photo("a.jpg"), photo("x/b.jpg"), photo("x/y/c.jpg")];
    let ids = catalog.put_photos(outer, new).wait().unwrap();
    let new = vec![photo("z/d.jpg")];
    let moved = catalog.put_photos(inner, new).wait().unwrap()[0];
    let directory = |catalog: &Catalog, id| {
        let photos = catalog.snapshot().photos;
        let key = photos.directory[photos.position(id).unwrap()];
        assert_ne!(key & DIRECTORY, 0);
        let (folder, name) = photos.directories.get(key).unwrap();
        (folder, name.to_string(), key)
    };
    let expected = |folder, name: &str| (folder, name.to_owned(), directory_key(folder, name));
    assert_eq!(directory(&catalog, ids[0]), expected(outer, ""));
    assert_eq!(directory(&catalog, ids[1]), expected(outer, "x"));
    assert_eq!(directory(&catalog, ids[2]), expected(outer, "x/y"));
    assert_eq!(directory(&catalog, moved), expected(inner, "z"));

    let absorbed = catalog.absorb_folder(inner, outer, "x/".into());
    absorbed.wait().unwrap();
    assert_eq!(directory(&catalog, moved), expected(outer, "x/z"));
    let before = catalog.snapshot();
    drop(catalog);
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.snapshot().photos.directory, before.photos.directory);
}

#[test]
fn photos_are_looked_at_again_after_an_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let nothing = NewPhoto {
        serial: None,
        device: None,
        ..photo("b.jpg")
    };
    let new = vec![photo("a.ARW"), nothing, photo("c.jpg")];
    let ids = catalog.put_photos(folder, new).wait().unwrap();
    let before = catalog.snapshot();
    assert_eq!(catalog.unlocated(PhotoId(0), 9).unwrap(), []);
    drop(catalog);
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(memories_testkit::old::SLOTS_OF_FORMAT_16)
        .unwrap();
    db.execute_batch("ALTER TABLE photo DROP COLUMN created; ALTER TABLE photo DROP COLUMN duration; PRAGMA user_version = 14;")
        .unwrap();
    drop(db);

    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.snapshot().photos, before.photos);
    let waiting = catalog.unlocated(PhotoId(0), 9).unwrap();
    let photos: Vec<PhotoId> = waiting.iter().map(|waiting| waiting.photo).collect();
    assert_eq!(
        photos,
        ids[..],
        "what is written about them is not known yet"
    );
    let found = memories_catalog::Located {
        photo: ids[0],
        source_key: waiting[0].source_key,
        location: None,
        size: Some((9504, 6336)),
        shot: Default::default(),
        lens: None,
        caption: None,
    };
    catalog.set_located(vec![found]).wait().unwrap();
    assert_eq!(catalog.unlocated(PhotoId(0), 9).unwrap().len(), 2);
    drop(catalog);
    let photos = Catalog::open(&path).unwrap().snapshot().photos;
    assert_eq!((photos.width[0], photos.height[0]), (9504, 6336));
    // What was known of the location stays.
    assert_eq!(photos.location, before.photos.location);
    assert_eq!(photos.width[1], before.photos.width[1]);
}

#[test]
fn positions_are_kept_by_an_upgrade_and_take_less_room() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let new = (0..5000).map(|i| photo(&i.to_string())).collect();
    let ids = catalog.put_photos(folder, new).wait().unwrap();
    let layouts = ["device,day", "month,device", "year"];
    let slots: Vec<_> = (0..).zip(&ids).map(|(i, id)| (*id, u64::MAX, i)).collect();
    for layout in layouts {
        catalog.save_slots(layout.into(), slots.clone());
    }
    // One that has places of groups only.
    let saved = catalog.save_places("year@80".into(), vec![1, 2]);
    saved.wait().unwrap();
    drop(catalog);
    let size = || std::fs::metadata(&path).unwrap().len();

    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(memories_testkit::old::SLOTS_OF_FORMAT_16)
        .unwrap();
    db.execute_batch("ALTER TABLE photo DROP COLUMN created; PRAGMA user_version = 16; VACUUM;")
        .unwrap();
    drop(db);
    let before = size();
    let catalog = Catalog::open(&path).unwrap();
    for layout in layouts {
        let mut found = catalog.slots(layout).unwrap();
        found.sort_unstable();
        assert_eq!(found, slots);
    }
    let after = size();
    println!("{before} bytes before, {after} after");
    assert!(after * 4 < before * 3);
    assert_eq!(catalog.places("year@80").unwrap(), [1, 2]);
    // All of them count as used today.
    catalog
        .use_layouts(vec!["new".into()], 20_000)
        .wait()
        .unwrap();
    assert_eq!(catalog.slots("year").unwrap().len(), 5000);
    catalog.remove_folder(folder).wait().unwrap();
    assert_eq!(catalog.slots("year").unwrap(), []);
    drop(catalog);
    let db = rusqlite::Connection::open(&path).unwrap();
    let left = db.query_row("SELECT count(*) FROM slot", [], |r| r.get::<_, i64>(0));
    assert_eq!(left.unwrap(), 0, "nothing stays of a photo that is gone");
}

#[test]
fn groupings_that_were_not_used_for_long_are_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(&dir.path().join("c.db")).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let ids = catalog.put_photos(folder, vec![photo("a")]).wait().unwrap();
    let save = |name: &str, day| {
        catalog.save_slots(name.into(), vec![(ids[0], 0, 1)]);
        catalog.save_places(name.into(), vec![1]);
        catalog.use_layouts(vec![name.into()], day).wait().unwrap();
    };
    let has = |name: &str| {
        let slots = !catalog.slots(name).unwrap().is_empty();
        assert_eq!(slots, !catalog.places(name).unwrap().is_empty());
        slots
    };
    save("old", 1000);
    save("other", 1100);
    // The last few stay, whatever the clock says.
    save("wrong clock", 90_000);
    assert!(has("old") && has("other"));
    for i in 0..11 {
        save(&format!("new {i}"), 1200);
    }
    assert!(!has("old") && has("other") && has("wrong clock"));
    // Used again, so it is not the oldest any more.
    save("other", 1300);
    save("one more", 1350);
    assert!(has("other") && has("new 0"));
}

#[test]
fn changes_to_photos_are_kept_beside_their_files() {
    use memories_core::{Edit, WHOLE};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let new = vec![photo("a"), photo("b")];
    let ids = catalog.put_photos(folder, new.clone()).wait().unwrap();
    let before = catalog.snapshot().photos;
    let whole = (before.width[0], before.height[0]);
    let mut edit = Edit::default().turned(true);
    edit.crop = [0, 0, WHOLE / 2, WHOLE];
    let edits = vec![(ids[0], edit), (PhotoId(999), edit)];
    catalog.set_edits(edits).wait().unwrap();

    let check = |photos: &memories_catalog::Columns| {
        assert_eq!(photos.edit(ids[0]), edit);
        assert_eq!(photos.whole(0), whole);
        assert_eq!((photos.width[0], photos.height[0]), edit.size(whole));
        assert_eq!(photos.whole(1), (photos.width[1], photos.height[1]));
        assert_ne!(photos.picture_key(0), photos.source_key[0]);
        assert_eq!(photos.picture_key(1), photos.source_key[1]);
        assert_eq!(photos.edited.len(), 1);
    };
    check(&catalog.snapshot().photos);
    // The scan reads the file again, which has the same size.
    let mut again = new[0].clone();
    again.modified += 1;
    catalog.put_photos(folder, vec![again]).wait().unwrap();
    check(&catalog.snapshot().photos);
    drop(catalog);
    let catalog = Catalog::open(&path).unwrap();
    check(&catalog.snapshot().photos);

    let none = vec![(ids[0], Edit::default())];
    catalog.set_edits(none).wait().unwrap();
    let photos = catalog.snapshot().photos;
    assert_eq!((photos.width[0], photos.height[0]), whole);
    assert!(photos.edited.is_empty());
    catalog.set_edits(vec![(ids[1], edit)]).wait().unwrap();
    catalog.remove_folder(folder).wait().unwrap();
    assert!(catalog.snapshot().photos.edited.is_empty());
}

#[test]
fn photos_that_came_together_are_one_import() {
    use memories_catalog::{Batch, Came};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let [a, b] = ["/a", "/b"].map(|path| catalog.add_folder(path.into()).wait().unwrap());
    let batch = |number| Batch {
        number,
        at: 1000 + number as i64,
        came: Came::Copied,
    };
    let put = |catalog: &Catalog, folder, names: &[&str], number| {
        let photos = names.iter().map(|name| photo(name)).collect();
        let done = catalog.import_photos(folder, photos, batch(number));
        done.wait().unwrap();
    };
    let imports = |catalog: &Catalog| {
        let snapshot = catalog.snapshot();
        let times: Vec<i64> = snapshot.imports.iter().map(|import| import.at).collect();
        (snapshot.photos.import.to_vec(), times)
    };
    // From before there were any.
    catalog.put_photos(a, vec![photo("old")]).wait().unwrap();
    put(&catalog, a, &["1", "2"], 1);
    put(&catalog, b, &["3"], 1);
    assert_eq!(imports(&catalog), (vec![0, 1, 1, 1], vec![1001]));
    let ended = |catalog: &Catalog| {
        let snapshot = catalog.snapshot();
        let times = snapshot.imports.iter().map(|import| import.ended);
        times.collect::<Vec<_>>()
    };
    assert_eq!(ended(&catalog), [None], "it goes on");
    catalog.finish_imports(1002).wait().unwrap();
    catalog.finish_imports(5000).wait().unwrap();
    assert_eq!(ended(&catalog), [Some(1002)]);
    // A changed file stays in its import, and alone makes no new one.
    put(&catalog, a, &["1"], 2);
    assert_eq!(imports(&catalog).1, [1001]);
    put(&catalog, a, &["1", "4"], 3);
    let expected = (vec![0, 1, 1, 1, 2], vec![1001, 1003]);
    assert_eq!(imports(&catalog), expected);
    drop(catalog);
    assert_eq!(ended(&Catalog::open(&path).unwrap()), [Some(1002), None]);

    // It was interrupted, and goes on for the same folder.
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(imports(&catalog), expected);
    put(&catalog, a, &["5"], 1);
    put(&catalog, b, &["6"], 7);
    assert_eq!(imports(&catalog).0, [0, 1, 1, 1, 2, 2, 3]);
    let last = catalog.snapshot().imports[2];
    assert_eq!((last.id, last.at, last.came), (3, 1007, Came::Copied));
}

#[test]
fn the_user_can_say_what_a_file_does_not() {
    use memories_catalog::Fact;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/p".into()).wait().unwrap();
    let mut bare = photo("a");
    (bare.device, bare.taken) = (None, None);
    let new = vec![bare.clone(), photo("b")];
    let ids = catalog.put_photos(folder, new).wait().unwrap();
    let before = catalog.snapshot().photos;
    assert_eq!((before.device[0], before.taken[0]), (NO_DEVICE, NO_DATE));
    let camera = catalog.device("Old camera".into()).wait().unwrap();
    assert_eq!(catalog.device("Old camera".into()).wait().unwrap(), camera);
    let lens = catalog.lens("Old 50mm".into()).wait().unwrap();
    assert_eq!(catalog.lens("Old 50mm".into()).wait().unwrap(), lens);
    let fact = Fact {
        device: Some(camera),
        taken: Some(777),
        lens: Some(lens),
    };
    let only = Fact {
        taken: Some(5),
        ..Default::default()
    };
    let facts = vec![(ids[0], fact), (ids[1], only), (PhotoId(99), fact)];
    catalog.set_facts(facts).wait().unwrap();
    let check = |catalog: &Catalog| {
        let snapshot = catalog.snapshot();
        let photos = &snapshot.photos;
        assert_eq!((photos.device[0], photos.taken[0]), (camera, 777));
        assert_eq!((photos.lens[0], photos.lens[1]), (lens, 0));
        assert!(snapshot
            .lenses
            .iter()
            .any(|l| l.id == lens && l.name == "Old 50mm"));
        assert_eq!((photos.device[1], photos.taken[1]), (before.device[1], 5));
        assert_eq!(snapshot.device_name(camera), Some("Old camera"));
        assert_eq!(photos.facts.len(), 2);
    };
    check(&catalog);
    // The file is read again, and a clock is corrected.
    bare.modified += 1;
    catalog.put_photos(folder, vec![bare]).wait().unwrap();
    let clocks = vec![memories_catalog::Clock::always(before.device[1], 3600)];
    catalog.set_clocks(clocks.into()).wait().unwrap();
    check(&catalog);
    drop(catalog);
    let catalog = Catalog::open(&path).unwrap();
    check(&catalog);
    catalog.set_clocks(vec![].into()).wait().unwrap();
    let none = ids.iter().map(|id| (*id, Fact::default())).collect();
    catalog.set_facts(none).wait().unwrap();
    let photos = catalog.snapshot().photos;
    assert_eq!(
        (&photos.device, &photos.taken),
        (&before.device, &before.taken)
    );
    assert!(photos.facts.is_empty());
}

#[test]
fn notes_and_captions_stay_with_their_photo() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/photos".into()).wait().unwrap();
    let mut with = photo("a.jpg");
    with.caption = Some("A boat".into());
    let new = vec![with.clone(), photo("b.jpg")];
    let ids = catalog.put_photos(folder, new).wait().unwrap();
    let note: Arc<str> = "Print this one".into();
    let notes = vec![
        (ids[1], Some(note.clone())),
        (PhotoId(99), Some(note.clone())),
    ];
    catalog.set_notes(notes).wait().unwrap();
    let check = |catalog: &Catalog, caption: Option<&str>| {
        let photos = catalog.snapshot().photos;
        assert_eq!(photos.notes.iter().collect::<Vec<_>>(), [(&ids[1], &note)]);
        assert_eq!(photos.captions.get(&ids[0]).map(|text| &**text), caption);
    };
    check(&catalog, Some("A boat"));
    // Another program has changed the file.
    with.modified += 1;
    with.caption = Some("Two boats".into());
    catalog
        .put_photos(folder, vec![with.clone()])
        .wait()
        .unwrap();
    check(&catalog, Some("Two boats"));
    drop(catalog);
    let catalog = Catalog::open(&path).unwrap();
    check(&catalog, Some("Two boats"));
    with.modified += 1;
    with.caption = None;
    catalog.put_photos(folder, vec![with]).wait().unwrap();
    check(&catalog, None);
    catalog.set_notes(vec![(ids[1], None)]).wait().unwrap();
    assert!(catalog.snapshot().photos.notes.is_empty());
    // Every library has a status, which a photo has at most one of.
    let status = catalog.snapshot().fields.status().unwrap();
    for name in ["To edit", "Done"] {
        catalog.assign(ids.clone(), "Status", name).wait().unwrap();
    }
    let fields = catalog.snapshot().fields;
    let counts: Vec<_> = fields
        .values_of(status)
        .iter()
        .map(|v| v.photos.len())
        .collect();
    assert_eq!(counts.iter().sum::<usize>(), 2);
}

#[test]
fn what_the_user_said_about_a_pair_stays() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/photos".into()).wait().unwrap();
    let other = catalog.add_folder("/other".into()).wait().unwrap();
    let put = |folder, names: [&str; 2]| {
        let new = names.map(|name| photo(&format!("{name}.jpg")));
        catalog.put_photos(folder, new.to_vec()).wait().unwrap()
    };
    let ids = [put(folder, ["a", "b"]), put(other, ["c", "d"])].concat();
    let [a, b, c, d] = [ids[0], ids[1], ids[2], ids[3]];
    let found = vec![(b, a, 90), (c, b, 40), (c, d, 30), (a, a, 99)];
    catalog.set_possible(found).wait().unwrap();
    let pairs = || catalog.snapshot().photos.pairs.clone();
    assert_eq!(
        pairs().keys().copied().collect::<Vec<_>>(),
        [(a, b), (b, c), (c, d)]
    );
    catalog.tell_same(b, a, Some(true)).wait().unwrap();
    catalog.tell_same(b, c, Some(false)).wait().unwrap();
    // Nothing to remember if no search has found them.
    catalog.tell_same(a, d, Some(true)).wait().unwrap();
    let photos = catalog.snapshot().photos;
    let told = [(a, b), (c, b), (c, d), (a, d)].map(|(a, b)| photos.told_same(a, b));
    assert_eq!(told, [Some(true), Some(false), None, None]);

    // Another search finds something else, and the first pair again.
    let found = vec![(a, b, 50), (a, d, 70), (PhotoId(99), a, 80)];
    catalog.set_possible(found).wait().unwrap();
    let expected = |likely, same| Pair { likely, same };
    let all = [
        ((a, b), expected(90, Some(true))),
        ((a, d), expected(70, None)),
        ((b, c), expected(40, Some(false))),
    ];
    assert_eq!(*pairs(), all.into());
    drop(catalog);
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(*catalog.snapshot().photos.pairs, all.into());
    catalog.tell_same(a, b, None).wait().unwrap();
    catalog.remove_folder(other).wait().unwrap();
    let left = catalog.snapshot().photos.pairs.clone();
    assert_eq!(left.keys().copied().collect::<Vec<_>>(), [(a, b)]);
    assert!(left.values().all(|pair| pair.same.is_none()));
}

#[test]
fn a_group_keeps_its_color() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let catalog = Catalog::open(&path).unwrap();
    let folder = catalog.add_folder("/photos".into()).wait().unwrap();
    let photos = catalog.put_photos(folder, vec![photo("a.jpg")]);
    let photos = photos.wait().unwrap();
    catalog.assign(photos, "Group", "Magfest").wait().unwrap();
    let color = |catalog: &Catalog| {
        let fields = catalog.snapshot().fields;
        let value = fields.values.iter().find(|v| v.name == "Magfest").cloned();
        value.map(|value| (value.id, value.color)).unwrap()
    };
    let (group, none) = color(&catalog);
    assert_eq!(none, 0);
    let before = catalog.snapshot().fields;
    catalog.color_value(group, 7).wait().unwrap();
    assert_eq!(color(&catalog).1, 7);
    let after = catalog.snapshot().fields;
    catalog.restore_fields(before).wait().unwrap();
    assert_eq!(color(&catalog).1, 0);
    // Also for a group that was deleted meanwhile.
    catalog.remove_value(group).wait().unwrap();
    catalog.restore_fields(after).wait().unwrap();
    assert_eq!(color(&catalog), (group, 7));
    assert!(catalog.color_value(9999, 1).wait().is_err());
    drop(catalog);
    assert_eq!(color(&Catalog::open(&path).unwrap()), (group, 7));
}

#[test]
fn merged_groups_are_remembered_and_can_be_separated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let c = Catalog::open(&path).unwrap();
    let folder = c.add_folder("/p".into()).wait().unwrap();
    let new = ["0", "1", "2", "3", "4", "5"].map(photo).to_vec();
    let ids = c.put_photos(folder, new).wait().unwrap();
    let pick = |all: &[usize]| all.iter().map(|i| ids[*i]).collect::<Vec<_>>();
    let one = c.assign(pick(&[0, 1]), "Group", "One").wait().unwrap();
    let two = c.assign(pick(&[1, 2, 3]), "Group", "Two").wait().unwrap();
    let three = c.assign(pick(&[3, 4]), "Group", "Three").wait().unwrap();
    c.color_value(two, 3).wait().unwrap();
    let start = c.snapshot().fields;
    let photos = |c: &Catalog, id| c.snapshot().fields.value(id).map(|v| v.photos.to_vec());

    c.rename_value(three, "Two", true).wait().unwrap();
    c.rename_value(two, "One", true).wait().unwrap();
    let merged = c.snapshot().fields;
    let value = merged.value(one).unwrap();
    assert_eq!(*value.photos, pick(&[0, 1, 2, 3, 4]));
    assert_eq!(value.own_photos(), pick(&[0, 1]));
    let [union] = &value.unions[..] else {
        panic!("{:?}", value.unions)
    };
    assert_eq!((union.id, &*union.name, union.color), (two, "Two", 3));
    assert_eq!(*union.shared, pick(&[1]));
    assert!(union.at > 1_700_000_000);
    assert_eq!(union.inner[0].name, "Three");
    // Its name is free, and it is no value any more.
    assert!(merged.with_name(value.field, "Two").is_none());
    assert_eq!(merged.merged_into(two).map(|v| v.id), Some(one));

    // It is still known after a start, and undo works both ways.
    drop(c);
    let c = Catalog::open(&path).unwrap();
    assert_eq!(c.snapshot().fields, merged);
    c.restore_fields(start.clone()).wait().unwrap();
    assert_eq!(c.snapshot().fields, start);
    c.restore_fields(merged.clone()).wait().unwrap();

    // What was taken out since stays out, and what both had stays in both.
    c.unassign(pick(&[2]), one).wait().unwrap();
    let again = c.assign(pick(&[5]), "Group", "Two").wait().unwrap();
    c.change_merges(vec![Step::Separate(two)]).wait().unwrap();
    assert_eq!(photos(&c, one), Some(pick(&[0, 1])));
    assert_eq!(photos(&c, two), Some(pick(&[1, 3, 4])));
    let fields = c.snapshot().fields;
    assert_eq!(fields.value(two).unwrap().name, "Two 2");
    assert_eq!(fields.value(two).unwrap().color, 3);
    assert_eq!(fields.value(again).unwrap().name, "Two");
    c.change_merges(vec![Step::Separate(three)]).wait().unwrap();
    assert_eq!(photos(&c, two), Some(pick(&[1, 3])));
    assert_eq!(photos(&c, three), Some(pick(&[3, 4])));
    assert!(c.change_merges(vec![Step::Separate(three)]).wait().is_err());
    drop(c);
    let c = Catalog::open(&path).unwrap();
    assert_eq!(photos(&c, three), Some(pick(&[3, 4])));

    // The user says where photos belong, and which name leads.
    c.restore_fields(merged).wait().unwrap();
    c.change_merges(vec![Step::Attribute(one, pick(&[0, 1]), Some(two))])
        .wait()
        .unwrap();
    c.change_merges(vec![Step::Attribute(one, pick(&[4]), None)])
        .wait()
        .unwrap();
    c.change_merges(vec![Step::Lead(two)]).wait().unwrap();
    let fields = c.snapshot().fields;
    let value = fields.value(one).unwrap();
    assert_eq!((&*value.name, value.color), ("Two", 3));
    assert_eq!(value.unions.last().unwrap().name, "One");
    assert_eq!(*value.photos, pick(&[0, 1, 2, 3, 4]));
    c.change_merges(vec![Step::Separate(two)]).wait().unwrap();
    assert_eq!(photos(&c, two), Some(pick(&[4])));
    assert_eq!(photos(&c, one), Some(pick(&[0, 1, 2, 3])));
    assert!(c.change_merges(vec![Step::Lead(9999)]).wait().is_err());
    assert!(c
        .change_merges(vec![Step::Attribute(one, pick(&[0]), Some(9999))])
        .wait()
        .is_err());
}

#[test]
fn a_merged_group_is_never_inside_itself() {
    use memories_catalog::{By, Clause, Thing};
    let dir = tempfile::tempdir().unwrap();
    let c = Catalog::open(&dir.path().join("c.db")).unwrap();
    let folder = c.add_folder("/p".into()).wait().unwrap();
    let ids = c.put_photos(folder, vec![photo("a")]).wait().unwrap();
    let group = |name: &str| c.assign(ids.clone(), "Group", name).wait().unwrap();
    let [outer, middle, inner, far] = ["Outer", "Middle", "Inner", "Far"].map(group);
    let thing = |value: u32| {
        Thing::Group(vec![Clause {
            by: By::Field(1),
            key: value.into(),
        }])
    };
    c.tag(thing(outer), "Group", "Far").wait().unwrap();
    c.tag(thing(middle), "Group", "Outer").wait().unwrap();
    c.tag(thing(inner), "Group", "Middle").wait().unwrap();
    let has = |id: u32| {
        let fields = c.snapshot().fields;
        fields.value(id).unwrap().things.to_vec()
    };
    let start = c.snapshot().fields;
    // The inner one takes the place of the outer one.
    c.rename_value(outer, "Inner", true).wait().unwrap();
    assert_eq!(has(far), [thing(inner)]);
    assert_eq!(has(inner), [thing(middle)]);
    assert!(has(middle).is_empty());
    c.restore_fields(start.clone()).wait().unwrap();
    assert_eq!(c.snapshot().fields, start);
    // One that goes into a group around it.
    c.rename_value(inner, "Outer", true).wait().unwrap();
    assert_eq!(has(far), [thing(outer)]);
    assert_eq!(has(outer), [thing(middle)]);
    assert!(has(middle).is_empty());
}

#[test]
fn faces_and_what_the_user_said_about_them_are_kept() {
    use memories_catalog::{FaceNumbers, FaceTold, FoundFace, People, PERSON};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let c = Catalog::open(&path).unwrap();
    let folder = c.add_folder("/p".into()).wait().unwrap();
    let new = ["0", "1", "2"].map(photo).to_vec();
    let ids = c.put_photos(folder, new).wait().unwrap();
    let unseen = |c: &Catalog| -> Vec<PhotoId> {
        let all = c.unseen_faces(PhotoId(0), 9).unwrap();
        all.into_iter().map(|unseen| unseen.photo).collect()
    };
    assert_eq!(unseen(&c), ids);
    let keys: Vec<u64> = c
        .unseen_faces(PhotoId(0), 9)
        .unwrap()
        .iter()
        .map(|u| u.source_key)
        .collect();
    let face = |x: u16| FoundFace {
        rect: [x, 1000, 5000, 6000],
        sure: 90,
    };
    let looked = vec![
        (ids[0], keys[0], vec![face(1000), face(30_000)]),
        (ids[1], keys[1], vec![face(1000)]),
        (ids[2], keys[2], vec![]),
    ];
    let faces = c.set_faces(looked).wait().unwrap();
    assert_eq!(faces.iter().map(Vec::len).collect::<Vec<_>>(), [2, 1, 0]);
    assert!(unseen(&c).is_empty());
    assert_eq!(c.seen_faces().unwrap(), 3);

    // Two people, of whom one becomes part of the other.
    let anna = c.assign(vec![ids[0]], PERSON, "Anna").wait().unwrap();
    let ann = c.assign(vec![ids[1]], PERSON, "Ann").wait().unwrap();
    let told = |person| FaceTold {
        person: Some(person),
        ..Default::default()
    };
    let not_ann = FaceTold {
        not: [ann].into(),
        ..Default::default()
    };
    let say = vec![
        (faces[0][0], told(anna)),
        (faces[1][0], told(ann)),
        (faces[0][1], not_ann),
        (9999, told(anna)),
    ];
    c.tell_faces(say).wait().unwrap();
    let who = |c: &Catalog, face: u32| {
        let snapshot = c.snapshot();
        let people = People::new(&snapshot.fields);
        people.of(&snapshot.photos.faces[&face])
    };
    assert_eq!(
        (who(&c, faces[0][0]), who(&c, faces[1][0])),
        (Some(anna), Some(ann))
    );
    c.change_merges(vec![Step::Merge(ann, anna)])
        .wait()
        .unwrap();
    assert_eq!(who(&c, faces[1][0]), Some(anna), "both are her");
    let snapshot = c.snapshot();
    let other = &snapshot.photos.faces[&faces[0][1]];
    assert!(People::new(&snapshot.fields).is_not(other, anna));
    c.change_merges(vec![Step::Separate(ann)]).wait().unwrap();
    assert_eq!(
        (who(&c, faces[0][0]), who(&c, faces[1][0])),
        (Some(anna), Some(ann))
    );

    // Another model finds nearly the same, one more, and misses two.
    let again = vec![
        (ids[0], keys[0], vec![face(1300), face(50_000)]),
        (ids[1], keys[1], vec![]),
    ];
    let second = c.set_faces(again).wait().unwrap();
    assert_eq!(second[0][0], faces[0][0], "the same face");
    assert_ne!(second[0][1], faces[0][1]);
    let all = c.snapshot().photos.faces.clone();
    assert!(all.contains_key(&faces[1][0]), "the user has confirmed it");
    assert!(!all.contains_key(&faces[0][1]));
    drop(c);
    let c = Catalog::open(&path).unwrap();
    assert_eq!(c.snapshot().photos.faces, all);

    // The numbers have a file of their own, for one model.
    let file = dir.path().join(FaceNumbers::FILE);
    let numbers = FaceNumbers::open(&file, "a").unwrap();
    let some = [(faces[0][0], vec![1, -2, 127]), (12_345, vec![0; 3])];
    numbers.put(&some).unwrap();
    numbers.clear_up(&all).unwrap();
    drop(numbers);
    let known = FaceNumbers::open(&file, "a").unwrap().all().unwrap();
    assert_eq!(known, [some[0].clone()].into());
    assert!(FaceNumbers::open(&file, "b")
        .unwrap()
        .all()
        .unwrap()
        .is_empty());

    c.forget_faces(false).wait().unwrap();
    assert_eq!(
        (unseen(&c), c.snapshot().photos.faces.len()),
        (ids.clone(), all.len())
    );
    c.remove_value(anna).wait().unwrap();
    assert_eq!(who(&c, faces[0][0]), None, "she was deleted");
    c.forget_faces(true).wait().unwrap();
    assert!(c.snapshot().photos.faces.is_empty());
}

#[test]
fn each_camera_of_a_model_gets_a_name_that_stays() {
    let dir = tempfile::tempdir().unwrap();
    let c = Catalog::open(&dir.path().join("c.db")).unwrap();
    let folder = c.add_folder("/photos".into()).wait().unwrap();
    let photo = |name: &str, serial: &str| NewPhoto {
        serial: Some(serial.into()),
        path: format!("{name}.jpg"),
        raw: None,
        file_size: 10,
        modified: 1,
        taken: None,
        device: Some("Sony A7".into()),
        location: None,
        shot: Default::default(),
        lens: None,
        caption: None,
        width: 6,
        height: 4,
        duration: 0,
    };
    let names = |c: &Catalog, id| {
        let fields = c.snapshot().fields;
        let has = fields.values.iter().filter(|v| v.photos.contains(&id));
        has.map(|v| v.name.clone()).collect::<Vec<_>>()
    };
    let ids = c
        .put_photos(folder, vec![photo("a", "1"), photo("b", "2")])
        .wait()
        .unwrap();
    assert_eq!(names(&c, ids[0]), ["Sony A7 #1"]);
    assert_eq!(names(&c, ids[1]), ["Sony A7 #2"]);
    let fields = c.snapshot().fields;
    let first = fields.values.iter().find(|v| v.name == "Sony A7 #1");
    let first = first.unwrap().id;
    c.rename_value(first, "Anna's", false).wait().unwrap();
    let later = c.put_photos(folder, vec![photo("c", "1")]).wait().unwrap();
    assert_eq!(names(&c, later[0]), ["Anna's"]);
}
