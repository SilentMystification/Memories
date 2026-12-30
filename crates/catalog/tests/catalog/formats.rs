//! What the user has told about photos has to survive every new version of the program: groups,
//! groups inside groups, merged ones, people and their faces.
//!
//! `formats` has a library of each format that was ever released, as the program of that time
//! has written it. **They never change.** The format of now has one too. When the format gets a
//! new number, write the library of the new one with
//!
//! ```text
//! cargo test -p memories-catalog --test catalog a_library_is_written -- --ignored
//! ```
//!
//! and check below what is new in it. After a release with it, it goes into `RELEASED`.

use memories_catalog::*;
use memories_core::*;
use rusqlite::types::ValueRef;
use rusqlite::Connection;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Released formats, of which there has to be a library, and a sum over its text. If an upgrade
/// breaks something, the program is wrong and not the library.
const RELEASED: [(i64, u64); 11] = [
    (14, 0x73003ca0b731719e),
    (20, 0xecb2f0dd10d0fe93),
    (23, 0x02eaa2fc2d514650),
    (27, 0x36341a4a81414e04),
    (28, 0x508ef615bef54c15),
    (29, 0x77af43642f846d43),
    (30, 0x20faace7616375b2),
    (31, 0x45421d8f0b9437a2),
    (32, 0x5f8c5ecb7bca85f2),
    (33, 0xae0beb1ea5054359),
    (34, 0xe74a1edca9491884),
];

/// FNV-1a.
fn sum(text: &str) -> u64 {
    let bytes = text.bytes().filter(|byte| *byte != b'\r');
    bytes.fold(0xcbf2_9ce4_8422_2325, |sum, byte| {
        (sum ^ byte as u64).wrapping_mul(0x100_0000_01b3)
    })
}

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/formats")
}

