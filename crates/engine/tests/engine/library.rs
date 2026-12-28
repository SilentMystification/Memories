use super::*;

#[test]
fn everything_works_with_little_memory() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    (0..12).for_each(|i| write_photo(&photos.join(format!("{i}.jpg")), i, 1));
    let mut ui = Ui::start(&dir.path().join("data"));
    let memory = |available: u64| Memory {
        total: 16 << 30,
        available: available << 20,
        app: 0,
    };
    ui.engine.pretend_memory(memory(100));
    ui.until("a shortage", |ui| ui.shortage == Shortage::Severe);
    ui.engine.add_folder(photos);
    ui.until_imported(12);
    let id = ui.scene.snapshot.photos.id[0];
    ui.engine.assign(vec![id], "Rating", "★");
    ui.until("undo is there", |ui| ui.history[0].is_some());
    ui.engine.undo();
    ui.until("it works", |ui| ui.history[0].is_none());
    ui.engine.pretend_memory(memory(9000));
    ui.until("enough", |ui| ui.shortage == Shortage::None);
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

/// What cannot move a photo does not arrange them again.
#[test]
fn photos_are_arranged_again_only_if_they_could_move() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    (0..6).for_each(|i| write_photo(&photos.join(format!("{i}.jpg")), i, 1 + i as u32 % 2));
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(6);
    group_by(&mut ui, &[Criterion::Day]);
    let first = ui.scene.clone();
    let has = |name: &'static str| {
        move |ui: &Ui| {
            let values = &ui.scene.snapshot.fields.values;
            values
                .iter()
                .any(|v| v.name == name && !v.photos.is_empty())
        }
    };
    let ids = first.snapshot.photos.id.iter().copied();
    ui.engine.assign(ids.take(2).collect(), "Keyword", "Dog");
    ui.until("a keyword", has("Dog"));
    assert!(std::sync::Arc::ptr_eq(&first.layout, &ui.scene.layout));

    // Grouped by it, everything has another place, and one more photo changes that.
    let field = ui.scene.snapshot.fields.keywords().unwrap();
    group_by(&mut ui, &[Criterion::Field(field)]);
    assert_eq!(sizes(&ui.scene, 1), [("Dog", 2), ("No keyword", 4)]);
    let id = ui.scene.snapshot.photos.id[3];
    ui.engine.assign(vec![id], "Keyword", "Dog");
    ui.until("three", |ui| {
        sizes(&ui.scene, 1) == [("Dog", 3), ("No keyword", 3)]
    });
    // A photo that comes or goes counts, too.
    group_by(&mut ui, &[Criterion::Day]);
    write_photo(&photos.join("new.jpg"), 50, 1);
    ui.engine.rescan();
    ui.until("the new one", |ui| ui.scene.base.len() == 7);
    fs::remove_file(photos.join("0.jpg")).unwrap();
    ui.engine.rescan();
    ui.until("one less", |ui| ui.scene.base.len() == 6);
}

