use super::*;

#[test]
fn groups_of_the_user_work_like_all_others() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..6 {
        write_photo(&photos.join(format!("{i}.jpg")), 60 + i, 1 + i as u32 % 2);
    }
    fs::copy(photos.join("2.jpg"), photos.join("copy.jpg")).unwrap();
    let data = dir.path().join("data");
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("the import", |ui| {
        ui.scene.base.len() == 6 && ui.scene.copies.contains(&2) && ui.progress.is_idle()
    });
    let copied = ui.scene.copies.iter().position(|n| *n == 2).unwrap();
    let copied = ui.scene.photo_id(copied);
    let other = |ui: &Ui, n: usize| {
        let ids = (0..ui.scene.base.len()).map(|i| ui.scene.photo_id(i));
        ids.filter(|id| *id != copied).nth(n).unwrap()
    };
    let (a, b) = (other(&ui, 0), other(&ui, 1));
    ui.engine.assign(vec![copied, a], "Group", "Rome");
    ui.engine.assign(vec![a, b], "Group", "Best of");
    ui.engine.assign(vec![copied], "Person", "Anna");
    ui.engine.assign(vec![copied], "Rating", "★★★★");
    ui.until("the values", |ui| {
        ui.scene
            .marks
            .get(&copied)
            .is_some_and(|mark| mark.stars == 4)
    });
    let fields = ui.scene.snapshot.fields.clone();
    let person = fields
        .fields
        .iter()
        .find(|f| f.name == "Person")
        .unwrap()
        .id;
    let mut preferences = ui.preferences.clone().unwrap();
    preferences.criteria = vec![Criterion::Field(fields::GROUP), Criterion::Field(person)];
    ui.engine.set_preferences(preferences.clone());
    let sizes = |ui: &Ui, depth: u8| -> Vec<(String, u32)> {
        let groups = ui.scene.layout.groups.iter().zip(&ui.scene.labels);
        groups
            .filter(|(group, _)| group.depth == depth)
            .map(|(group, label)| (label.clone(), group.count))
            .collect()
    };
    ui.until("groups", |ui| ui.scene.criteria == preferences.criteria);
    let expected = [("Best of", 2), ("Rome", 2), ("No group", 3)];
    let expected = expected.map(|(name, count)| (name.to_owned(), count));
    assert_eq!(sizes(&ui, 1), expected);
    assert_eq!(ui.scene.layout.groups[0].count, 6, "each photo counts once");
    assert_eq!(ui.scene.base.len(), 7, "one is in two groups");
    let inside: Vec<String> = sizes(&ui, 2).into_iter().map(|(name, _)| name).collect();
    assert_eq!(inside, ["No person", "Anna", "No person", "No person"]);

    // The copy takes over when the file that was shown is gone.
    ui.engine.locate(copied);
    ui.until("the path", |ui| ui.located.contains_key(&copied));
    fs::remove_file(&ui.located[&copied]).unwrap();
    ui.engine.rescan();
    ui.until("the copy", |ui| ui.scene.copies.iter().all(|n| *n == 1));
    assert_eq!(sizes(&ui, 1), expected);
    let index = (0..7).find(|&i| ui.scene.values(i).len() == 3).unwrap();
    assert_ne!(ui.scene.photo_id(index), copied);

    // Everything is still there after a restart.
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until("the start", |ui| ui.scene.base.len() == 7);
    assert_eq!(sizes(&ui, 1), expected);
    // Without its last value, a field is no longer there to group by.
    let anna = fields.values.iter().find(|v| v.name == "Anna").unwrap().id;
    ui.engine.remove_value(anna);
    ui.until("one criterion", |ui| ui.scene.criteria.len() == 1);
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn photos_are_grouped_by_where_they_were_taken() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    photos_of_a_journey(&photos);
    let before = listing(&photos);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(5);
    let city = [Criterion::Location(Level::City)];
    group_by(&mut ui, &city);
    let expected = [
        ("Berlin", 2),
        ("Paris", 1),
        ("Sydney", 1),
        ("Unknown place", 1),
    ];
    assert_eq!(sizes(&ui.scene, 1), expected);
    // One level inside another.
    let nested = [Level::Continent, Level::Country].map(Criterion::Location);
    group_by(&mut ui, &nested);
    let expected = [("Europe", 3), ("Oceania", 1), ("Unknown place", 1)];
    assert_eq!(sizes(&ui.scene, 1), expected);
    let countries = [
        ("Australia", 1),
        ("France", 1),
        ("Germany", 2),
        ("Unknown place", 1),
    ];
    assert_eq!(sizes(&ui.scene, 2), countries);
    // The same in a view of only some photos.
    let view = View {
        title: "Some".into(),
        photos: ui.scene.snapshot.photos.id.to_vec()[1..3].to_vec(),
        value: None,
        criteria: vec![Criterion::Location(Level::Country)],
    };
    ui.engine.open_view(3, view);
    ui.until("the view", |ui| ui.views.contains_key(&3));
    assert_eq!(sizes(&ui.views[&3], 1), [("France", 1), ("Germany", 1)]);

    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until("the start", |ui| ui.scene.base.len() == 5);
    assert_eq!(ui.scene.criteria, nested);
    assert_eq!(sizes(&ui.scene, 2), countries);
    assert_eq!(listing(&photos), before);
}

