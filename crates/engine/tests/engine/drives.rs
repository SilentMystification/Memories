use super::*;

/// Photos are recognized by their contents wherever they turn up.
#[test]
fn finds_photos_again_after_everything_moved() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    for i in 0..8 {
        write_photo(
            &photos.join(format!("old/{}/{i}.jpg", i % 2)),
            i,
            1 + i as u32 % 2,
        );
    }
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 8);
    ui.until_imported(8);
    let before = ui.scene.clone();

    // Another structure and other names. One is also copied.
    for i in 0..8 {
        let from = photos.join(format!("old/{}/{i}.jpg", i % 2));
        let to = photos.join(format!("sorted/{}/deep/holiday {i}.JPG", i / 3));
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::rename(from, to).unwrap();
    }
    fs::copy(
        photos.join("sorted/0/deep/holiday 1.JPG"),
        photos.join("sorted/copy.jpg"),
    )
    .unwrap();
    ui.engine.rescan();
    ui.until("the move", |ui| {
        ui.scene.base.len() == 8
            && ui.scene.copies.iter().sum::<u32>() == 9
            && ui.progress.is_idle()
    });
    let known = &ui.scene.snapshot.photos;
    assert_eq!(known.len(), 9, "eight moved photos and one real copy");
    // Thumbnails are stored under both, so the old ones are still good. How many were made says
    // less: a slow computer may make one twice.
    let keys = |scene: &Scene| {
        let photos = &scene.snapshot.photos;
        let keys = photos.id.iter().zip(photos.source_key.iter());
        keys.take(8)
            .map(|(id, key)| (*id, *key))
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&ui.scene), keys(&before));
    assert!(known.missing.iter().all(|missing| !missing));

    // The root gets a new name, and the user says where it is.
    let elsewhere = dir.path().join("elsewhere");
    rename(&photos, &elsewhere);
    let folder = ui.scene.snapshot.folders[0].id;
    ui.engine.move_folder(folder, elsewhere.clone());
    let photos = elsewhere;
    ui.until("the remapped folder", |ui| {
        let there = ui.scene.snapshot.folders[0].path == photos;
        // The copy is shown together with its photo again.
        there && ui.progress.is_idle() && ui.scene.base.len() == 8
    });

    // It gets another name and is simply added again.
    let renamed = dir.path().join("renamed");
    rename(&photos, &renamed);
    ui.engine.add_folder(renamed);
    ui.until("the new root", |ui| {
        let snapshot = &ui.scene.snapshot;
        let new = snapshot.folders.get(1).map(|f| f.id);
        ui.progress.is_idle() && snapshot.photos.folder.iter().all(|f| Some(*f) == new)
    });
    assert_eq!(ui.scene.snapshot.photos.len(), 9);
    assert_eq!(
        keys(&ui.scene),
        keys(&before),
        "their thumbnails are still good"
    );
    // Originals open from the new place.
    let photo = ui.scene.snapshot.photos.id[3];
    ui.engine.want(vec![want(photo, Source::Original(300))]);
    ui.until("original", |ui| !ui.originals.is_empty());
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn a_disconnected_drive_is_replaced_for_a_while() {
    let dir = tempfile::tempdir().unwrap();
    let (drive, home) = (dir.path().join("drive"), dir.path().join("home"));
    three_versions(&drive);
    fs::create_dir(&home).unwrap();
    fs::rename(drive.join("small.png"), home.join("small.png")).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(drive.clone());
    ui.engine.add_folder(home);
    ui.until("one picture", |ui| {
        ui.scene.base.len() == 1 && ui.scene.copies[0] == 3
    });
    let best = ui.scene.photo_id(0);
    let away = dir.path().join("away");
    // Windows refuses while the folder is being read.
    rename(&drive, &away);
    ui.engine.want(vec![want(best, Source::Original(600))]);
    ui.until("the substitute", |ui| !ui.originals.is_empty());
    assert_eq!(ui.originals[0].width, 300);
    // Opening it is enough to notice.
    ui.until("the reason", |ui| {
        trouble(ui) == Some(Trouble::NotConnected)
    });
    assert_eq!(
        ui.scene.photo_id(0),
        best,
        "its thumbnail is still the best"
    );
}

