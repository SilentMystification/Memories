use super::*;

#[test]
fn imports_shows_and_remembers() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    for i in 0..12 {
        write_photo(
            &photos.join(format!("{}/{i:02}.jpg", i % 3)),
            i,
            1 + i as u32 % 4,
        );
    }
    fs::write(photos.join("broken.jpg"), b"\xFF\xD8 not a photo").unwrap();
    let before = listing(&photos);

    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 12);
    ui.until_imported(12);
    assert_eq!(ui.progress.failed, 1);
    assert!(ui.tiny_lines > 0);
    assert_eq!(ui.scene.labels[0], "All photos");
    assert!(ui.scene.labels.contains(&"2024-06-03".to_owned()));

    // Loads what is wanted, including an original larger than any thumbnail.
    let ids: Vec<PhotoId> = (0..12).map(|i| ui.scene.photo_id(i)).collect();
    let size = ThumbSize::new(64).unwrap();
    let mut wants: Vec<Want> = ids
        .iter()
        .map(|&id| want(id, Source::Thumb(size)))
        .collect();
    let first = ui.scene.snapshot.photos.id[0];
    wants.push(want(first, Source::Original(300)));
    ui.engine.want(wants);
    ui.until("images", |ui| {
        ui.thumbs.len() == 12 && ui.originals.len() == 1
    });
    assert_eq!(ui.thumbs[&first].size, size);
    let original = &ui.originals[0];
    // Photo 0 is stored on its side, and turned when it is drawn.
    assert_eq!((original.width, original.height), (300, 200));
    assert_eq!(original.orientation, 6);
    assert!(original.full);

    // A list that was sent before the original was received still names it,
    // which must not decode it again.
    let again = vec![want(first, Source::Original(300))];
    ui.engine.want(again.clone());
    ui.engine.want(again.clone());
    std::thread::sleep(Duration::from_millis(300));
    ui.until("nothing", |_| true);
    assert_eq!(ui.originals.len(), 1);
    // Once it was left out, it can be asked for again.
    ui.engine.want(Vec::new());
    ui.engine.want(again);
    ui.until("the original again", |ui| ui.originals.len() == 2);

    // Grouping by device gives two groups below the root.
    let mut preferences = ui.preferences.clone().unwrap();
    preferences.criteria = vec![Criterion::Device];
    preferences.theme = "Ember".into();
    preferences.system_notices = true;
    preferences.ask_cameras = false;
    preferences.cameras = vec![memories_engine::CameraRule {
        id: "exFAT:12AB".into(),
        name: "SONY".into(),
        always: true,
    }];
    preferences.slides = memories_engine::Slides {
        seconds: 15,
        shuffled: true,
        places: [(None, "DP 1 at 0, 0"), (Some(12), "TV at -1920, 0")]
            .map(|(group, screen)| memories_engine::SlidesPlace {
                group,
                screen: screen.into(),
            })
            .to_vec(),
    };
    preferences.silenced = vec!["import".into(), "The disk is full".into()];
    ui.engine.set_preferences(preferences.clone());
    ui.until("grouping", |ui| ui.scene.criteria == [Criterion::Device]);
    assert_eq!(ui.scene.labels, ["All photos", "Test One", "Test Two"]);
    let positions = ui.scene.layout.photos.clone();
    assert_eq!(ui.problems, Vec::<String>::new());
    drop(ui);
    assert_eq!(listing(&photos), before, "photo files must not change");

    // A second start shows the same without making anything again.
    let mut ui = Ui::start(&data);
    ui.until("scene", |ui| ui.scene.base.len() == 12);
    assert_eq!(ui.preferences, Some(preferences));
    assert_eq!(ui.scene.layout.photos, positions);
    ui.until_imported(12);
    assert_eq!(ui.progress.thumbs_done, 0);
}

#[test]
fn single_files_and_folders_are_shown_where_they_are() {
    let dir = tempfile::tempdir().unwrap();
    let (some, trip) = (dir.path().join("some"), dir.path().join("trip"));
    for i in 0..4 {
        write_photo(&some.join(format!("{i}.jpg")), i, 1);
    }
    write_photo(&some.join("inside/5.jpg"), 5, 1);
    write_photo(&trip.join("6.jpg"), 6, 1);
    let before = listing(dir.path());
    let mut ui = Ui::start(&dir.path().join("data"));
    let into = dir.path().join("library");
    let dropped = vec![some.join("1.jpg"), trip, some.join("2.jpg")];
    ui.engine.bring(dropped, Bring::Reference, into.clone());
    ui.until_imported(3);
    assert!(!into.exists() && ui.brought.is_empty());
    let photos = [some.clone(), dir.path().join("trip")].map(|path| listing(&path));
    assert_eq!(photos.concat(), before);
    // The others beside them are not taken, only what is new in the folder.
    write_photo(&dir.path().join("trip/7.jpg"), 7, 1);
    ui.engine.rescan();
    ui.until_imported(4);
    // Until the whole folder is added.
    ui.engine.add_folder(some.clone());
    ui.until_imported(7);
    // One inside is part of it.
    ui.engine.add_folder(some.join("inside"));
    write_photo(&dir.path().join("trip/8.jpg"), 8, 1);
    ui.engine.rescan();
    ui.until_imported(8);
    assert_eq!(ui.scene.snapshot.folders.len(), 2);
    assert_eq!(ui.scene.snapshot.photos.len(), 8);

    let nothing = vec![dir.path().join("data/catalog.db")];
    ui.engine.bring(nothing, Bring::Reference, into);
    ui.until("the answer", |ui| !ui.problems.is_empty());
}