#[test]
fn bursts_are_shown_as_one_photo() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    // The same camera: four within seconds, then two alone. Seconds are twice the number.
    for seed in [2, 3, 4, 5, 6, 20, 40] {
        let file = jpeg(&JpegSpec {
            width: 300,
            height: 200,
            seed,
            exif: Some(Exif {
                make: "Test",
                model: "One",
                taken: &format!("2024:06:03 12:00:{seed:02}"),
                orientation: 1,
                gps: None,
                shot: None,
            }),
            ..Default::default()
        });
        fs::create_dir_all(&photos).unwrap();
        fs::write(photos.join(format!("{seed:02}.jpg")), file).unwrap();
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.until("preferences", |ui| ui.preferences.is_some());
    let mut new = ui.preferences.clone().unwrap();
    assert!(new.bursts, "without asking for it");
    new.bursts = false;
    ui.engine.set_preferences(new.clone());
    ui.engine.add_folder(photos.clone());
    ui.until_imported(7);
    assert!(ui.scene.bursts.is_empty());
    let whole = ui.scene.layout.groups[0].radius;
    new.bursts = true;
    ui.engine.set_preferences(new.clone());
    ui.until("bursts", |ui| ui.scene.base.len() == 3);
    let radius = ui.scene.layout.groups[0].radius;
    assert!(radius < whole * 0.85, "a hole is left: {radius} of {whole}");
    let ids = ui.scene.snapshot.photos.id.to_vec();
    let shots: Vec<_> = ui.scene.bursts.values().cloned().collect();
    assert_eq!(shots, [ids[..5].to_vec()]);
    assert!(
        ui.scene.bursts.contains_key(&ids[2]),
        "the middle one, not the largest"
    );
    // The one the user likes is on top, whatever its size.
    ui.engine.assign(vec![ids[3]], fields::FLAG, fields::PICKED);
    ui.until("the picked one", |ui| ui.scene.bursts.contains_key(&ids[3]));
    ui.engine
        .assign(vec![ids[3]], fields::FLAG, fields::REJECTED);
    ui.until("the middle", |ui| ui.scene.bursts.contains_key(&ids[2]));
    // Without the middle one, one beside it.
    ui.engine
        .assign(vec![ids[2]], fields::FLAG, fields::REJECTED);
    ui.until("the next", |ui| ui.scene.bursts.contains_key(&ids[1]));
    assert_eq!(ui.scene.marks[&ids[3]].picked, Some(false), "one flag only");
    new.bursts = false;
    ui.engine.set_preferences(new);
    ui.until("all", |ui| ui.scene.base.len() == 7);
}