#[test]
fn folders_are_found_when_their_disk_gets_another_letter() {
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    for i in 0..3 {
        write_photo(&disks.at(&format!("drawer1/DCIM/{i}.jpg")), i, 1);
    }
    // Another stick with the same folder, but other photos.
    for i in 5..7 {
        write_photo(&disks.at(&format!("drawer2/DCIM/{i}.jpg")), i, 2);
    }
    disks.plug("one", "drawer1", "E");
    ui.engine.add_folder(disks.at("E/DCIM"));
    ui.until_imported(3);
    let mut preferences = ui.preferences.clone().unwrap();
    preferences.library = Some(disks.at("E/DCIM/new"));
    ui.engine.set_preferences(preferences);
    let ids = ui.scene.snapshot.photos.id.to_vec();
    let path = |ui: &Ui, i: usize| ui.scene.snapshot.folders[i].path.clone();

    // The letter now belongs to the other stick, whose photos are not taken for
    // those of the first one.
    disks.plug("one", "E", "drawer1");
    disks.plug("two", "drawer2", "E");
    ui.engine.rescan();
    ui.until("offline", |ui| ui.scene.snapshot.folders[0].offline);
    ui.until("rest", |ui| ui.progress.is_idle());
    assert_eq!(ui.scene.snapshot.photos.id, ids);
    assert!(ui.scene.snapshot.photos.missing.iter().all(|gone| !gone));

    // The first one is found under its new letter, with everything it had.
    disks.plug("one", "drawer1", "F");
    ui.engine.rescan();
    let moved = disks.at("F/DCIM");
    ui.until("the new letter", |ui| {
        let folder = &ui.scene.snapshot.folders[0];
        folder.path == moved && !folder.offline && ui.progress.is_idle()
    });
    assert_eq!(ui.scene.snapshot.photos.id, ids);
    let library = disks.at("F/DCIM/new");
    ui.until("the library", |ui| {
        ui.preferences.as_ref().unwrap().library.as_ref() == Some(&library)
    });
    ui.engine.locate(ids[0]);
    ui.until("the file", |ui| ui.located.contains_key(&ids[0]));
    assert!(ui.located[&ids[0]].starts_with(&moved));

    // The user can add the other one as well. Then they swap their letters.
    ui.engine.add_folder(disks.at("E/DCIM"));
    ui.until_imported(5);
    let all = ui.scene.snapshot.photos.id.to_vec();
    disks.plug("one", "F", "drawer1");
    disks.plug("two", "E", "F");
    disks.plug("one", "drawer1", "E");
    ui.engine.rescan();
    ui.until("swapped letters", |ui| {
        let connected = !ui.scene.snapshot.folders.iter().any(|f| f.offline);
        path(ui, 0) == disks.at("E/DCIM")
            && path(ui, 1) == disks.at("F/DCIM")
            && connected
            && ui.progress.is_idle()
    });
    ui.engine.rescan();
    ui.settle();
    assert_eq!(ui.scene.snapshot.photos.id, all);
    assert!(ui.scene.snapshot.photos.missing.iter().all(|gone| !gone));
    assert_eq!(ui.problems, [""; 0]);
}