/// Fills a library with one of everything. Used for the format of now only; the older ones were
/// made by the same steps with the program of their time, as far as it had them.
fn fill(path: &Path) {
    let c = Catalog::open(path).unwrap();
    let folder = c.add_folder("/photos".into()).wait().unwrap();
    let photo = |name: &str| NewPhoto {
        serial: (name == "a").then(|| "123".into()),
        path: format!("{name}.jpg"),
        raw: None,
        file_size: 1000 + name.as_bytes()[0] as u64,
        modified: 5,
        taken: Some(1_700_000_000 + name.as_bytes()[0] as i64 * 1000),
        device: Some("Sony A7".into()),
        location: None,
        width: 600,
        height: 400,
        shot: Default::default(),
        lens: (name == "a").then(|| "Old 50mm".into()),
        caption: None,
        duration: 0,
    };
    let names = ["a", "b", "c", "d", "e", "f"];
    let ids = c
        .put_photos(folder, names.iter().map(|n| photo(n)).collect())
        .wait()
        .unwrap();
    let assign = |photos: &[usize], field: &str, value: &str| {
        c.assign(photos.iter().map(|i| ids[*i]).collect(), field, value)
            .wait()
            .unwrap()
    };
    let magfest = assign(&[0, 1], "Group", "Magfest");
    assign(&[2], "Group", "Anime Boston");
    assign(&[3, 4], "Group", "Beach");
    assign(&[0, 3], "Person", "Anna");
    assign(&[1], "Person", "Bob");
    assign(&[0, 5], "Keyword", "Sunset");
    assign(&[0], "Stars", "5");
    assign(&[1], "Flag", "Picked");
    let boston = c
        .snapshot()
        .fields
        .with_name(fields::GROUP, "Anime Boston")
        .unwrap()
        .id;
    for value in [magfest, boston] {
        let thing = Thing::Group(vec![Clause {
            by: By::Field(fields::GROUP),
            key: value.into(),
        }]);
        c.tag(thing, "Group", "Conventions").wait().unwrap();
    }
    c.tag(Thing::Search("stars:5 beach".into()), "Group", "Best")
        .wait()
        .unwrap();
    c.save_setting("theme".into(), "Paper".into())
        .wait()
        .unwrap();
    c.save_slots("day".into(), vec![(ids[1], 0, 7)])
        .wait()
        .unwrap();

    let edit = Edit {
        turns: 1,
        crop: [10, 20, 60000, 60000],
        ..Default::default()
    };
    c.set_edits(vec![(ids[2], edit)]).wait().unwrap();

    let batch = Batch {
        number: 1,
        at: 1_700_000_500,
        came: Came::Copied,
    };
    let more = c
        .import_photos(folder, vec![photo("g")], batch)
        .wait()
        .unwrap();
    let _ = more;
    c.finish_imports(1_700_000_900).wait().unwrap();

    c.color_value(magfest, 3).wait().unwrap();
    c.emblem_value(magfest, 5).wait().unwrap();
    c.set_trip(boston, Some(trip())).wait().unwrap();

    let rome = Fact {
        place: Some(ROME),
        ..Default::default()
    };
    c.set_facts(vec![(ids[3], rome)]).wait().unwrap();

    c.tell_same(ids[0], ids[1], Some(false)).wait().unwrap();

    c.set_notes(vec![(ids[4], Some("A note".into()))])
        .wait()
        .unwrap();

    // Two groups become one, and remember it.
    let party = assign(&[4, 5], "Group", "Party");
    let beach = c
        .snapshot()
        .fields
        .with_name(fields::GROUP, "Beach")
        .unwrap()
        .id;
    c.change_merges(vec![Step::Merge(party, beach)])
        .wait()
        .unwrap();
    // The same for two people.
    let annie = assign(&[2], "Person", "Annie");
    let anna = c.snapshot().fields.person("Anna").unwrap().id;
    let bob = c.snapshot().fields.person("Bob").unwrap().id;
    let found = |x| FoundFace {
        rect: [x, 1, 2, 3],
        sure: 90,
    };
    let keys: std::collections::HashMap<_, _> = c
        .unseen_faces(PhotoId(0), 100)
        .unwrap()
        .into_iter()
        .map(|u| (u.photo, u.source_key))
        .collect();
    let looked = vec![
        (ids[0], keys[&ids[0]], vec![found(1), found(2)]),
        (ids[2], keys[&ids[2]], vec![found(3)]),
    ];
    let faces = c.set_faces(looked).wait().unwrap();
    let told = |person, not: Vec<u32>| FaceTold {
        person,
        not: not.into_iter().collect(),
        ..Default::default()
    };
    c.tell_faces(vec![
        (faces[0][0], told(Some(anna), vec![])),
        (faces[0][1], told(None, vec![bob])),
        (faces[1][0], told(Some(annie), vec![])),
    ])
    .wait()
    .unwrap();
    c.change_merges(vec![Step::Merge(annie, anna)])
        .wait()
        .unwrap();
    c.came_from(vec![("/photos/e.jpg".into(), "/card/DCIM".into())])
        .wait()
        .unwrap();
}

const ROME: [i32; 2] = [41_900_000, 12_500_000];

fn trip() -> Trip {
    Trip {
        finest: Some(Finest::State),
        masters: [1, 2].into(),
        asked: Some(PhotoId(5)),
    }
}