#[test]
fn trips_are_groups_and_can_have_keywords() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for day in 1..=9 {
        let at = match day {
            6 => Some(PARIS),
            7 => None,
            8 => Some(PARIS),
            _ => Some(KREUZBERG),
        };
        write_photo_at(&photos.join(format!("{day}.jpg")), day as u64, day, at);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(9);
    group_by(&mut ui, &[Criterion::Trip]);
    let expected = [("Not on a trip", 6), ("Paris, June 2024", 3)];
    assert_eq!(sizes(&ui.scene, 1), expected);
    let trip = ui.scene.labels.iter().position(|l| l.starts_with("Paris"));
    let thing = ui.scene.thing(trip.unwrap() as u32).unwrap();
    ui.engine.tag(thing, "Honeymoon");
    group_by(&mut ui, &[Criterion::Day]);
    ui.engine.search("honeymoon");
    ui.until("the trip", |ui| ui.scene.base.len() == 3);
    assert_eq!(ui.scene.criteria, [Criterion::Day], "grouped as before");
}

#[test]
fn groups_stay_where_the_user_remembers_them() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    // Every second day.
    for i in 0..12 {
        write_photo(&photos.join(format!("{i}.jpg")), 200 + i, 1 + 2 * i as u32);
    }
    let places = |ui: &Ui| -> HashMap<PhotoId, (f32, f32)> {
        let scene = &ui.scene;
        let photos = scene.layout.photos.iter().enumerate();
        photos
            .map(|(i, p)| (scene.photo_id(i), (p.x, p.y)))
            .collect()
    };
    let moved = |old: &HashMap<PhotoId, (f32, f32)>, new: &HashMap<PhotoId, (f32, f32)>| {
        let distance = old
            .iter()
            .map(|(id, (x, y))| (new[id].0 - x).hypot(new[id].1 - y));
        distance.fold(0.0, f32::max)
    };
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(12);
    let before = places(&ui);
    drop(ui);
    // A photo from between the others, found after a restart.
    write_photo(&photos.join("new.jpg"), 300, 2);
    let mut ui = Ui::start(&data);
    ui.until("the start", |ui| ui.scene.base.len() >= 12);
    ui.until_imported(13);
    let after = places(&ui);
    let radius = ui.scene.layout.groups[0].radius as f32;
    assert!(
        moved(&before, &after) < 0.25 * radius,
        "{before:?} {after:?}"
    );

    // Hiding a folder and showing it again brings everything back.
    let folder = ui.scene.snapshot.folders[0].id;
    ui.engine.set_folder_enabled(folder, false);
    ui.until("nothing", |ui| ui.scene.base.is_empty());
    ui.engine.set_folder_enabled(folder, true);
    ui.until("all", |ui| ui.scene.base.len() == 13);
    assert!(moved(&after, &places(&ui)) < 0.01 * radius);
}

#[test]
fn another_spacing_keeps_the_arrangement_and_can_be_undone() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    for i in 0..24 {
        write_photo(&photos.join(format!("{i}.jpg")), 200 + i, 1 + i as u32 / 3);
    }
    let places = |ui: &Ui| -> HashMap<PhotoId, (f32, f32)> {
        let photos = ui.scene.layout.photos.iter().enumerate();
        photos
            .map(|(i, p)| (ui.scene.photo_id(i), (p.x, p.y)))
            .collect()
    };
    let set = |ui: &mut Ui, spacing: u8| {
        let new = Preferences {
            spacing,
            ..Default::default()
        };
        ui.engine.set_preferences(new);
        ui.until("the spacing", |ui| ui.scene.spacing == spacing);
        (places(ui), ui.scene.layout.groups[0].radius as f32)
    };
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(24);
    let (usual, wide) = set(&mut ui, 100);
    let (close, narrow) = set(&mut ui, 65);
    assert!(narrow < wide, "{narrow} {wide}");
    // Groups are where they were, seen as a whole.
    for (id, (x, y)) in &usual {
        let away = (close[id].0 / narrow - x / wide).hypot(close[id].1 / narrow - y / wide);
        assert!(away < 0.4, "{away}");
    }
    set(&mut ui, 80);
    assert_eq!(set(&mut ui, 100).0, usual);
    assert_eq!(set(&mut ui, 65).0, close);
    drop(ui);
    // It is remembered, with all places.
    let mut ui = Ui::start(&data);
    ui.until("the start", |ui| ui.scene.base.len() == 24);
    assert_eq!(ui.scene.spacing, 65);
    assert_eq!(places(&ui), close);
}