#[test]
fn a_drive_that_returns_is_noticed_without_being_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    for i in 0..3 {
        write_photo(&disks.at(&format!("drawer/DCIM/{i}.jpg")), i, 1 + i as u32);
    }
    disks.plug("card", "drawer", "E");
    ui.engine.add_folder(disks.at("E/DCIM"));
    ui.until_imported(3);
    let photo = ui.scene.photo_id(0);
    ui.engine.assign(vec![photo], "Group", "Best");
    let offline = |ui: &Ui| ui.scene.snapshot.folders[0].offline;
    // At the same place, and then with another letter.
    for place in ["E", "F"] {
        disks.plug("card", "E", "drawer");
        ui.engine.rescan();
        ui.until("it is away", |ui| offline(ui) && ui.progress.is_idle());
        assert!((0..3).all(|i| ui.scene.is_absent(i)));
        disks.plug("card", "drawer", place);
        // Nobody asks for a scan.
        ui.until("it is back", |ui| !offline(ui) && ui.progress.is_idle());
        assert!((0..3).all(|i| !ui.scene.is_absent(i)));
        let path = disks.at(&format!("{place}/DCIM"));
        assert_eq!(ui.scene.snapshot.folders[0].path, path);
    }
    let fields = &ui.scene.snapshot.fields;
    let best = fields.values.iter().find(|value| value.name == "Best");
    assert_eq!(best.unwrap().photos[..], [photo]);
}

#[test]
fn a_thumbnail_that_failed_while_its_drive_was_away_is_made_when_it_returns() {
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    write_photo(&disks.at("drawer/DCIM/1.jpg"), 1, 1);
    disks.plug("card", "drawer", "E");
    ui.engine.add_folder(disks.at("E/DCIM"));
    ui.until_imported(1);
    let photo = ui.scene.photo_id(0);
    // Pulled out, and the program has not seen it yet when the photo is turned.
    disks.plug("card", "E", "drawer");
    ui.engine
        .edit(vec![photo], memories_engine::EditChange::Turn(true));
    ui.until("it cannot be made", |ui| ui.progress.failed == 1);
    // Looking at it finds that the file is gone. A rescan would give all another chance.
    ui.engine.want(vec![want(photo, Source::Original(100))]);
    let offline = |ui: &Ui| ui.scene.snapshot.folders[0].offline;
    ui.until("it is away", |ui| offline(ui) && ui.progress.is_idle());
    let done = ui.progress.thumbs_done;
    disks.plug("card", "drawer", "E");
    ui.until("it is made", |ui| {
        !offline(ui) && ui.progress.thumbs_done > done && ui.progress.is_idle()
    });
    assert_eq!(ui.progress.failed, 0);
}

#[test]
fn a_missing_original_is_looked_for_in_moved_folders() {
    use memories_engine::OriginalSearch;
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("Pictures/Holiday");
    for i in 0..4 {
        write_photo(&old.join(format!("{i}.jpg")), i, 1 + i as u32);
    }
    // Not on the real drives, which can be large and slow.
    let (_disks, mut ui) = Disks::start(dir.path());
    ui.engine.add_folder(old.clone());
    ui.until_imported(4);
    let photo = ui.scene.photo_id(0);
    ui.engine.note(vec![photo], "The best one".into());
    let new = dir.path().join("Pictures/Archive/2024/Holiday");
    fs::create_dir_all(new.parent().unwrap()).unwrap();
    rename(&old, &new);
    ui.engine.rescan();
    ui.until("it is away", |ui| ui.scene.snapshot.folders[0].offline);
    ui.engine.find_original(photo);
    ui.until("the search", |ui| ui.searched == [OriginalSearch::Moved(1)]);
    ui.until("its new place", |ui| {
        let folder = &ui.scene.snapshot.folders[0];
        !folder.offline && folder.path == new && ui.progress.is_idle()
    });
    // They are the same photos as before.
    assert_eq!(
        (ui.scene.base.len(), ui.scene.snapshot.photos.len()),
        (4, 4)
    );
    let note = ui.scene.snapshot.photos.notes.get(&photo);
    assert_eq!(note.map(|note| &**note), Some("The best one"));

    let gone = tempfile::tempdir().unwrap();
    rename(&new, &gone.path().join("Something else"));
    ui.engine.rescan();
    ui.until("away again", |ui| ui.scene.snapshot.folders[0].offline);
    ui.engine.find_original(photo);
    let folder = ui.scene.snapshot.folders[0].id;
    let nowhere = OriginalSearch::Nowhere(folder, new);
    ui.until("no result", |ui| ui.searched.last() == Some(&nowhere));
    assert_eq!(ui.scene.base.len(), 4, "they stay visible");
}

