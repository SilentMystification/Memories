//! How the database finds what is asked for. With millions of photos, a query that looks
//! at all of them is only fine if it is rare.

use super::*;
use crate::{By, Clause, Clock, Given, Step, Thing};
use memories_core::Edit;
use rusqlite::trace::{TraceEvent, TraceEventCodes};
use std::collections::BTreeSet;

type Seen = Arc<Mutex<BTreeSet<String>>>;

fn listen(db: &mut Connection, seen: &Seen) {
    let seen = seen.clone();
    let note = move |event: TraceEvent<'_>| {
        if let TraceEvent::Stmt(statement, _) = event {
            seen.lock().unwrap().insert(statement.sql().to_string());
        }
    };
    db.trace_v2(TraceEventCodes::SQLITE_TRACE_STMT, Some(note))
        .unwrap();
}

fn photo(path: &str) -> NewPhoto {
    NewPhoto {
        serial: None,
        path: path.into(),
        raw: Some(RawFile {
            path: format!("{path}.nef"),
            file_size: 3,
            modified: 4,
        }),
        file_size: 1000,
        modified: 5,
        taken: None,
        device: Some("Camera".into()),
        location: None,
        width: 6,
        height: 4,
        duration: 0,
        shot: Default::default(),
        lens: None,
        caption: None,
    }
}

/// Everything that a catalog can do.
fn use_all(c: &Catalog) {
    let (a, b) = (c.add_folder("/a".into()), c.add_folder("/b".into()));
    let (a, b) = (a.wait().unwrap(), b.wait().unwrap());
    c.add_files("/c".into(), vec!["1".into()]).wait().unwrap();
    c.add_files("/c".into(), vec!["2".into()]).wait().unwrap();
    let ids = c
        .put_photos(a, vec![photo("1"), photo("2")])
        .wait()
        .unwrap();
    c.put_photos(b, vec![photo("3")]).wait().unwrap();
    c.set_folder_enabled(a, true).wait().unwrap();
    c.set_folder_offline(a, false).wait().unwrap();
    c.set_folder_volume(a, None).wait().unwrap();
    c.follow_volume(a, "/x".into()).wait().unwrap();
    c.move_folder(a, "/y".into()).wait().unwrap();
    let key = c.snapshot().photos.source_key[0];
    let raw = photo("1").raw.unwrap();
    c.set_hashes(vec![(ids[0], key, [1; 16])]).wait().unwrap();
    c.set_raw_hash(ids[0], raw.clone(), [1; 16]).wait().unwrap();
    c.attach_raw(vec![(ids[0], [1; 16], b, raw)])
        .wait()
        .unwrap();
    c.set_fingerprints(vec![(ids[0], 5)]).wait().unwrap();
    c.set_pictures(vec![ids.clone()]).wait().unwrap();
    let located = Located {
        photo: ids[0],
        source_key: key,
        location: None,
        size: Some((3, 2)),
        shot: Default::default(),
        lens: None,
        caption: None,
    };
    c.set_located(vec![located]).wait().unwrap();
    c.set_conditions(vec![Found {
        photo: ids[0],
        source_key: key,
        before: Condition::Unknown,
        condition: Condition::Good,
    }])
    .wait()
    .unwrap();
    c.save_slots("a".into(), vec![(ids[0], 1, 1)])
        .wait()
        .unwrap();
    c.save_places("a".into(), vec![]).wait().unwrap();
    c.hand_over(vec![(ids[0], ids[1])]).wait().unwrap();
    for (layout, day) in [("a", 1), ("b", 500)] {
        c.use_layouts(vec![layout.into()], day).wait().unwrap();
    }
    c.save_setting("a".into(), "b".into()).wait().unwrap();

    let batch = Batch {
        number: 1,
        at: 5,
        came: crate::Came::Added,
    };
    c.import_photos(a, vec![photo("4")], batch).wait().unwrap();
    c.finish_imports(0).wait().unwrap();
    let fact = crate::Fact {
        device: Some(c.device("New".into()).wait().unwrap()),
        taken: Some(1),
        lens: Some(c.lens("Old 50mm".into()).wait().unwrap()),
        place: Some([1, 2]),
    };
    c.set_facts(vec![(ids[0], fact)]).wait().unwrap();
    c.set_facts(vec![(ids[0], Default::default())])
        .wait()
        .unwrap();
    c.set_possible(vec![(ids[0], ids[1], 60)]).wait().unwrap();
    c.tell_same(ids[0], ids[1], Some(false)).wait().unwrap();
    c.tell_same(ids[0], ids[1], None).wait().unwrap();
    c.set_possible(Vec::new()).wait().unwrap();
    c.set_notes(vec![(ids[0], Some("By the sea".into()))])
        .wait()
        .unwrap();
    c.set_notes(vec![(ids[0], None)]).wait().unwrap();
    let edit = Edit::default().turned(true);
    c.set_edits(vec![(ids[0], edit)]).wait().unwrap();
    c.set_edits(vec![(ids[0], Edit::default())]).wait().unwrap();

    let found = crate::FoundFace {
        rect: [1, 2, 3, 4],
        sure: 90,
    };
    let faces = c.set_faces(vec![(ids[0], 1, vec![found])]).wait().unwrap();
    let told = crate::FaceTold {
        person: Some(1),
        not: [2].into(),
        ignored: false,
    };
    c.tell_faces(vec![(faces[0][0], told)]).wait().unwrap();
    c.set_faces(vec![(ids[0], 1, vec![found])]).wait().unwrap();
    c.tell_faces(vec![(faces[0][0], Default::default())])
        .wait()
        .unwrap();
    c.set_faces(vec![(ids[0], 1, vec![])]).wait().unwrap();
    c.unseen_faces(PhotoId(0), 9).unwrap();
    c.seen_faces().unwrap();
    c.forget_faces(true).wait().unwrap();

    let before = c.snapshot().fields;
    let rome = c.assign(ids.clone(), "Group", "Rome").wait().unwrap();
    let italy = c.assign(ids.clone(), "Group", "Italy").wait().unwrap();
    c.assign(ids.clone(), "Rating", "★").wait().unwrap();
    c.assign(ids.clone(), "Rating", "★★").wait().unwrap();
    let of_rome = Thing::Group(vec![Clause {
        by: By::Field(1),
        key: rome.into(),
    }]);
    let search = Thing::Search("beach".into());
    let sun = c.tag(of_rome.clone(), "Keyword", "Sun").wait().unwrap();
    c.tag(search.clone(), "Keyword", "Sun").wait().unwrap();
    c.untag(search, sun).wait().unwrap();
    c.rename_value(rome, "Roma", false).wait().unwrap();
    c.rename_value(rome, "Italy", true).wait().unwrap();
    c.change_merges(vec![Step::Attribute(italy, ids.clone(), Some(rome))])
        .wait()
        .unwrap();
    c.change_merges(vec![Step::Lead(rome)]).wait().unwrap();
    c.change_merges(vec![Step::Lead(rome)]).wait().unwrap();
    c.change_merges(vec![Step::Separate(rome)]).wait().unwrap();
    c.rename_value(rome, "Italy", true).wait().unwrap();
    c.unassign(ids.clone(), italy).wait().unwrap();
    c.clear(ids.clone(), 2).wait().unwrap();
    let after = c.snapshot().fields;
    c.restore_fields(before).wait().unwrap();
    c.restore_fields(after).wait().unwrap();
    c.remove_value(italy).wait().unwrap();

    let source = c.add_source("/l".into(), true).wait().unwrap();
    c.set_source_roots(source, vec![]).wait().unwrap();
    let given = Given {
        field: "Keyword".into(),
        value: "Dog".into(),
        photos: ids.clone(),
    };
    for given in [vec![given], vec![]] {
        let done = c.apply_source(source, ids.clone(), given, "x".into());
        done.wait().unwrap();
    }
    let clocks = vec![Clock::always(1, 60)];
    c.set_clocks(clocks.into()).wait().unwrap();
    c.original_taken(ids[0]).unwrap();
    c.sources().unwrap();
    c.remove_source(source).wait().unwrap();

    c.places("a").unwrap();
    c.slots("a").unwrap();
    c.setting("a").unwrap();
    c.paths().unwrap();
    c.raw_files(a).unwrap();
    c.same_raw_size(3).unwrap();
    c.unhashed_raw_files(PhotoId(0), 9).unwrap();
    c.unlocated(PhotoId(0), 9).unwrap();
    c.has_raw(ids[0]).unwrap();
    c.raw_path(ids[0]).unwrap();
    c.photo_path(ids[0]).unwrap();
    let files = c.files(a).unwrap();
    c.set_missing(a, files, true).wait().unwrap();
    let known = c.same_size(1000).unwrap().remove(0);
    let link = Relink {
        known,
        folder: b,
        path: "new".into(),
        raw: None,
        modified: 9,
    };
    assert_eq!(c.relink(vec![link]).wait().unwrap(), [true]);
    c.absorb_folder(a, b, "a/".into()).wait().unwrap();
    c.remove_folder(b).wait().unwrap();
}