#[test]
fn photos_are_copied_and_moved_into_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let (from, into) = (dir.path().join("card"), dir.path().join("library"));
    for i in 0..30 {
        write_photo(&from.join(format!("{i}.jpg")), i, 1);
    }
    let before = listing(&from);
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine
        .bring(vec![from.clone()], Bring::Copy, into.clone());
    ui.until("copying", |ui| ui.brought.len() == 1);
    ui.until_imported(30);
    assert_eq!(ui.brought[0].0, Bring::Copy);
    assert_eq!(ui.brought[0].1.photos, 30);
    assert_eq!(listing(&from), before);
    // Where they came from is remembered.
    let origins = &ui.scene.snapshot.photos.origins;
    let from_card = from.to_string_lossy().replace('\\', "/");
    assert_eq!(origins.len(), 30);
    assert!(origins.values().all(|origin| **origin == *from_card));
    let bytes = |files: Vec<(std::path::PathBuf, Vec<u8>)>| -> Vec<Vec<u8>> {
        files.into_iter().map(|(_, bytes)| bytes).collect()
    };
    assert_eq!(bytes(listing(&into.join("card"))), bytes(before));

    // Photos that are shown already are the same ones after they have moved.
    let desk = dir.path().join("desk");
    write_photo(&desk.join("a.jpg"), 40, 2);
    write_photo(&desk.join("b.jpg"), 41, 2);
    ui.engine.add_folder(desk.clone());
    // A photo is only recognized after a move once its thumbnails are made, and
    // the last report of progress may be older than these two.
    ui.until("their thumbnails", |ui| ui.progress.thumbs_done == 32);
    ui.until_imported(32);
    let scene = ui.scene.clone();
    let photos = &scene.snapshot.photos;
    let id = *photos.id.iter().max().unwrap();
    ui.engine.assign(vec![id], "Group", "Desk");
    let marked = |ui: &Ui| {
        let values = &ui.scene.snapshot.fields.values;
        values.iter().any(|v| v.name == "Desk")
    };
    ui.until("the group", marked);
    let files = vec![desk.join("a.jpg"), desk.join("b.jpg")];
    // One request follows the other, and the second finds nothing left.
    ui.engine.bring(files, Bring::Move, into.clone());
    ui.engine
        .bring(vec![desk.clone()], Bring::Move, into.clone());
    ui.until("moving", |ui| ui.brought.len() == 3);
    assert_eq!((ui.brought[1].1.photos, ui.brought[2].1.photos), (2, 0));
    assert!(listing(&desk).is_empty());
    let inside = |ui: &Ui| {
        ui.engine.locate(id);
        let path = ui.located.get(&id);
        path.is_some_and(|path| path.starts_with(dir.path().join("library")))
    };
    ui.until("the new place", inside);
    ui.until_imported(32);
    assert!(marked(&ui));
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

/// A layout lists the photos without thumbnails. Some get theirs before it is ready.
#[test]
fn every_thumbnail_is_made_once() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..200 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1 + i as u32 % 28);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.until("start", |ui| ui.preferences.is_some());
    let mut preferences = ui.preferences.clone().unwrap();
    ui.engine.add_folder(photos);
    // Arranges them all the time.
    let mut spacing = 100;
    let start = Instant::now();
    while ui.scene.base.len() < 200 || !ui.progress.is_idle() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "{:?}",
            ui.progress
        );
        spacing = if spacing == 100 { 110 } else { 100 };
        preferences.spacing = spacing;
        ui.engine.set_preferences(preferences.clone());
        let step = Instant::now();
        ui.until("a moment", |_| step.elapsed().as_millis() >= 5);
    }
    // The last report may be older than the last thumbnail.
    ui.until("all", |ui| ui.progress.thumbs_done >= 200);
    ui.until_imported(200);
    assert_eq!(ui.progress.thumbs_done, 200);
}

#[test]
fn follows_changes_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    for i in 0..3 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1);
    }
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(3);
    let id = ui.scene.snapshot.photos.id[1];

    fs::remove_file(photos.join("0.jpg")).unwrap();
    write_photo(&photos.join("new.jpg"), 9, 2);
    ui.engine.rescan();
    ui.until("changes", |ui| {
        let photos = &ui.scene.snapshot.photos;
        ui.scene.base.len() == 3 && photos.len() == 4 && ui.progress.is_idle()
    });

    let folder = ui.scene.snapshot.folders[0].id;
    ui.engine.set_folder_enabled(folder, false);
    ui.until("hidden", |ui| ui.scene.base.is_empty());
    ui.engine.set_folder_enabled(folder, true);
    ui.until("shown", |ui| ui.scene.base.len() == 3);
    assert!(ui.scene.snapshot.photos.position(id).is_some());

    // The drive disappears: photos stay, marked offline.
    rename(&photos, &dir.path().join("elsewhere"));
    ui.engine.rescan();
    ui.until("offline", |ui| ui.scene.snapshot.folders[0].offline);
    assert_eq!(ui.scene.base.len(), 3);

    let epoch = ui.scene.epoch;
    ui.engine.remove_folder(folder);
    ui.until("removed", |ui| ui.scene.snapshot.folders.is_empty());
    assert!(ui.scene.base.is_empty() && ui.scene.epoch > epoch);
}

#[test]
fn nothing_is_copied_into_a_library_whose_drive_is_away() {
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    write_photo(&disks.at("drawer/Library/1.jpg"), 1, 1);
    write_photo(&dir.path().join("desk/2.jpg"), 2, 1);
    disks.plug("card", "drawer", "E");
    ui.engine.add_folder(disks.at("E/Library"));
    ui.until_imported(1);
    disks.plug("card", "E", "drawer");
    let desk = vec![dir.path().join("desk")];
    ui.engine.bring(desk, Bring::Move, disks.at("E/Library"));
    ui.until("the answer", |ui| !ui.problems.is_empty());
    assert!(!disks.at("E").exists(), "it was made anew");
    assert!(dir.path().join("desk/2.jpg").exists());
}