#[test]
fn a_copy_of_a_disk_takes_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    for disk in ["drawer1", "drawer2"] {
        write_photo(&disks.at(&format!("{disk}/DCIM/1.jpg")), 1, 1);
    }
    write_photo(&disks.at("drawer2/DCIM/2.jpg"), 2, 1);
    disks.plug("old", "drawer1", "E");
    ui.engine.add_folder(disks.at("E/DCIM"));
    ui.until_imported(1);
    disks.plug("old", "E", "drawer1");
    disks.plug("new", "drawer2", "E");
    ui.engine.rescan();
    ui.until_imported(2);
    // The path works, so it does not matter that the old one is there as well.
    disks.plug("old", "drawer1", "G");
    ui.engine.rescan();
    ui.settle();
    assert_eq!(ui.scene.snapshot.folders[0].path, disks.at("E/DCIM"));
    // From now on, the new one is followed.
    disks.plug("new", "E", "F");
    ui.engine.rescan();
    let moved = disks.at("F/DCIM");
    ui.until("the new letter", |ui| {
        ui.scene.snapshot.folders[0].path == moved && ui.progress.is_idle()
    });
    assert_eq!(ui.scene.base.len(), 2);
}

/// Nobody waits for a drive that is not connected if the same picture is on another one.
#[cfg(unix)]
#[test]
fn a_file_on_a_drive_that_is_away_is_not_tried_first() {
    let dir = tempfile::tempdir().unwrap();
    let [large, small] = ["large", "small"].map(|name| dir.path().join(name));
    three_versions(&large);
    fs::create_dir(&small).unwrap();
    fs::remove_file(large.join("small.png")).unwrap();
    fs::rename(large.join("middle.png"), small.join("a.png")).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(large.clone());
    ui.engine.add_folder(small);
    ui.until("one picture", |ui| ui.scene.copies == [2]);
    let photo = ui.scene.photo_id(0);
    assert_eq!(ui.scene.photo_size(0), (600, 400));
    rename(&large, &dir.path().join("away"));
    ui.engine.rescan();
    ui.until("it is away", |ui| {
        ui.scene
            .snapshot
            .folders
            .iter()
            .any(|folder| folder.offline)
    });
    // At its place is something that never answers when it is opened.
    fs::create_dir(&large).unwrap();
    let status = std::process::Command::new("mkfifo")
        .arg(large.join("large.png"))
        .status();
    assert!(status.unwrap().success());
    ui.originals.clear();
    ui.engine.want(vec![want(photo, Source::Original(600))]);
    ui.until("the other file", |ui| !ui.originals.is_empty());
    let shown = &ui.originals[0];
    assert_eq!((shown.photo, shown.substitute), (photo, true));
    assert_eq!((shown.width, shown.height), (450, 300));
}

/// Systems show the place of a drive before its files can be read.
#[test]
fn a_drive_that_is_slow_to_start_returns_too() {
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    for i in 0..3 {
        write_photo(&disks.at(&format!("E/DCIM/{i}.jpg")), i, 1 + i as u32);
    }
    ui.engine.add_folder(disks.at("E/DCIM"));
    ui.until_imported(3);
    let offline = |ui: &Ui| ui.scene.snapshot.folders[0].offline;
    for _ in 0..2 {
        rename(&disks.at("E/DCIM"), &disks.at("E/away"));
        ui.engine.rescan();
        ui.until("it is away", |ui| offline(ui) && ui.progress.is_idle());
        // The place is there, but nothing is in it. All that looks for it has ended.
        fs::create_dir(disks.at("E/DCIM")).unwrap();
        for _ in 0..5 {
            ui.settle();
        }
        assert!(offline(&ui));
        for i in 0..3 {
            let name = format!("{i}.jpg");
            rename(
                &disks.at("E/away").join(&name),
                &disks.at("E/DCIM").join(&name),
            );
        }
        fs::remove_dir(disks.at("E/away")).unwrap();
        ui.until("it is back", |ui| !offline(ui) && ui.progress.is_idle());
        assert!((0..3).all(|i| !ui.scene.is_absent(i)));
    }
    assert!(ui.scene.snapshot.photos.missing.iter().all(|gone| !gone));
}