/// All of a database as text.
fn dump(path: &Path) -> String {
    let db = Connection::open(path).unwrap();
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    let mut out = String::from("PRAGMA foreign_keys = OFF;\nBEGIN;\n");
    let sql = "SELECT type, name, sql FROM sqlite_schema WHERE sql IS NOT NULL
        AND name NOT LIKE 'sqlite_%' ORDER BY type != 'table', rowid";
    let mut select = db.prepare(sql).unwrap();
    let all = select.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
    let all: Vec<(String, String, String)> = all.unwrap().map(Result::unwrap).collect();
    for (_, _, sql) in all.iter().filter(|(kind, ..)| kind == "table") {
        out += &format!("{sql};\n");
    }
    for (_, name, _) in all.iter().filter(|(kind, ..)| kind == "table") {
        let mut select = db.prepare(&format!("SELECT * FROM \"{name}\"")).unwrap();
        let columns = select.column_count();
        let mut rows = select.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let value = |i| match row.get_ref(i).unwrap() {
                ValueRef::Null => "NULL".into(),
                ValueRef::Integer(n) => n.to_string(),
                ValueRef::Real(n) => format!("{n:?}"),
                ValueRef::Text(text) => {
                    let text = std::str::from_utf8(text).unwrap();
                    format!("'{}'", text.replace('\'', "''"))
                }
                ValueRef::Blob(bytes) => {
                    let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
                    format!("X'{hex}'")
                }
            };
            let values: Vec<String> = (0..columns).map(value).collect();
            out += &format!("INSERT INTO \"{name}\" VALUES({});\n", values.join(","));
        }
    }
    for (_, _, sql) in all.iter().filter(|(kind, ..)| kind != "table") {
        out += &format!("{sql};\n");
    }
    out + &format!("PRAGMA user_version = {version};\nCOMMIT;\n")
}

/// Writes the library of the format of now, or with `MEMORIES_LIBRARY` that of this file, which
/// another version has made.
#[test]
#[ignore = "writes a file of the repository"]
fn a_library_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let own = dir.path().join("c.db");
    let path = std::env::var_os("MEMORIES_LIBRARY").map(PathBuf::from);
    let path = path.unwrap_or_else(|| {
        fill(&own);
        own
    });
    let db = Connection::open(&path).unwrap();
    let format: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    drop(db);
    let to = folder().join(format!("{format}.sql"));
    assert!(
        !to.exists() || !RELEASED.iter().any(|(old, _)| *old == format),
        "{} never changes",
        to.display()
    );
    std::fs::write(to, dump(&path)).unwrap();
}

fn open(sql: &str, path: &Path) -> Catalog {
    let db = Connection::open(path).unwrap();
    db.execute_batch(sql).unwrap();
    db.close().unwrap();
    Catalog::open(path).unwrap()
}

/// The values of a field with the letters of their photos.
fn values(snapshot: &Snapshot, field: &str) -> BTreeMap<String, String> {
    let fields = &snapshot.fields;
    let id = fields
        .fields
        .iter()
        .find(|known| known.name == field)
        .unwrap()
        .id;
    let all = fields.values_of(id).into_iter();
    all.map(|value| (value.name.clone(), letters(&value.photos)))
        .collect()
}

/// The first photo is a.
fn letters(photos: &[PhotoId]) -> String {
    let letters = photos
        .iter()
        .map(|photo| (b'a' + photo.0 as u8 - 1) as char);
    let letters: BTreeSet<char> = letters.collect();
    letters.into_iter().collect()
}