#[test]
fn there_is_a_backup_each_day_and_one_can_go_back() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    (0..3).for_each(|i| write_photo(&photos.join(format!("{i}.jpg")), i, 1));
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(3);
    ui.until("the first one", |ui| ui.backups.len() == 1);
    drop(ui);

    // Not at each start.
    let second = dir.path().join("other disk/backups");
    let mut ui = Ui::start(&data);
    ui.until_imported(3);
    let ids = ui.scene.snapshot.photos.id.to_vec();
    ui.engine.assign(ids, "Group", "Rome");
    let rome = |ui: &Ui| {
        ui.scene
            .snapshot
            .fields
            .values
            .iter()
            .any(|v| v.name == "Rome")
    };
    ui.until("a group", rome);
    assert_eq!(ui.backups.len(), 1);
    // Their names have seconds.
    std::thread::sleep(Duration::from_millis(1100));
    let mut preferences = ui.preferences.clone().unwrap();
    preferences.backup = Some(second.clone());
    ui.engine.set_preferences(preferences);
    ui.engine.back_up();
    ui.until("another one", |ui| ui.backups.len() == 2);
    let [with, without] = &ui.backups[..] else {
        panic!()
    };
    let (with, without) = (with.path.clone(), without.path.clone());
    let copy = second.join(with.file_name().unwrap());
    assert_eq!(fs::read(&copy).unwrap(), fs::read(&with).unwrap());
    // Not while the library is open.
    assert!(restore_backup(&data, &without).is_err());
    drop(ui);

    restore_backup(&data, &without).unwrap();
    let mut ui = Ui::start(&data);
    ui.until_imported(3);
    assert!(!rome(&ui));
    assert_eq!(ui.progress.thumbs_done, 0, "thumbnails are still good");
    let reasons: Vec<Reason> = ui.backups.iter().map(|b| b.reason).collect();
    assert_eq!(reasons, [Reason::Restore, Reason::Usual, Reason::Usual]);
    drop(ui);
    restore_backup(&data, &copy).unwrap();
    let mut ui = Ui::start(&data);
    ui.until("the group again", rome);
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);

    // A second place for backups that cannot be written to is told of so that it is seen.
    assert!(ui.critical.is_empty(), "{:?}", ui.critical);
    ui.until("the preferences", |ui| ui.preferences.is_some());
    let mut preferences = ui.preferences.clone().unwrap();
    preferences.backup = Some(copy.clone());
    ui.engine.set_preferences(preferences);
    ui.engine.back_up();
    ui.until("the failure", |ui| {
        ui.critical
            .iter()
            .any(|text| text.contains("backup has failed"))
    });
}

#[test]
fn a_view_shows_its_photos_and_follows_changes() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..6 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1 + i as u32 % 2);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(6);
    let ids = ui.scene.snapshot.photos.id.to_vec();
    let view = View {
        title: "Chosen".into(),
        photos: vec![ids[4], ids[1], ids[2]],
        value: None,
        criteria: vec![Criterion::Day],
    };
    ui.engine.open_view(7, view);
    ui.until("the view", |ui| ui.views.contains_key(&7));
    let scene = ui.views[&7].clone();
    let mut shown: Vec<PhotoId> = (0..3).map(|i| scene.photo_id(i)).collect();
    shown.sort_unstable();
    assert_eq!(shown, [ids[1], ids[2], ids[4]]);
    assert_eq!(scene.labels, ["Chosen", "2024-06-01", "2024-06-02"]);
    assert_eq!(ui.scene.base.len(), 6, "the main view is not affected");

    fs::remove_file(photos.join("2.jpg")).unwrap();
    ui.engine.rescan();
    ui.until("the change", |ui| ui.views[&7].base.len() == 2);
    ui.engine.close_view(7);
    ui.until("the main view", |ui| ui.scene.base.len() == 5);
    ui.views.clear();
    fs::remove_file(photos.join("4.jpg")).unwrap();
    ui.engine.rescan();
    ui.until("another change", |ui| ui.scene.base.len() == 4);
    assert!(ui.views.is_empty());
}

/// What was looked at, left and looked at again at once was sometimes never shown.
#[test]
fn an_original_comes_each_time_it_is_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    write_photo(&photos.join("a.jpg"), 1, 1);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos);
    ui.until_imported(1);
    let photo = ui.scene.snapshot.photos.id[0];
    for _ in 0..1000 {
        ui.engine.want(vec![want(photo, Source::Original(300))]);
        ui.until("original", |ui| !ui.originals.is_empty());
        ui.originals.clear();
        ui.engine.want(Vec::new());
    }
}

#[test]
fn a_second_instance_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = Ui::start(dir.path());
    first.until("start", |ui| ui.preferences.is_some());
    let mut second = Ui::start(dir.path());
    second.until("refusal", |ui| !ui.problems.is_empty());
    assert!(second.problems[0].contains("another process"));
}