#[test]
fn a_library_without_photos_and_one_that_becomes_empty() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    fs::create_dir_all(photos.join("empty/deeper")).unwrap();
    fs::write(photos.join("notes.txt"), "no photo").unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.until("the first scene", |ui| ui.scene.epoch > 0);
    // Nothing there to look for, group, undo or compare.
    ui.engine.rescan();
    ui.engine.find_duplicates();
    ui.engine.show_all_photos();
    ui.engine
        .want(vec![want(PhotoId(7), Source::Original(100))]);
    ui.until("no duplicates", |ui| ui.duplicates_found == [0]);

    ui.engine.add_folder(photos.clone());
    ui.until("the folder", |ui| ui.scene.snapshot.folders.len() == 1);
    ui.until_imported(0);
    assert!(!ui.scene.snapshot.folders[0].offline);
    // Twice is the same as once.
    ui.engine.add_folder(photos.clone());
    write_photo(&photos.join("empty/deeper/1.jpg"), 1, 1);
    ui.engine.rescan();
    ui.until_imported(1);
    assert_eq!(ui.scene.snapshot.folders.len(), 1);

    // One of two is deleted, and then the other.
    write_photo(&photos.join("2.jpg"), 2, 1);
    ui.engine.rescan();
    ui.until_imported(2);
    fs::remove_file(photos.join("2.jpg")).unwrap();
    ui.engine.rescan();
    ui.until_imported(1);
    ui.engine.remove_folder(ui.scene.snapshot.folders[0].id);
    ui.until("nothing", |ui| ui.scene.snapshot.folders.is_empty());
    ui.until_imported(0);
    assert_eq!(ui.problems, [""; 0]);
}

#[test]
fn files_of_every_kind_do_no_harm() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    let sized = |name: &str, width, height| {
        let file = jpeg(&JpegSpec {
            width,
            height,
            seed: width as u64 + height as u64,
            ..Default::default()
        });
        fs::create_dir_all(photos.join(name).parent().unwrap()).unwrap();
        fs::write(photos.join(name), &file).unwrap();
        file
    };
    sized("one pixel.jpg", 1, 1);
    sized("line.jpg", 4000, 2);
    sized("tower.jpg", 3, 3000);
    sized("Ünï © 写真 🙂.JPG", 40, 30);
    sized(&format!("{}.jpeg", "n".repeat(200)), 41, 30);
    sized("a/b/c/d/e/f/g/h/i/j/k/l/m/deep.jpg", 42, 30);
    sized("no.extension.but.dots.jpg", 43, 30);
    let whole = sized("whole.jpg", 300, 200);
    let good = 8;
    // Not photos, in spite of their names.
    fs::write(photos.join("empty.jpg"), []).unwrap();
    fs::write(photos.join("text.jpg"), "not a photo at all").unwrap();
    fs::write(photos.join("start.jpg"), &whole[..20]).unwrap();
    fs::write(photos.join("zeros.png"), vec![0; 5000]).unwrap();
    fs::write(photos.join("empty.heic"), []).unwrap();
    fs::write(photos.join("empty.cr2"), []).unwrap();
    fs::write(photos.join("text.nef"), "II*\0\u{8}\0\0\0").unwrap();
    fs::write(photos.join(".hidden.jpg"), &whole).unwrap();
    fs::create_dir(photos.join("folder.jpg")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&photos, photos.join("loop")).unwrap();
        std::os::unix::fs::symlink("nowhere", photos.join("broken.jpg")).unwrap();
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| {
        ui.progress.thumbs_done >= good && ui.progress.is_idle()
    });
    ui.until("rest", |ui| ui.progress.is_idle());
    std::thread::sleep(Duration::from_millis(700));
    ui.until("rest", |ui| ui.progress.is_idle());
    assert_eq!(ui.scene.base.len(), good, "{:?}", ui.progress);
    assert!(ui.progress.failed >= 4, "{:?}", ui.progress);
    for photo in ui.scene.base.iter() {
        let size = [photo.x, photo.y, photo.width, photo.height];
        assert!(size.iter().all(|v| v.is_finite()) && photo.width > 0.0 && photo.height > 0.0);
    }
    // Every one opens.
    let wants = |ui: &Ui| -> Vec<Want> {
        let photos = (0..ui.scene.base.len()).map(|i| ui.scene.photo_id(i));
        photos.map(|id| want(id, Source::Original(8192))).collect()
    };
    ui.engine.want(wants(&ui));
    ui.until("originals", |ui| ui.originals.len() == good);
    assert_eq!(ui.problems, [""; 0]);
}

#[test]
fn folders_inside_each_other_and_changes_during_an_import() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..40 {
        write_photo(&photos.join(format!("{}/{i}.jpg", i % 4)), i, 1);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    // The inner one first, then what is around it.
    ui.engine.add_folder(photos.join("1"));
    ui.until_imported(10);
    let mut inner = ui.scene.snapshot.photos.id.to_vec();
    ui.engine.assign(inner.clone(), "Group", "Inner");
    ui.engine.add_folder(photos.clone());
    ui.until_imported(40);
    // They are still the same photos, with all that is known about them.
    assert_eq!(ui.scene.snapshot.folders.len(), 1);
    let fields = &ui.scene.snapshot.fields;
    let group = fields.values.iter().find(|v| v.name == "Inner").unwrap();
    let mut members = group.photos.to_vec();
    members.sort_unstable();
    inner.sort_unstable();
    assert_eq!(members, inner);
    assert_eq!(
        ui.scene.copies.iter().max(),
        Some(&1),
        "one file was taken for two"
    );
    // Removed and added again before anything can finish.
    for _ in 0..3 {
        for folder in ui.scene.snapshot.folders.iter() {
            ui.engine.remove_folder(folder.id);
        }
        ui.engine.add_folder(photos.clone());
        ui.engine.rescan();
        ui.until("something", |ui| !ui.scene.snapshot.folders.is_empty());
    }
    fs::remove_dir_all(photos.join("3")).unwrap();
    ui.engine.rescan();
    ui.until_imported(30);
    assert_eq!(ui.problems, [""; 0]);
}