#[test]
fn groups_are_inside_other_groups() {
    use memories_engine::{group_path, groups_around};
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for seed in 0..8 {
        write_photo(&photos.join(format!("{seed}.jpg")), seed, 1 + seed as u32);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos);
    ui.until("the import", |ui| ui.progress.thumbs_done == 8);
    ui.until_imported(8);
    let ids: Vec<PhotoId> = ui.scene.snapshot.photos.id.to_vec();
    ui.engine
        .assign(ids[..2].to_vec(), "Group", "Conventions/Magfest");
    ui.engine
        .assign(ids[2..5].to_vec(), "Group", "Anime Boston");
    ui.engine.assign(ids[5..6].to_vec(), "Group", "Conventions");
    let id = |ui: &Ui, name: &str| {
        let fields = &ui.scene.snapshot.fields;
        fields.with_name(fields::GROUP, name).map(|value| value.id)
    };
    ui.until("the groups", |ui| id(ui, "Anime Boston").is_some());
    let boston = id(&ui, "Anime Boston").unwrap();
    ui.engine.nest(boston, Some("Conventions"));
    let year = [Criterion::Field(fields::GROUP), Criterion::Year];
    let mut new = ui.preferences.clone().unwrap();
    new.criteria = year.to_vec();
    ui.engine.set_preferences(new);
    let tree = |ui: &Ui| -> Vec<String> {
        let groups = ui.scene.layout.groups.iter().zip(&ui.scene.labels);
        let shown = groups.filter(|(group, _)| !group.alone);
        shown
            .map(|(group, label)| format!("{} {label} {}", group.depth, group.count))
            .collect()
    };
    ui.until("the inner groups", |ui| {
        ui.scene.labels.contains(&"Anime Boston 2024".into())
    });
    let mut found = tree(&ui);
    found.sort();
    let mut expected = [
        "0 All photos 8",
        "1 Conventions 6",
        "2 Anime Boston 3",
        "2 Magfest 2",
        "2 Others 1",
        "3 Anime Boston 2024 3",
        "3 Magfest 2024 2",
        "3 Conventions 2024 1",
        "1 No group 2",
        "3 2024 2",
    ];
    expected.sort();
    assert_eq!(found, expected);
    // A group inside of its place, and the search for the outer one.
    let groups = &ui.scene.layout.groups;
    for group in groups.iter().filter(|group| group.depth > 1) {
        let outer = &groups[group.parent as usize];
        let far = (group.x - outer.x).hypot(group.y - outer.y);
        assert!(far + group.radius <= outer.radius * 1.0001);
    }
    ui.engine.search("group:conventions");
    ui.until("all conventions", |ui| ui.scene.base.len() == 6);
    ui.engine.search("");
    ui.until("everything", |ui| ui.scene.base.len() == 8);

    // It cannot go around itself.
    let outer = id(&ui, "Conventions").unwrap();
    ui.engine.nest(outer, Some("Magfest"));
    ui.until("the reason", |ui| !ui.problems.is_empty());
    ui.problems.clear();
    // One more around both, and then the middle one goes.
    ui.engine.nest(outer, Some("Travel"));
    ui.until("three steps", |ui| {
        ui.scene.labels.contains(&"Travel".into())
    });
    let way = |ui: &Ui, name: &str| {
        let around = groups_around(&ui.scene.snapshot.fields, fields::GROUP);
        group_path(&around, id(ui, name).unwrap()).len()
    };
    assert_eq!(way(&ui, "Magfest"), 3);
    ui.engine.remove_value(outer);
    ui.until("it is gone", |ui| id(ui, "Conventions").is_none());
    assert_eq!((way(&ui, "Magfest"), way(&ui, "Anime Boston")), (2, 2));
    ui.engine.undo();
    ui.until("it is back", |ui| id(ui, "Conventions").is_some());
    assert_eq!(way(&ui, "Magfest"), 3);
    ui.engine.nest(boston, None);
    ui.until("outside", |ui| way(ui, "Anime Boston") == 1);
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn merged_groups_are_changed_after_a_backup() {
    use memories_engine::Step;
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..3 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1 + i as u32);
    }
    let data = dir.path().join("data");
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos);
    ui.until_imported(3);
    let ids: Vec<PhotoId> = (0..3).map(|i| ui.scene.photo_id(i)).collect();
    ui.engine.assign(ids[..2].to_vec(), "Group", "Rome");
    ui.engine.assign(ids[1..].to_vec(), "Group", "Italy");
    let value = |ui: &Ui, name: &str| {
        let fields = &ui.scene.snapshot.fields;
        let found = fields.with_name(fields::GROUP, name);
        found.map(|value| (value.id, value.photos.len()))
    };
    ui.until("the groups", |ui| {
        value(ui, "Rome").is_some() && value(ui, "Italy").is_some()
    });
    let (rome, italy) = (
        value(&ui, "Rome").unwrap().0,
        value(&ui, "Italy").unwrap().0,
    );
    let backups = || {
        let files = fs::read_dir(data.join("backups"))
            .into_iter()
            .flatten()
            .flatten();
        let names = files.map(|file| file.file_name().into_string().unwrap());
        names.filter(|name| name.contains("before-merge")).count()
    };
    ui.engine.change_merges(vec![Step::Merge(italy, rome)]);
    ui.until("one group", |ui| {
        value(ui, "Rome").is_some_and(|(_, n)| n == 3)
    });
    assert_eq!((value(&ui, "Italy"), backups()), (None, 1));
    // One step that is not possible, so none is done.
    ui.engine
        .change_merges(vec![Step::Separate(italy), Step::Separate(rome)]);
    ui.until("the refusal", |ui| !ui.problems.is_empty());
    assert_eq!(value(&ui, "Italy"), None);
    // A backup is not possible, so nothing is done either.
    ui.problems.clear();
    fs::remove_dir_all(data.join("backups")).unwrap();
    fs::write(data.join("backups"), b"in the way").unwrap();
    ui.engine.change_merges(vec![Step::Separate(italy)]);
    ui.until("the refusal", |ui| !ui.problems.is_empty());
    assert_eq!(value(&ui, "Italy"), None);
    fs::remove_file(data.join("backups")).unwrap();
    ui.engine.change_merges(vec![Step::Separate(italy)]);
    ui.until("two groups", |ui| value(ui, "Italy").is_some());
    assert_eq!(value(&ui, "Italy"), Some((italy, 2)));
    assert_eq!(value(&ui, "Rome"), Some((rome, 2)));
}

