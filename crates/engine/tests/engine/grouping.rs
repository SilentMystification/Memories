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
    // Each photo has the color of the group that it is shown in, also the one that is in two.
    let shown = (0..ui.scene.base.len()).map(|i| {
        let color = ui.scene.base[i].slot_of_group();
        let group = ui.scene.group_of_photo(i);
        let own = group.and_then(|id| ui.scene.snapshot.fields.value(id));
        assert_eq!(color, own.map_or(0, memories_engine::group_slot) as u32);
        (own.map_or("", |own| &own.name), ui.scene.photo_id(i))
    });
    let mut shown: Vec<(&str, PhotoId)> = shown.filter(|(name, _)| !name.is_empty()).collect();
    shown.sort_unstable();
    let mut colored = vec![
        ("Best of", a),
        ("Best of", b),
        ("Rome", a),
        ("Rome", copied),
    ];
    colored.sort_unstable();
    assert_eq!(shown, colored);
    let known = |(id, count): &(u32, u32)| {
        let value = ui.scene.snapshot.fields.value(*id).unwrap();
        (value.name.clone(), *count)
    };
    let key: Vec<(String, u32)> = ui.scene.colored.iter().map(known).collect();
    assert_eq!(key, [("Rome".to_owned(), 2), ("Best of".to_owned(), 2)]);

    // A search for whatever is in a group shows all groups, however photos are grouped.
    group_by(&mut ui, &[Criterion::Year]);
    ui.engine.search("has:group:");
    ui.until("all in groups", |ui| ui.scene.search == "has:group:");
    // As before, but nothing for photos without a group.
    assert_eq!(sizes(&ui, 1), expected[..2]);
    let shown = (ui.scene.layout.groups[0].count, ui.scene.base.len());
    assert_eq!(shown, (3, 4), "one is in two groups");
    ui.engine.search("");
    ui.until("the usual groups", |ui| {
        ui.scene.criteria == [Criterion::Year] && ui.scene.base.len() == 6
    });
    group_by(&mut ui, &preferences.criteria);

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
fn trips_are_what_the_user_made_and_can_have_keywords() {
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
    // Days far from home are none by themselves.
    group_by(&mut ui, &[Criterion::Trip]);
    assert_eq!(sizes(&ui.scene, 1), [("Not on a trip", 9)]);
    let ids: Vec<PhotoId> = ui.scene.snapshot.photos.id.to_vec();
    ui.engine.assign(ids[5..8].to_vec(), "Group", "Paris");
    let paris = |ui: &Ui| {
        let fields = &ui.scene.snapshot.fields;
        fields.with_name(fields::GROUP, "Paris").map(|v| v.id)
    };
    ui.until("the group", |ui| paris(ui).is_some());
    let trip = memories_engine::Trip::default();
    ui.engine.set_trip(paris(&ui).unwrap(), Some(trip));
    ui.until("the trip", |ui| ui.scene.labels.len() == 3);
    let expected = [("Not on a trip", 6), ("Paris", 3)];
    assert_eq!(sizes(&ui.scene, 1), expected);
    let trip = ui.scene.labels.iter().position(|l| l.starts_with("Paris"));
    let thing = ui.scene.thing(trip.unwrap() as u32).unwrap();
    ui.engine.tag(thing, "Honeymoon");
    group_by(&mut ui, &[Criterion::Day]);
    ui.engine.search("honeymoon");
    ui.until("the trip", |ui| ui.scene.base.len() == 3);
    assert_eq!(ui.scene.criteria, [Criterion::Day], "grouped as before");

    // What finds the same photos leaves them where they are, and nothing is drawn anew.
    let before = ui.scene.clone();
    ui.engine.search("honeym");
    ui.until("the same", |ui| ui.scene.search == "honeym");
    assert!(Arc::ptr_eq(&ui.scene.base, &before.base));
    assert_eq!(ui.scene.number, before.number);
    // A star is seen, and moves nothing.
    ui.engine.assign(vec![ids[6]], "Rating", "★★★");
    ui.until("the star", |ui| ui.scene.glowing.len() == 1);
    assert!(Arc::ptr_eq(&ui.scene.layout, &before.layout));
    assert!(ui.scene.changed.is_some());
    // Other groups or other photos do.
    group_by(&mut ui, &[Criterion::Year]);
    assert_eq!((ui.scene.labels.len(), ui.scene.base.len()), (2, 3));
    ui.engine.assign(vec![ids[0]], "Group", "Paris");
    ui.until("one more", |ui| ui.scene.base.len() == 4);
}