#[test]
fn imports_of_nothing_of_the_same_twice_and_of_everything() {
    let dir = tempfile::tempdir().unwrap();
    let [card, into] = ["card", "library"].map(|name| dir.path().join(name));
    let mut ui = Ui::start(&dir.path().join("data"));
    let run = |ui: &mut Ui, paths: Vec<std::path::PathBuf>, how| {
        let before = ui.brought.len();
        ui.engine.bring(paths, how, into.clone());
        ui.until("the import", |ui| ui.brought.len() == before + 1);
        ui.brought.last().unwrap().1.clone()
    };
    for how in [Bring::Copy, Bring::Move] {
        assert_eq!(run(&mut ui, Vec::new(), how), Brought::default());
        fs::create_dir_all(card.join("empty")).unwrap();
        fs::write(card.join("notes.txt"), "hello").unwrap();
        let result = run(&mut ui, vec![card.clone()], how);
        assert_eq!((result.photos, result.failed, result.others), (0, 0, 1));
        // Gone in the meantime, for example with its card.
        let result = run(&mut ui, vec![dir.path().join("gone.jpg")], how);
        assert_eq!((result.photos, result.failed), (0, 1), "{result:?}");
        assert!(result.error.is_some());
    }
    // A folder, one inside it, a file in both, and all of it again.
    for i in 0..6 {
        write_photo(&card.join(format!("{}/{i}.jpg", i % 2)), i, 1);
    }
    let all = vec![
        card.clone(),
        card.join("1"),
        card.join("1/1.jpg"),
        card.clone(),
    ];
    let result = run(&mut ui, all.clone(), Bring::Copy);
    assert_eq!((result.photos, result.failed), (6, 0), "{result:?}");
    assert_eq!(listing(&into).len(), 6, "{:?}", listing(&into).len());
    let result = run(&mut ui, all, Bring::Move);
    assert_eq!((result.photos, result.known, result.failed), (0, 6, 0));
    assert_eq!(listing(&into).len(), 6);
    assert!(card.join("notes.txt").exists() && !card.join("1/1.jpg").exists());
    ui.until_imported(6);
    // The library into itself, and a folder that the library is in.
    let result = run(&mut ui, vec![into.clone()], Bring::Move);
    assert_eq!((result.photos, result.failed), (0, 0));
    write_photo(&dir.path().join("outside.jpg"), 9, 1);
    let result = run(&mut ui, vec![dir.path().to_owned()], Bring::Copy);
    assert_eq!((result.photos, result.failed), (1, 0), "{result:?}");
    ui.until_imported(7);
    assert_eq!(ui.problems, [""; 0]);
}

/// Whatever the user does, one photo is there once: on the disk and on the screen.
#[test]
fn no_way_leads_to_duplicates() {
    let dir = tempfile::tempdir().unwrap();
    let [card, renamed, into] = ["card", "card of June", "library"].map(|n| dir.path().join(n));
    for i in 0..5 {
        write_photo(&card.join(format!("{i}.jpg")), i, 1);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine
        .bring(vec![card.clone()], Bring::Copy, into.clone());
    // At once again from a folder with another name, before anything is known about
    // the first ones. And once more later.
    ui.until("the first import", |ui| ui.brought.len() == 1);
    rename(&card, &renamed);
    for (i, photo) in fs::read_dir(&renamed).unwrap().flatten().enumerate() {
        fs::rename(photo.path(), renamed.join(format!("other {i}.jpg"))).unwrap();
    }
    write_photo(&renamed.join("new.jpg"), 7, 1);
    ui.until_imported(5);
    ui.engine
        .bring(vec![renamed.clone()], Bring::Copy, into.clone());
    ui.until("the second import", |ui| ui.brought.len() == 2);
    ui.until_imported(6);
    ui.engine
        .bring(vec![renamed.clone()], Bring::Move, into.clone());
    ui.until("the third import", |ui| ui.brought.len() == 3);
    let counts: Vec<_> = ui
        .brought
        .iter()
        .map(|(_, b)| (b.photos, b.known))
        .collect();
    assert_eq!(counts, [(5, 0), (1, 5), (0, 6)]);
    assert!(listing(&renamed).is_empty());
    assert_eq!(listing(&into).len(), 6);

    // The same folder in other words.
    ui.engine.add_folder(into.join("card/../card"));
    ui.engine.add_folder(into.join("card"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&into, dir.path().join("link")).unwrap();
        ui.engine.add_folder(dir.path().join("link"));
    }
    #[cfg(windows)]
    ui.engine
        .add_folder(into.to_string_lossy().to_uppercase().into());
    ui.engine.rescan();
    std::thread::sleep(Duration::from_millis(500));
    ui.until_imported(6);
    assert_eq!(
        ui.scene.snapshot.folders.len(),
        1,
        "{:?}",
        ui.scene.snapshot.folders
    );
    assert_eq!(ui.scene.snapshot.photos.len(), 6);
    assert_eq!(ui.scene.copies, [1; 6]);
    assert_eq!(ui.problems, [""; 0]);
}

#[test]
fn moving_goes_on_after_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let (data, card, into) = (
        dir.path().join("data"),
        dir.path().join("card"),
        dir.path().join("photos"),
    );
    for seed in 0..12 {
        write_photo(&card.join(format!("{seed}.jpg")), seed, 1);
    }
    let gone = dir.path().join("single.jpg");
    let process = std::process::id() + 1;
    // Three are there, one of them still under both names, and one is half there.
    fs::create_dir_all(into.join("card")).unwrap();
    for seed in 0..3 {
        let name = format!("{seed}.jpg");
        fs::copy(card.join(&name), into.join("card").join(&name)).unwrap();
        if seed > 0 {
            fs::remove_file(card.join(&name)).unwrap();
        }
    }
    let half = into
        .join("card")
        .join(format!(".memories-{process}-5.part"));
    fs::write(&half, b"half of it").unwrap();
    let text = format!(
        "move {process}\ninto {}\nfrom {}\nfrom {}\n",
        into.display(),
        card.display(),
        gone.display()
    );
    leave_unfinished(&data, &text);
    let mut ui = Ui::start(&data);
    ui.until("the rest", |ui| !ui.brought.is_empty());
    assert_eq!(ui.resumed, [[1, 0]]);
    let (how, result) = &ui.brought[0];
    assert_eq!((*how, result.photos, result.known), (Bring::Move, 9, 1));
    assert_eq!(result.failed, 0, "{:?}", result.error);
    ui.until_imported(12);
    assert!(!half.exists());
    assert_eq!(fs::read_dir(into.join("card")).unwrap().count(), 12);
    assert_eq!(fs::read_dir(&card).unwrap().count(), 0);
    drop(ui);
    // Done, so the next start does nothing.
    assert!(!data.join("unfinished.txt").exists());
    let mut ui = Ui::start(&data);
    ui.until_imported(12);
    assert!(ui.resumed.is_empty() && ui.brought.is_empty());
}