/// Libraries from before have no locations. They are read when nothing else is to be
/// done, without changing anything else.
#[test]
fn an_older_library_learns_where_its_photos_were_taken() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    photos_of_a_journey(&photos);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 5);
    ui.until_imported(5);
    group_by(&mut ui, &[Criterion::Location(Level::Country)]);
    until_files_are_dated(&mut ui, &photos);
    let known = ui.scene.snapshot.photos.clone();
    drop(ui);

    let db = rusqlite::Connection::open(data.join("catalog.db")).unwrap();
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
    drop(db);
    let before = listing(&photos);
    let mut ui = Ui::start(&data);
    ui.until("the locations", |ui| sizes(&ui.scene, 1).len() == 4);
    until_files_are_dated(&mut ui, &photos);
    let expected = [
        ("Australia", 1),
        ("France", 1),
        ("Germany", 2),
        ("Unknown place", 1),
    ];
    assert_eq!(sizes(&ui.scene, 1), expected);
    // Nobody noted then with which import they came.
    let mut known = memories_catalog::Columns::clone(&known);
    known.import = vec![0; known.len()].into();
    assert_eq!(*ui.scene.snapshot.photos, known);
    assert_eq!(ui.progress.thumbs_done, 0, "nothing is made again");
    assert!(ui.backups.iter().any(|b| b.reason == Reason::Upgrade));
    assert_eq!(listing(&photos), before);
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

/// The files are made now, the pictures in them were taken long before.
#[test]
fn photos_are_grouped_by_when_their_files_were_made() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..2 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1);
    }
    if fs::metadata(&photos).unwrap().created().is_err() {
        return; // This file system does not say.
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos);
    ui.until_imported(2);
    group_by(&mut ui, &[Criterion::CreatedYear]);
    ui.until("the year of the files", |ui| {
        let groups = sizes(&ui.scene, 1);
        let year = |name: &str| name.parse::<i32>().is_ok_and(|year| year > 2024);
        groups.len() == 1 && year(groups[0].0) && groups[0].1 == 2
    });
}

#[test]
fn photos_are_grouped_by_the_folder_they_are_in() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for (i, folder) in ["", "Rome", "Rome", "Rome/Night"].into_iter().enumerate() {
        write_photo(
            &photos.join(folder).join(format!("{i}.jpg")),
            i as u64 as _,
            1,
        );
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos);
    ui.until_imported(4);
    group_by(&mut ui, &[Criterion::Folder]);
    let mut groups = sizes(&ui.scene, 1);
    groups.sort();
    let groups: Vec<(&str, _)> = groups.iter().map(|(n, c)| (&**n, *c)).collect();
    assert_eq!(groups, [("Rome", 2), ("Rome/Night", 1), ("photos", 1)]);
}

/// When files were made is read after the import.
fn until_files_are_dated(ui: &mut Ui, photos: &std::path::Path) {
    if fs::metadata(photos).unwrap().created().is_ok() {
        ui.until("the dates of the files", |ui| {
            let created = &ui.scene.snapshot.photos.created;
            created.iter().all(|&at| at != memories_catalog::NO_DATE)
        });
    }
}