fn check(catalog: &Catalog, format: i64) {
    let snapshot = catalog.snapshot();
    let all = |field: &str, expected: &[(&str, &str)]| {
        let expected = expected.iter().map(|(a, b)| (a.to_string(), b.to_string()));
        assert_eq!(
            values(&snapshot, field),
            expected.collect(),
            "{field} from {format}"
        );
    };
    assert_eq!(snapshot.photos.len(), if format >= 20 { 7 } else { 6 });
    // Groups and their photos.
    let beach = if format >= 26 { "def" } else { "de" };
    let conventions = values(&snapshot, "Group")["Conventions"].clone();
    all(
        "Group",
        &[
            ("Anime Boston", "c"),
            ("Beach", beach),
            ("Best", ""),
            ("Conventions", &conventions),
            ("Magfest", "ab"),
        ],
    );
    let anna = if format >= 26 { "acd" } else { "ad" };
    all("Person", &[("Anna", anna), ("Bob", "b")]);
    all("Keyword", &[("Sunset", "af")]);
    all("Stars", &[("5", "a")]);
    let fields = &snapshot.fields;
    let group = |name| fields.with_name(fields::GROUP, name).unwrap();
    // Groups inside groups, and a saved search.
    let inside = |name| {
        let key = group(name).id.into();
        let by = By::Field(fields::GROUP);
        Thing::Group(vec![Clause { by, key }])
    };
    let things: BTreeSet<String> = group("Conventions")
        .things
        .iter()
        .map(|thing| format!("{thing:?}"))
        .collect();
    let expected = ["Magfest", "Anime Boston"].map(|name| format!("{:?}", inside(name)));
    assert_eq!(things, expected.into_iter().collect());
    let search = Thing::Search("stars:5 beach".into());
    assert_eq!(group("Best").things.to_vec(), [search]);
    assert_eq!(catalog.setting("theme").unwrap().as_deref(), Some("Paper"));
    assert_eq!(catalog.slots("day").unwrap(), [(PhotoId(2), 0, 7)]);
    if format >= 18 {
        assert_eq!(snapshot.photos.edit(PhotoId(3)).turns, 1);
        assert_eq!(
            snapshot.photos.edit(PhotoId(3)).crop,
            [10, 20, 60_000, 60_000]
        );
    }
    if format >= 20 {
        assert_eq!(snapshot.imports.len(), 1);
        assert_eq!(snapshot.imports[0].at, 1_700_000_500);
        assert_eq!(snapshot.imports[0].came, Came::Copied);
        assert_eq!(snapshot.photos.import[6], snapshot.imports[0].id);
    }
    if format >= 21 {
        assert_eq!(group("Magfest").color, 3);
    }
    // Each group has a number of its own, and nothing else has one.
    let numbers = fields
        .values
        .iter()
        .map(|value| (value.field, value.number));
    let (groups, others): (Vec<_>, Vec<_>) =
        numbers.partition(|(field, _)| *field == fields::GROUP);
    let own: BTreeSet<u32> = groups.iter().map(|(_, number)| *number).collect();
    assert!(own.len() == groups.len() && !own.contains(&0), "{groups:?}");
    assert!(others.iter().all(|(_, number)| *number == 0));
    if format >= 33 {
        assert_eq!(group("Magfest").emblem, 5);
    }
    if format >= 36 {
        assert_eq!(group("Anime Boston").trip, Some(trip()));
        assert_eq!(snapshot.photos.location[3], ROME);
    } else if format == 34 {
        // It had one master at most, and never asked.
        let trip = Trip {
            masters: [1].into(),
            asked: Some(PhotoId(7)),
            ..trip()
        };
        assert_eq!(group("Anime Boston").trip, Some(trip));
    }
    if format >= 24 {
        assert_eq!(
            snapshot.photos.notes.get(&PhotoId(5)).unwrap().as_ref(),
            "A note"
        );
    }
    if format >= 26 {
        // What was merged is known, and who came from where.
        let unions = &group("Beach").unions;
        assert_eq!(unions.len(), 1);
        assert_eq!(unions[0].name, "Party");
        let person = |name: &str| fields.person(name).unwrap();
        assert_eq!(person("Anna").unions[0].name, "Annie");
        let people = People::new(fields);
        let faces: Vec<&Face> = snapshot.photos.faces.values().collect();
        assert_eq!(faces.len(), 3);
        let owners: Vec<Option<u32>> = faces.iter().map(|face| people.of(face)).collect();
        assert_eq!(
            owners,
            [Some(person("Anna").id), None, Some(person("Anna").id)]
        );
        assert!(people.is_not(faces[1], person("Bob").id));
    }
    if format >= 30 {
        let origin = snapshot.photos.origins.get(&PhotoId(5));
        assert_eq!(origin.map(|path| &**path), Some("/card/DCIM"));
    }
    if format >= 29 {
        assert_eq!(snapshot.imports[0].ended, Some(1_700_000_900));
    }
}