#[test]
fn copying_from_a_card_goes_on_after_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let (data, card, into) = (
        dir.path().join("data"),
        dir.path().join("card/DCIM"),
        dir.path().join("photos"),
    );
    for seed in 0..5 {
        write_photo(&card.join(format!("{seed}.jpg")), seed, 1);
    }
    fs::create_dir_all(&into).unwrap();
    let before = listing(&card);
    let process = std::process::id() + 1;
    let (to, from) = (into.display(), card.display());
    let text = format!("camera {process}\ninto {to}\nfrom {from}\n");
    leave_unfinished(&data, &text);
    let mut ui = Ui::start(&data);
    ui.until("the rest", |ui| !ui.brought.is_empty());
    assert_eq!(ui.resumed, [[1, 0]]);
    let (how, result) = &ui.brought[0];
    assert_eq!((*how, result.photos), (Bring::Camera, 5));
    assert_eq!(result.failed, 0, "{:?}", result.error);
    ui.until_imported(5);
    assert_eq!(listing(&card), before);
    drop(ui);
    assert!(!data.join("unfinished.txt").exists());

    // The card was taken out: this is told, and not tried at every start.
    leave_unfinished(&data, &text);
    fs::remove_dir_all(dir.path().join("card")).unwrap();
    let mut ui = Ui::start(&data);
    ui.until("the news", |ui| !ui.problems.is_empty());
    assert!(ui.problems[0].contains("not there"), "{:?}", ui.problems);
    ui.until("the end of it", |_| !data.join("unfinished.txt").exists());
    assert!(ui.brought.is_empty());
    ui.until_imported(5);
    drop(ui);
    assert!(!data.join("unfinished.txt").exists());
}

#[test]
fn closing_in_the_middle_loses_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (data, card) = (dir.path().join("data"), dir.path().join("card"));
    for seed in 0..150 {
        write_photo(&card.join(format!("{seed}.jpg")), seed, 1);
    }
    let into = dir.path().join("photos");
    fs::create_dir(&into).unwrap();
    let ui = Ui::start(&data);
    ui.engine
        .bring(vec![card.clone()], Bring::Copy, into.clone());
    // As soon as the first of them are there.
    let start = Instant::now();
    let copied = || fs::read_dir(into.join("card")).map_or(0, |all| all.count());
    while copied() == 0 {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until_imported(150);
    let names: Vec<String> = fs::read_dir(into.join("card"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 150, "no copy of a copy, and no leftovers");
    assert!(names.iter().all(|name| !name.contains('(')));
}

#[test]
fn an_import_without_its_target_does_not_go_on() {
    let dir = tempfile::tempdir().unwrap();
    let (data, card) = (dir.path().join("data"), dir.path().join("card"));
    write_photo(&card.join("a.jpg"), 1, 1);
    // As if its disk was not connected.
    let into = dir.path().join("disk/photos");
    let text = format!("move 1\ninto {}\nfrom {}\n", into.display(), card.display());
    leave_unfinished(&data, &text);
    let mut ui = Ui::start(&data);
    ui.until("the reason", |ui| !ui.problems.is_empty());
    assert!(ui.problems[0].contains("interrupted"), "{:?}", ui.problems);
    assert!(card.join("a.jpg").exists() && !into.exists());
}

#[test]
fn what_the_user_looks_at_is_made_first() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    const COUNT: u64 = 500;
    for seed in 0..COUNT {
        write_photo(&photos.join(format!("{seed:03}.jpg")), seed, 1);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos);
    ui.until("all photos", |ui| ui.scene.base.len() == COUNT as usize);
    let left = |ui: &Ui| ui.progress.thumbs_left;
    ui.until("the start", |ui| {
        left(ui) > 0 || ui.progress.thumbs_done > 0
    });
    // The whole library, in any order, and then some of it. The last ones that are
    // asked for come first.
    let want = |photo: PhotoId, rank| Want {
        photo,
        source: Source::Thumb(ThumbSize::MIN),
        rank,
        near: false,
    };
    let ids: Vec<PhotoId> = ui.scene.snapshot.photos.id.iter().copied().collect();
    let all = ids.iter().map(|&photo| want(photo, 5)).collect();
    ui.engine.want(all);
    let some: Vec<PhotoId> = ids.iter().rev().take(20).copied().collect();
    ui.engine
        .want(some.iter().map(|&photo| want(photo, 1)).collect());
    ui.until("those", |ui| {
        some.iter().all(|photo| ui.thumbs.contains_key(photo))
    });
    let done = ui.progress.thumbs_done;
    assert!(done < COUNT as usize * 3 / 4, "{done} were made before");
    ui.until("the rest", |ui| ui.progress.thumbs_done >= COUNT as usize);
    ui.until("the end", |ui| ui.progress.is_idle());
    assert_eq!(ui.progress.thumbs_done, COUNT as usize, "none twice");
}