#[test]
fn a_trip_guesses_places_and_corrects_a_clock() {
    use memories_engine::{Telling, TripPlace, NO_DEVICE};
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for day in 1..=4 {
        let at = (day % 2 == 1).then_some(PARIS);
        write_photo_at(&photos.join(format!("{day}.jpg")), day as u64, day, at);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(4);
    let ids: Vec<PhotoId> = ui.scene.snapshot.photos.id.to_vec();
    let trip = |ui: &Ui| {
        let fields = &ui.scene.snapshot.fields;
        fields.with_name(fields::GROUP, "Paris").map(|v| v.id)
    };
    ui.engine.assign(ids[..3].to_vec(), "Group", "Paris");
    ui.until("the group", |ui| trip(ui).is_some());
    let value = trip(&ui).unwrap();
    assert!(ui.scene.trip(value).is_none(), "an ordinary group");
    // The places come at once, although no file has changed.
    ui.engine.add_to_trip(Vec::new(), "Paris");
    ui.until("the guess", |ui| {
        ui.scene.snapshot.photos.guessed.len() == 1
    });
    ui.engine.add_to_trip(ids[3..].to_vec(), "Paris");
    ui.until("the other one", |ui| {
        ui.scene.snapshot.photos.guessed.len() == 2
    });
    ui.engine.search("is:guessed");
    ui.until("both", |ui| ui.scene.base.len() == 2);
    ui.engine.search("");
    ui.until("all", |ui| ui.scene.base.len() == 4);

    // Its clock was wrong during the trip.
    let device = ui.scene.snapshot.photos.device[0];
    assert_ne!(device, NO_DEVICE);
    let taken = ui.scene.snapshot.photos.taken[0];
    for hours in [1, 2] {
        ui.engine.move_trip_clock(value, device, 3600);
        ui.until("the clock", |ui| {
            ui.scene.snapshot.photos.taken[0] == taken + hours * 3600
        });
    }
    assert_eq!(ui.scene.trip(value).unwrap().devices[0].shift, Some(7200));
    ui.engine.undo();
    ui.until("one step back", |ui| {
        ui.scene.snapshot.photos.taken[0] == taken + 3600
    });

    // The user knows better where one of them was taken, and can take it back.
    let tell = |at| Telling::Place(at);
    ui.engine.tell(
        vec![ids[1]],
        tell(Some(KREUZBERG.map(|v| (v * 1e6) as i32))),
    );
    ui.until("the place", |ui| {
        ui.scene.snapshot.photos.guessed.len() == 1
    });
    let about = ui.scene.trip(value).unwrap();
    assert!(about.parts.iter().any(|p| p.place == TripPlace::Told));
    ui.engine.tell(vec![ids[1]], tell(None));
    ui.until("the guess", |ui| {
        ui.scene.snapshot.photos.guessed.len() == 2
    });

    // Later photos of the same days are offered, until the user has decided.
    let at = photos.join("new.jpg");
    write_photo_at(&at, 9, 2, None);
    ui.engine.add_folder(photos.clone());
    ui.until("the offer", |ui| ui.scene.later.len() == 1);
    let new = ui.scene.later[0].1.clone();
    assert_eq!((ui.scene.later[0].0, new.len()), (value, 1));
    ui.engine.add_to_trip(new.clone(), "Paris");
    ui.until("no offer", |ui| ui.scene.later.is_empty());
    // One that was taken out is not offered again.
    ui.engine.unassign(new, value);
    ui.until("four again", |ui| ui.scene.trip(value).unwrap().photos == 4);
    assert!(ui.scene.later.is_empty());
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
    // Not while another one is written there. A virus scanner can still read the last one.
    ui.settle();
    rename(&data.join("backups"), &data.join("old backups"));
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
    let mut groups = groups.zip(0..).filter(|((_, name), _)| *name == "My phone");
    let (_, group) = groups.next().unwrap();
    ui.engine.tag(ui.scene.thing(group).unwrap(), "Holiday");
    ui.until("the keyword", |ui| {
        let tagged = (0..3).filter(|&i| !ui.scene.keywords(i).is_empty());
        let tagged: Vec<_> = tagged.map(|i| ui.scene.photo_id(i)).collect();
        tagged.len() == 2 && tagged.iter().all(|id| ids[..2].contains(id))
    });
    assert_eq!(ui.problems, Vec::<String>::new());
}