#[test]
fn a_device_is_grouped_under_the_name_that_the_user_gave_it() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    fs::create_dir_all(&photos).unwrap();
    for seed in [2, 20, 40] {
        let file = jpeg(&JpegSpec {
            width: 300,
            height: 200,
            seed,
            exif: Some(Exif {
                make: "Test",
                model: "One",
                taken: &format!("2024:06:03 12:00:{seed:02}"),
                orientation: 1,
                gps: None,
                shot: None,
            }),
            ..Default::default()
        });
        fs::write(photos.join(format!("{seed:02}.jpg")), file).unwrap();
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.until("preferences", |ui| ui.preferences.is_some());
    ui.engine.add_folder(photos);
    ui.until_imported(3);
    group_by(&mut ui, &[Criterion::Device]);
    assert_eq!(sizes(&ui.scene, 1), [("Test One", 3)]);
    let ids = ui.scene.snapshot.photos.id.to_vec();
    ui.engine
        .assign(ids[..2].to_vec(), fields::DEVICE_NAME, "My phone");
    let named = [("My phone", 2), ("Test One", 1)];
    ui.until("the name", |ui| sizes(&ui.scene, 1) == named);

    // The group under the name can have a keyword like any other.
    let groups = ui.scene.layout.groups.iter().zip(&ui.scene.labels);
    let mut groups = groups
        .zip(0..)
        .filter(|((_, name), _)| *name == "My phone");
    let (_, group) = groups.next().unwrap();
    ui.engine.tag(ui.scene.thing(group).unwrap(), "Holiday");
    ui.until("the keyword", |ui| {
        let tagged = (0..3).filter(|&i| !ui.scene.keywords(i).is_empty());
        let tagged: Vec<_> = tagged.map(|i| ui.scene.photo_id(i)).collect();
        tagged.len() == 2 && tagged.iter().all(|id| ids[..2].contains(id))
    });
    assert_eq!(ui.problems, Vec::<String>::new());
}