#[test]
fn thumbnails_come_from_the_small_picture_in_the_file() {
    use memories_testkit::photo::{mpo, Views};
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    fs::create_dir(&photos).unwrap();
    let sized = |seed, width, height| {
        jpeg(&JpegSpec {
            width,
            height,
            seed,
            ..Default::default()
        })
    };
    // Another picture, so that the test can tell which was used.
    let (own, other) = (sized(3, 2700, 1800), sized(9, 1620, 1080));
    let cropped = sized(3, 2400, 1600);
    let files = [
        ("a.jpg", mpo(&[own.clone(), other.clone()], Views::Smaller)),
        // As after a crop by a program that kept the list.
        (
            "b.jpg",
            mpo(&[cropped.clone(), sized(9, 1920, 1080)], Views::Smaller),
        ),
    ];
    for (name, file) in &files {
        fs::write(photos.join(name), file).unwrap();
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("the thumbnails", |ui| ui.progress.thumbs_done == 2);
    ui.until_imported(2);
    let size = ThumbSize::new(256).unwrap();
    let scene = ui.scene.clone();
    let id = |width| {
        let found = (0..2).find(|&index| scene.photo_size(index).0 == width);
        scene.photo_id(found.unwrap())
    };
    let [a, b] = [2700, 2400].map(id);
    ui.engine
        .want([a, b].map(|id| want(id, Source::Thumb(size))).to_vec());
    ui.until("images", |ui| ui.thumbs.len() == 2);
    let expect = |file: &[u8]| {
        let image = memories_codec::image::decode(file).unwrap();
        image.shrunk(256, ui.thumbs[&a].height)
    };
    let (own, other, cropped) = (expect(&own), expect(&other), expect(&cropped));
    for (id, right, wrong) in [(a, &other, &own), (b, &cropped, &other)] {
        let thumb = &ui.thumbs[&id];
        let shown = memories_codec::bc1::decode(&thumb.bc1, thumb.width, thumb.height);
        let far = |image| memories_duplicates::difference(&shown, image).0;
        assert!(
            far(right) * 3.0 < far(wrong),
            "{} {}",
            far(right),
            far(wrong)
        );
    }
    // The photo itself is what opens.
    ui.engine.want(vec![want(a, Source::Original(2700))]);
    ui.until("the photo", |ui| !ui.originals.is_empty());
    assert_eq!(
        (ui.originals[0].width, ui.originals[0].height),
        (2700, 1800)
    );
}

#[test]
fn each_import_has_a_number_that_can_be_searched_for() {
    use memories_engine::{Came, Import};
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    write_photo(&photos.join("a/0.jpg"), 0, 1);
    write_photo(&photos.join("b/1.jpg"), 1, 2);
    let mut ui = Ui::start(&data);
    // Two folders at once are one import.
    ui.engine.add_folder(photos.join("a"));
    ui.engine.add_folder(photos.join("b"));
    ui.until("the import", |ui| ui.progress.thumbs_done == 2);
    ui.until_imported(2);
    let all = |ui: &Ui| -> Vec<Import> { ui.scene.snapshot.imports.to_vec() };
    assert_eq!(all(&ui).len(), 1);
    assert_eq!((all(&ui)[0].id, all(&ui)[0].came), (1, Came::Added));
    assert_eq!(ui.scene.snapshot.photos.import.to_vec(), [1, 1]);

    // Copied into the library.
    let (from, into) = (dir.path().join("card"), dir.path().join("library"));
    write_photo(&from.join("2.jpg"), 2, 3);
    ui.engine.bring(vec![from], Bring::Copy, into);
    ui.until("the copy", |ui| ui.scene.snapshot.photos.import.len() == 3);
    ui.until_imported(3);
    assert_eq!(all(&ui)[1].came, Came::Copied);

    // Found later, and a changed file stays where it was.
    std::thread::sleep(Duration::from_millis(1100));
    write_photo(&photos.join("a/3.jpg"), 3, 4);
    write_photo(&photos.join("a/0.jpg"), 5, 4);
    ui.engine.rescan();
    ui.until("the new one", |ui| ui.scene.snapshot.imports.len() == 3);
    ui.until_imported(4);
    let imports = ui.scene.snapshot.photos.import.to_vec();
    assert_eq!(imports, [1, 1, 2, 3]);
    assert_eq!(all(&ui)[2].came, Came::Found);

    for (text, count) in [
        ("import:1", 2),
        ("import:2..3", 2),
        ("import:last", 1),
        ("import:none", 0),
        ("import:1999", 0),
        ("import:2020..", 4),
    ] {
        ui.engine.search(text);
        ui.until(text, |ui| ui.scene.search == text);
        assert_eq!(ui.scene.base.len(), count, "{text}");
    }
    ui.engine.search("");
    ui.until("all", |ui| ui.scene.search.is_empty());
    group_by(&mut ui, &[Criterion::Import]);
    ui.until("the groups", |ui| ui.scene.labels.len() == 4);
    assert!(ui.scene.labels[1..]
        .iter()
        .all(|label| label.starts_with("Import ")));
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until_imported(4);
    assert_eq!(ui.scene.snapshot.photos.import.to_vec(), imports);
}

#[test]
fn an_import_is_shown_by_camera_and_the_user_adds_what_is_missing() {
    use memories_engine::{overview, Telling};
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    for seed in 0..5 {
        write_photo(&photos.join(format!("{seed}.jpg")), seed, 1 + seed as u32);
    }
    // Scanned slides say nothing at all.
    for (seed, (width, height)) in (10..).zip([(320, 180), (180, 320), (240, 240)]) {
        let file = jpeg(&JpegSpec {
            width,
            height,
            seed,
            ..Default::default()
        });
        fs::write(photos.join(format!("slide {seed}.jpg")), file).unwrap();
    }
    let before = listing(&photos);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("the import", |ui| ui.progress.thumbs_done == 8);
    ui.until_imported(8);
    let groups = |ui: &Ui| overview(&ui.scene.snapshot, 1);
    let all = groups(&ui);
    let sizes: Vec<_> = all.iter().map(|group| group.photos.len()).collect();
    assert_eq!(sizes, [3, 3, 2]);
    assert_eq!(
        (&all[0].camera, all[0].taken, all[0].undated),
        (&None, None, 3)
    );
    assert_eq!(all[1].camera.as_ref().unwrap().1, "Test One");
    assert_eq!(
        (all[1].undated, all[1].told, &all[1].kinds[..]),
        (0, 0, &["JPG"][..])
    );
    let [first, last] = all[1].taken.unwrap();
    assert_eq!((last - first) / 86_400, 4);

    // Matched to a camera that is known, and to a date.
    let slides = all[0].photos.clone();
    let same = Telling::Camera(Some("Test Two".into()));
    ui.engine.tell(slides.clone(), same);
    ui.until("the camera", |ui| groups(ui).len() == 2);
    let all = groups(&ui);
    assert_eq!(
        (all[0].photos.len(), all[0].told, all[0].undated),
        (5, 3, 3)
    );
    assert_eq!(
        ui.scene.snapshot.devices.len(),
        2,
        "no other one with that name"
    );
    let start = memories_engine::parse_time("1998-07-04 12:00", 0).unwrap();
    ui.engine.tell(slides.clone(), Telling::Taken(Some(start)));
    ui.until("the date", |ui| groups(ui)[0].undated == 0);
    let taken = |ui: &Ui| -> Vec<i64> {
        let photos = &ui.scene.snapshot.photos;
        slides
            .iter()
            .map(|id| photos.taken[photos.position(*id).unwrap()])
            .collect()
    };
    assert_eq!(
        taken(&ui),
        [start, start + 60, start + 120],
        "in their order"
    );
    ui.engine.search("1998");
    ui.until("the slides", |ui| ui.scene.base.len() == 3);
    ui.engine.search("");
    ui.until("all", |ui| ui.scene.base.len() == 8);

    ui.engine.undo();
    ui.until("without a date", |ui| groups(ui)[0].undated == 3);
    ui.engine.undo();
    ui.until("without a camera", |ui| groups(ui).len() == 3);
    ui.engine.redo();
    ui.until("with it again", |ui| groups(ui).len() == 2);
    // A new name, and back to what the files say.
    ui.engine.tell(
        slides.clone(),
        Telling::Camera(Some(" Slide scanner ".into())),
    );
    let named = |ui: &Ui| {
        groups(ui)
            .iter()
            .any(|g| g.camera.as_ref().is_some_and(|c| c.1 == "Slide scanner"))
    };
    ui.until("the new name", |ui| named(ui));
    ui.engine.tell(slides, Telling::Camera(None));
    ui.until("nothing", |ui| groups(ui)[0].camera.is_none());
    assert_eq!(listing(&photos), before, "the files stay as they were");
}

#[test]
fn cameras_are_offered_once_and_copied_as_the_user_said() {
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    let library = dir.path().join("library");
    let card = |i: u64| disks.at(&format!("drawer/DCIM/100MSDCF/DSC{i:05}.jpg"));
    for i in 1..4 {
        write_photo(&card(i), i, 1);
    }
    ui.engine.watch_space(library.clone());
    ui.until("preferences", |ui| ui.preferences.is_some());
    disks.plug("card", "drawer", "e");
    ui.until("the question", |ui| ui.cameras.len() == 1);
    let (camera, count) = ui.cameras[0].clone();
    assert_eq!((camera.name.as_str(), count), ("Disk card", 3));
    let mut as_there = ui.preferences.clone().unwrap();
    as_there.folders = memories_engine::ImportFolders::Same;
    ui.engine.set_preferences(as_there.clone());
    let before = listing(&disks.at("e/DCIM/100MSDCF"));
    ui.engine
        .bring(camera.folders.clone(), Bring::Camera, library.clone());
    ui.until_imported(3);
    ui.until("the news", |ui| ui.brought.len() == 1);
    assert_eq!(ui.brought[0].1.photos, 3);
    assert_eq!(listing(&disks.at("e/DCIM/100MSDCF")), before);

    // It goes, and comes back without anything new: no question.
    disks.plug("card", "e", "drawer");
    ui.until("it is gone", |ui| ui.cameras.is_empty());
    disks.plug("card", "drawer", "f");
    let start = Instant::now();
    ui.until("a while", |_| start.elapsed() > Duration::from_secs(8));
    assert!(ui.cameras.is_empty());
    disks.plug("card", "f", "drawer");
    ui.until("a while", |_| start.elapsed() > Duration::from_secs(12));

    // From now on always. What was removed from the library does not come back.
    let copy = library.join("DCIM/100MSDCF/DSC00001.jpg");
    fs::remove_file(&copy).unwrap();
    write_photo(&card(9), 9, 1);
    let mut preferences = as_there;
    preferences.cameras = vec![memories_engine::CameraRule {
        id: "card".into(),
        name: "Mine".into(),
        always: true,
    }];
    ui.engine.set_preferences(preferences.clone());
    disks.plug("card", "drawer", "g");
    ui.until("copied by itself", |ui| ui.brought.len() == 2);
    assert_eq!(ui.brought[1].1.photos, 1);
    assert!(!copy.exists() && library.join("DCIM/100MSDCF/DSC00009.jpg").exists());
    assert!(ui.cameras.is_empty());

    // By date, as usual.
    preferences.folders = Default::default();
    ui.engine.set_preferences(preferences.clone());
    disks.plug("card", "g", "drawer");
    write_photo(&card(10), 10, 1);
    // Until it is noticed that it is gone.
    let start = Instant::now();
    ui.until("a while", |_| start.elapsed() > Duration::from_secs(4));
    disks.plug("card", "drawer", "g");
    ui.until("copied by itself again", |ui| ui.brought.len() == 3);
    let names: Vec<String> = listing(&library)
        .into_iter()
        .map(|(path, _)| path.to_string_lossy().replace('\\', "/"))
        .collect();
    let new = names.iter().find(|name| name.ends_with("DSC00010.jpg"));
    let folders: Vec<&str> = new.unwrap().rsplit('/').skip(1).take(2).collect();
    assert!(folders[0].starts_with(folders[1]), "{names:?}");
    assert_eq!((folders[0].len(), folders[1].len()), (10, 4));

    // Another one is ignored.
    write_photo(&disks.at("drawer2/DCIM/a.jpg"), 20, 1);
    preferences.cameras[0].id = "phone".into();
    preferences.cameras[0].always = false;
    ui.engine.set_preferences(preferences);
    disks.plug("phone", "drawer2", "h");
    let start = Instant::now();
    ui.until("a while", |_| start.elapsed() > Duration::from_secs(8));
    assert!(ui.cameras.is_empty() && ui.brought.len() == 3);
}

#[test]
fn the_photos_of_a_phone_are_offered_and_copied_once() {
    use std::sync::atomic::Ordering::SeqCst;
    let dir = tempfile::tempdir().unwrap();
    let on_it = dir.path().join("on the phone");
    for i in 1..3 {
        write_photo(&on_it.join(format!("IMG_{i}.jpg")), i, 1);
    }
    let library = dir.path().join("library");
    let phone = Arc::new(Pretend {
        photos: on_it.clone(),
        there: true.into(),
    });
    let (sender, woken) = channel();
    let waker = Arc::new(move || {
        let _ = sender.send(());
    });
    let data = dir.path().join("data");
    let engine = Engine::with_phones(data.clone(), phone.clone(), waker);
    let mut ui = Ui::with_engine(engine, woken);
    ui.engine.watch_space(library.clone());
    ui.until("the question", |ui| ui.cameras.len() == 1);
    let (camera, count) = ui.cameras[0].clone();
    assert_eq!((camera.name.as_str(), count), ("A phone", 2));
    let before = listing(&on_it);
    ui.engine
        .bring(camera.folders.clone(), Bring::Camera, library.clone());
    ui.until_imported(2);
    ui.until("the news", |ui| ui.brought.len() == 1);
    assert_eq!(ui.brought[0].1.photos, 2);
    assert_eq!(listing(&on_it), before);
    // They are known as photos of this phone.
    let fields = &ui.scene.snapshot.fields;
    let phones = fields.values.iter().find(|value| value.name == "A phone");
    assert_eq!(phones.map(|value| value.photos.len()), Some(2));
    // Our own copies on the way are gone.
    let waiting = camera.folders[0].join("100APPLE");
    assert_eq!(fs::read_dir(waiting).unwrap().count(), 0);

    // It goes, and comes back without anything new: no question.
    phone.there.store(false, SeqCst);
    ui.until("it is gone", |ui| ui.cameras.is_empty());
    phone.there.store(true, SeqCst);
    let start = Instant::now();
    ui.until("a while", |_| start.elapsed() > Duration::from_secs(8));
    assert!(ui.cameras.is_empty(), "{:?}", ui.cameras);
    // Looked for by hand, it is there with nothing new on it.
    ui.engine.find_devices();
    ui.until("the devices", |ui| ui.devices.is_some());
    let found: Vec<_> = ui.devices.iter().flatten().collect();
    let found: Vec<_> = found
        .iter()
        .map(|(c, new)| (c.name.as_str(), *new))
        .collect();
    assert_eq!(found, [("A phone", 0)]);
}

/// More than one batch, begun by a process that has ended.
#[test]
fn a_phone_goes_on_after_a_crash() {
    use std::sync::atomic::AtomicBool;
    let dir = tempfile::tempdir().unwrap();
    let (data, on_it) = (dir.path().join("data"), dir.path().join("phone"));
    let library = dir.path().join("photos");
    fs::create_dir_all(&library).unwrap();
    for seed in 0..205 {
        write_photo(&on_it.join(format!("IMG_{seed:04}.jpg")), seed, 1);
    }
    let phone = Arc::new(Pretend {
        photos: on_it.clone(),
        there: AtomicBool::new(true),
    });
    let start = || {
        let (sender, woken) = channel();
        let waker = Arc::new(move || {
            let _ = sender.send(());
        });
        let engine = Engine::with_phones(data.clone(), phone.clone(), waker);
        Ui::with_engine(engine, woken)
    };
    let mut ui = start();
    ui.engine.find_devices();
    ui.until("the devices", |ui| ui.devices.is_some());
    let waits = ui.devices.as_ref().unwrap()[0].0.folders[0].clone();
    drop(ui);
    let process = std::process::id() + 1;
    let (to, from) = (library.display(), waits.display());
    leave_unfinished(
        &data,
        &format!("camera {process}\ninto {to}\nfrom {from}\n"),
    );

    let mut ui = start();
    ui.until("all of it", |ui| !ui.brought.is_empty());
    assert_eq!(ui.resumed, [[1, 0]]);
    let result = &ui.brought[0].1;
    assert_eq!(
        (result.photos, result.failed),
        (205, 0),
        "{:?}",
        result.error
    );
    ui.until_imported(205);
    assert_eq!(ui.brought.len(), 1, "told once, not for each batch");
    assert_eq!(fs::read_dir(waits.join("100APPLE")).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&on_it).unwrap().count(), 205);
    drop(ui);
    assert!(!data.join("unfinished.txt").exists());
}