#[test]
fn few_queries_look_at_all_photos() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.db");
    let catalog = Catalog::open(&path).unwrap();
    let seen = Seen::default();
    let writer = seen.clone();
    let listening = catalog.command(move |w| {
        listen(&mut w.db, &writer);
        Ok(())
    });
    listening.wait().unwrap();
    listen(&mut catalog.reader.lock().unwrap(), &seen);
    use_all(&catalog);
    drop(catalog);

    let db = Connection::open(&path).unwrap();
    let seen = seen.lock().unwrap();
    assert!(seen.len() > 60, "{}", seen.len());
    let tables = [
        "photo",
        "member",
        "slot",
        "edit",
        "place",
        "given_photo",
        "thing",
        "condition",
    ];
    let mut slow = BTreeSet::new();
    for sql in seen.iter() {
        let verb = sql.trim_start().split(' ').next().unwrap();
        if !["SELECT", "INSERT", "UPDATE", "DELETE"].contains(&verb) {
            continue;
        }
        let mut explain = db.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        // A plan does not depend on the values.
        let mut rows = explain.raw_query();
        while let Some(row) = rows.next().unwrap() {
            let step: String = row.get(3).unwrap();
            let mut words = step.split(' ');
            let whole =
                words.next() == Some("SCAN") && words.next().is_some_and(|t| tables.contains(&t));
            if whole || step.contains("TEMP B-TREE") {
                slow.insert(sql.split_whitespace().collect::<Vec<_>>().join(" "));
            }
        }
    }
    // Once for a folder, when a clock was wrong, or when the user searches for the name of a file.
    let rare = [
        "DELETE FROM folder WHERE id = ?1",
        "SELECT id, device, taken FROM photo WHERE taken IS NOT NULL",
        // The table of layouts has a few rows.
        "SELECT id, name FROM layout WHERE used < ?1 AND id NOT IN \
         (SELECT id FROM layout ORDER BY used DESC, id DESC LIMIT ?2)",
        "SELECT id, path FROM photo",
        "SELECT id, raw_path, raw_size, raw_modified FROM photo \
         WHERE raw_folder = ?1 AND raw_path IS NOT NULL AND NOT missing",
        "UPDATE photo SET raw_folder = ?1, raw_path = ?2 || raw_path WHERE raw_folder = ?3",
    ];
    assert_eq!(slow, rare.map(str::to_owned).into());
}