#[test]
fn an_album_without_files_works_like_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let photo = |id: &str, day: i64| AlbumPhoto {
        id: id.into(),
        modified: 1,
        taken: Some(day * 86_400),
        // Rome, for one of them.
        location: (day == 1).then_some([41_902_800, 12_496_400]),
        width: 4000,
        height: 3000,
    };
    let album = Arc::new(FakeAlbum::default());
    *album.photos.lock().unwrap() = vec![photo("a/L0/001", 1), photo("b/L0/001", 2)];
    let (sender, woken) = channel();
    let waker = Arc::new(move || {
        let _ = sender.send(());
    });
    let engine = Engine::with_album(
        dir.path().join("data"),
        GpuImport::Off,
        Some(album.clone()),
        waker,
    );
    let mut ui = Ui::with_engine(engine, woken);
    ui.engine.add_folder(album.root().to_owned());
    ui.until("the folder", |ui| ui.scene.snapshot.folders.len() == 1);
    assert_eq!(ui.scene.base.len(), 0, "not allowed yet");
    album.allowed.store(true, Relaxed);
    ui.engine.rescan();
    ui.until("both photos", |ui| {
        ui.scene.base.len() == 2 && ui.progress.thumbs_done == 2 && ui.progress.is_idle()
    });
    let known = ui.scene.snapshot.photos.location.iter();
    let located = known.filter(|at| **at != memories_catalog::NO_LOCATION);
    assert_eq!(located.count(), 1, "the album knows where it was");
    let ids = ui.scene.snapshot.photos.id.to_vec();
    let size = ThumbSize::new(256).unwrap();
    let small = ThumbSize::new(64).unwrap();
    ui.engine.want(vec![
        want(ids[0], Source::Thumb(size)),
        want(ids[1], Source::Thumb(small)),
    ]);
    ui.until("thumbnails", |ui| ui.thumbs.len() == 2);
    assert_eq!(
        (ui.thumbs[&ids[0]].width, ui.thumbs[&ids[0]].height),
        (256, 192)
    );
    ui.engine.want(vec![want(ids[1], Source::Original(1000))]);
    ui.until("the original", |ui| !ui.originals.is_empty());
    let original = &ui.originals[0];
    assert_eq!(
        (original.width, original.height, original.full),
        (1000, 750, false)
    );
    assert_eq!(*album.originals.lock().unwrap(), [1000], "only when opened");

    // Edited, deleted and new ones. Nothing else is made again.
    let made = ui.progress.thumbs_done;
    {
        let mut photos = album.photos.lock().unwrap();
        photos[0].modified = 2;
        photos[1] = photo("c/L0/001", 3);
    }
    ui.engine.rescan();
    ui.until("the changes", |ui| {
        let photos = &ui.scene.snapshot.photos;
        photos.missing == [false, true, false] && ui.progress.thumbs_done == made + 2
    });
    ui.engine.rescan();
    ui.until("quiet", |ui| ui.progress.is_idle());

    // Without permission, photos stay as those of a disconnected drive do.
    album.allowed.store(false, Relaxed);
    ui.engine.rescan();
    ui.until("no access", |ui| ui.scene.snapshot.folders[0].offline);
    assert_eq!(ui.scene.base.len(), 2);
    assert_eq!(ui.progress.thumbs_done, made + 2);
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn measures_only_while_watched() {
    let dir = tempfile::tempdir().unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    let wait = |ui: &mut Ui| {
        std::thread::sleep(Duration::from_millis(1500));
        ui.until("nothing", |_| true);
    };
    wait(&mut ui);
    assert!(ui.stats.is_empty(), "not asked for");
    ui.engine.watch_stats(true);
    ui.until("two measurements", |ui| ui.stats.len() >= 2);
    let last = &ui.stats[1];
    assert!(last.jobs_waiting == 0 && last.last_original.is_none());
    if cfg!(any(windows, target_os = "linux")) {
        assert!(last.threads.unwrap() > 1);
        assert!(last.memory.unwrap().app > 0);
    }
    ui.engine.watch_stats(false);
    wait(&mut ui);
    let after = ui.stats.len();
    wait(&mut ui);
    assert_eq!(ui.stats.len(), after, "still measuring");
}

/// Whatever happens in a job, the user hears of it, whoever waits gets an answer, and all
/// others go on.
#[test]
fn a_job_that_fails_is_told_and_ends_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("1.jpg"), 1, 3);
    let reader: memories_engine::OpenReader = Arc::new(|_| panic!("on purpose"));
    let (sender, woken) = channel();
    let waker = Arc::new(move || {
        let _ = sender.send(());
    });
    let engine = Engine::with_reader(dir.path().join("data"), reader, waker);
    let mut ui = Ui::with_engine(engine, woken);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(1);
    let mut new = ui.preferences.clone().unwrap();
    new.texts = true;
    ui.engine.set_preferences(new);
    ui.until("the answer", |ui| {
        let failed = |news: &_| matches!(news, memories_engine::FaceModelNews::Failed(_));
        ui.text_model.last().is_some_and(failed)
    });
    ui.until("the notice", |ui| !ui.problems.is_empty());
    assert_eq!(
        ui.problems,
        ["Memories had a failure. It could not load texts. Other tasks continue."]
    );
    write_photo(&photos.join("2.jpg"), 2, 3);
    ui.engine.rescan();
    ui.until_imported(2);
}