/// Tables with their columns, and everything else by name.
fn shape(path: &Path) -> BTreeMap<String, BTreeSet<String>> {
    let db = Connection::open(path).unwrap();
    let sql = "SELECT name, type FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'";
    let mut select = db.prepare(sql).unwrap();
    let all = select
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    let all: Vec<(String, String)> = all.map(Result::unwrap).collect();
    let columns = |name: &str| {
        let mut select = db
            .prepare(&format!("PRAGMA table_info(\"{name}\")"))
            .unwrap();
        let all = select.query_map([], |r| {
            let (name, kind): (String, String) = (r.get(1)?, r.get(2)?);
            Ok(format!("{name} {kind}"))
        });
        all.unwrap().map(Result::unwrap).collect()
    };
    all.into_iter()
        .map(|(name, kind)| (format!("{kind} {name}"), columns(&name)))
        .collect()
}

#[test]
fn nothing_that_the_user_said_is_lost_by_an_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let fresh = dir.path().join("fresh.db");
    drop(Catalog::open(&fresh).unwrap());
    let mut seen = Vec::new();
    for entry in std::fs::read_dir(folder()).unwrap().flatten() {
        let name = entry.file_name().into_string().unwrap();
        let Some(format) = name.strip_suffix(".sql") else {
            continue;
        };
        let format: i64 = format.parse().unwrap();
        seen.push(format);
        let path = dir.path().join(format!("{format}.db"));
        let sql = std::fs::read_to_string(entry.path()).unwrap();
        if let Some((_, own)) = RELEASED.iter().find(|(known, _)| *known == format) {
            assert_eq!(
                sum(&sql),
                *own,
                "the library of format {format} was changed"
            );
        }
        let catalog = open(&sql, &path);
        check(&catalog, format);
        let fields = catalog.snapshot().fields.clone();
        drop(catalog);
        // It is the same as a new one, and what is in it fits together.
        assert_eq!(shape(&path), shape(&fresh), "from format {format}");
        let db = Connection::open(&path).unwrap();
        let whole: String = db
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(whole, "ok");
        let mut broken = db.prepare("PRAGMA foreign_key_check").unwrap();
        assert!(!broken.exists([]).unwrap(), "from format {format}");
        drop(broken);
        drop(db);
        // The next start changes nothing more.
        let catalog = Catalog::open(&path).unwrap();
        check(&catalog, format);
        assert_eq!(catalog.snapshot().fields, fields);
        if format >= 26 {
            can_be_separated(&catalog);
        }
    }
    let missing = |format: &i64| !seen.contains(format);
    let released = RELEASED.map(|(format, _)| format);
    let wanted = released.into_iter().chain([Catalog::FORMAT]);
    let missing: Vec<i64> = wanted.filter(missing).collect();
    assert!(
        missing.is_empty(),
        "there is no library of these formats: {missing:?}. See the top of this file"
    );
}

/// Merges from before an upgrade can still be taken back.
fn can_be_separated(catalog: &Catalog) {
    let fields = catalog.snapshot().fields.clone();
    let beach = fields.with_name(fields::GROUP, "Beach").unwrap();
    let anna = fields.person("Anna").unwrap();
    let steps = [beach, anna].map(|value| Step::Separate(value.unions[0].id));
    catalog.change_merges(steps.into()).wait().unwrap();
    let snapshot = catalog.snapshot();
    let groups = values(&snapshot, "Group");
    assert_eq!((&*groups["Beach"], &*groups["Party"]), ("de", "ef"));
    let people = values(&snapshot, "Person");
    assert_eq!((&*people["Anna"], &*people["Annie"]), ("ad", "c"));
    let owner =
        People::new(&snapshot.fields).of(snapshot.photos.faces.values().next_back().unwrap());
    assert_eq!(owner, snapshot.fields.person("Annie").map(|value| value.id));
}