/// Whatever goes on at that moment: nothing is taken to be deleted or broken, and all of it is
/// there in the end.
#[test]
fn a_drive_can_leave_at_any_moment() {
    const PHOTOS: usize = 24;
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    for round in 0..40 {
        let (here, away) = (format!("E/{round}"), format!("E/away-{round}"));
        for i in 0..PHOTOS {
            let number = round * PHOTOS + i;
            write_tiny_photo(&disks.at(&format!("{here}/{i}.jpg")), number as u64);
        }
        ui.engine.add_folder(disks.at(&here));
        // Later in each round, from before the first look until after the last thumbnail.
        std::thread::sleep(std::time::Duration::from_micros(round as u64 * 300));
        rename(&disks.at(&here), &disks.at(&away));
        for _ in 0..round % 4 {
            ui.settle();
        }
        rename(&disks.at(&away), &disks.at(&here));
        let all = (round + 1) * PHOTOS;
        ui.until("all is there", |ui| {
            let photos = &ui.scene.snapshot.photos;
            let (folders, here) = (&ui.scene.snapshot.folders, photos.missing.iter());
            photos.id.len() == all
                && here.filter(|gone| !**gone).count() == all
                && folders.iter().all(|folder| !folder.offline)
                && ui.progress.failed == 0
                && ui.progress.thumbs_left == 0
                && ui.progress.is_idle()
        });
    }
}

/// Whichever disk it is, and whenever it leaves: the import goes on by itself, nothing fails,
/// and every photo is counted once.
#[test]
fn an_import_goes_on_when_its_disks_are_back() {
    const PHOTOS: usize = 30;
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    fs::create_dir_all(disks.at("drawer-library/Library")).unwrap();
    disks.plug("library", "drawer-library", "L");
    for (round, how) in [Bring::Copy, Bring::Move, Bring::Copy, Bring::Move]
        .into_iter()
        .enumerate()
    {
        let (name, drawer) = (format!("card {round}"), format!("drawer-{round}"));
        for i in 0..PHOTOS {
            let number = (round * PHOTOS + i) as u64;
            write_tiny_photo(&disks.at(&format!("{drawer}/{name}/{i}.jpg")), number);
        }
        disks.plug(&name, &drawer, "E");
        let into = disks.at("L/Library");
        ui.engine
            .bring(vec![disks.at("E").join(&name)], how, into.clone());
        // In the middle of it, if this computer is not quicker than that. The end is the same.
        let there = || fs::read_dir(into.join(&name)).map_or(0, |all| all.count());
        for _ in 0..1000 {
            if there() > round * 5 {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let (id, place, away) = match round < 2 {
            true => (name.as_str(), "E", drawer.as_str()),
            false => ("library", "L", "drawer-library"),
        };
        disks.plug(id, place, away);
        ui.settle();
        assert!(!disks.at(place).exists(), "nothing is made at its place");
        disks.plug(id, away, place);
        ui.until("all of it", |ui| ui.brought.len() == round + 1);
        let (_, result) = &ui.brought[round];
        let counts = (result.photos, result.known, result.failed);
        assert_eq!(counts, (PHOTOS, 0, 0), "{:?}", result.error);
        assert!(ui.paused.is_empty());
        ui.until_imported((round + 1) * PHOTOS);
        let names = fs::read_dir(into.join(&name)).unwrap().count();
        assert_eq!(names, PHOTOS, "and nothing incomplete");
        let left = fs::read_dir(disks.at("E").join(&name)).unwrap().count();
        assert_eq!(left, if how == Bring::Move { 0 } else { PHOTOS });
        disks.plug(&name, "E", &format!("drawer-old-{round}"));
    }
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

/// Everything that writes or copies files does what it can, and the rest when the disk is back.
/// After a restart, what changes files of the user waits for a new "yes".
#[test]
fn every_task_waits_for_its_disk() {
    use memories_engine::{LongTask, Telling};
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    let home = dir.path().join("home");
    write_photo(&home.join("a.jpg"), 1, 1);
    write_photo(&disks.at("drawer/photos/b.jpg"), 2, 2);
    for folder in ["out", "second"] {
        fs::create_dir(dir.path().join(folder)).unwrap();
    }
    disks.plug("stick", "drawer", "E");
    ui.engine.add_folder(home.clone());
    ui.engine.add_folder(disks.at("E/photos"));
    ui.until_imported(2);
    let both: Vec<PhotoId> = ui.scene.snapshot.photos.id.iter().copied().collect();
    ui.engine.assign(both.clone(), "Rating", "★★★★");
    let time = || Telling::Taken(Some(1_000_000_000));
    both.iter()
        .for_each(|photo| ui.engine.tell(vec![*photo], time()));
    ui.until("told", |ui| {
        ui.scene
            .snapshot
            .photos
            .taken
            .iter()
            .all(|at| *at == 1_000_000_000)
    });
    let second = dir.path().join("second");
    let files = ["home/a.jpg", "E/photos/b.jpg"].map(|path| memories_engine::Alone {
        file: dir.path().join(path),
        to: path[path.len() - 5..].into(),
    });

    disks.plug("stick", "E", "drawer");
    let out = dir.path().join("out");
    ui.engine.export(
        both.clone(),
        memories_engine::ExportFormat::Jpeg,
        out.clone(),
    );
    ui.engine
        .copy_to_second_disk(second.clone(), Arc::new(files.into()));
    ui.engine.write_times(both.clone());
    ui.engine.write_side_files(Some(both.clone()), false);
    ui.until("all wait", |ui| ui.paused.len() == 4);
    assert!(ui.paused.iter().all(|own| own.left == 1), "{:?}", ui.paused);
    let count = |folder: &Path| fs::read_dir(folder).unwrap().count();
    assert_eq!(
        [count(&out), count(&second)],
        [1, 1],
        "what was there is done"
    );
    assert!(home.join("a.xmp").exists());
    assert!(ui.exported.is_empty() && ui.copied.is_empty() && ui.warnings.is_empty());
    disks.plug("stick", "drawer", "E");
    ui.until("nothing waits", |ui| {
        ui.paused.is_empty() && ui.warnings.len() == 1
    });
    assert_eq!(
        (ui.exported[0].done, ui.exported[0].failed),
        (2, 0),
        "{:?}",
        ui.exported
    );
    assert_eq!((ui.copied[0].files, ui.copied[0].failed), (2, 0));
    assert!(
        ui.warnings[0].contains("Files changed: 2."),
        "{:?}",
        ui.warnings
    );
    let done = ui.side_files.remove(0);
    assert_eq!((done.made, done.failed), (2, 0), "{done:?}");
    assert_eq!([count(&out), count(&second)], [2, 2]);
    assert!(disks.at("E/photos/b.xmp").exists());

    // Taking it back is the same. One of them goes on after a restart, the other does not.
    disks.plug("stick", "E", "drawer");
    ui.engine.restore_times();
    ui.engine.undo_side_files();
    ui.until("both wait", |ui| ui.paused.len() == 2);
    assert!(!home.join("a.xmp").exists());
    drop(ui);
    disks.plug("stick", "drawer", "E");
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.until("the questions", |ui| ui.paused.len() == 2);
    assert!(ui.paused.iter().all(|own| own.away.is_none()));
    assert!(disks.at("E/photos/b.xmp").exists() && ui.old_dates == [1, 0]);
    let of = |ui: &Ui, what| ui.paused.iter().find(|own| own.what == what).unwrap().id;
    ui.engine.go_on(of(&ui, LongTask::UndoSideFiles));
    ui.engine.drop_paused(of(&ui, LongTask::RestoreTimes));
    ui.until("the answers", |ui| ui.paused.is_empty());
    assert!(!disks.at("E/photos/b.xmp").exists() && ui.old_dates == [1, 0]);
    assert!(!dir.path().join("data/unfinished.txt").exists());
}
