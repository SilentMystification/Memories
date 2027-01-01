use super::*;

#[test]
fn everything_the_user_does_can_be_undone() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    photos_of_a_journey(&photos);
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 5);
    ui.until_imported(5);
    assert_eq!(ui.history, [None, None], "an import is no action");
    let ids = ui.scene.snapshot.photos.id.to_vec();
    let group = [Criterion::Field(fields::GROUP)];
    group_by(&mut ui, &group);
    ui.engine.assign(ids[..2].to_vec(), "Group", "Rome");
    ui.engine.assign(ids[2..4].to_vec(), "Group", "Italy");
    ui.engine.save_search("country:germany", "Home");
    ui.until("the groups", |ui| sizes(&ui.scene, 1).len() == 4);
    let all = [("Home", 2), ("Italy", 2), ("No group", 1), ("Rome", 2)];
    assert_eq!(sizes(&ui.scene, 1), all);
    let find = |ui: &Ui, name: &str| {
        let known = &ui.scene.snapshot.fields;
        known.with_name(fields::GROUP, name).unwrap().id
    };
    let (rome, home) = (find(&ui, "Rome"), find(&ui, "Home"));
    ui.engine.rename_value(rome, "Italy", true);
    ui.engine.remove_value(home);
    ui.until("one group", |ui| {
        sizes(&ui.scene, 1) == [("Italy", 4), ("No group", 1)]
    });
    let folder = ui.scene.snapshot.folders[0].id;
    ui.engine.set_folder_enabled(folder, false);
    ui.until("nothing", |ui| ui.scene.base.is_empty());

    // Back, one after the other.
    ui.engine.undo();
    ui.until("the folder", |ui| ui.scene.base.len() == 5);
    ui.engine.undo();
    ui.until("the deleted group", |ui| sizes(&ui.scene, 1).len() == 3);
    ui.engine.undo();
    ui.until("the merged one", |ui| sizes(&ui.scene, 1) == all);
    assert_eq!(find(&ui, "Rome"), rome, "it is the same one");
    for _ in 0..3 {
        ui.engine.undo();
    }
    ui.until("no groups", |ui| sizes(&ui.scene, 1) == [("No group", 5)]);
    ui.engine.undo();
    ui.until("the grouping", |ui| ui.scene.criteria != group);
    let criteria = &ui.preferences.as_ref().unwrap().criteria;
    assert_eq!(*criteria, Preferences::default().criteria, "the UI knows");
    ui.until("the news", |ui| ui.history[0].is_none());
    // Nothing is left to undo.
    ui.engine.undo();

    for _ in 0..4 {
        ui.engine.redo();
    }
    ui.until("the groups again", |ui| sizes(&ui.scene, 1) == all);
    assert!(ui.history[1]
        .as_deref()
        .unwrap()
        .contains("renamed to Italy"));
    assert_eq!(ui.steps.last().unwrap(), "Redo: Search saved as Home");
    // Something new takes the place of what was undone.
    ui.engine.assign(vec![ids[4]], "Group", "Other");
    ui.until("the new one", |ui| ui.history[1].is_none());
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

#[test]
fn photos_are_exported_outside_the_library_only() {
    use memories_engine::{ExportFormat, Exported};
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    // The first one has to be turned.
    for seed in 0..3 {
        write_photo(&photos.join(format!("{seed}.jpg")), seed, 1);
    }
    fs::write(photos.join("broken.jpg"), b"\xff\xd8\xff nothing").unwrap();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("1.jpg"), "mine").unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(3);
    let listing = |folder: &Path| {
        let entries = fs::read_dir(folder).unwrap().flatten();
        let mut names: Vec<_> = entries
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    let before = listing(&photos);
    let rows = ui.scene.snapshot.photos.clone();
    let good: Vec<PhotoId> = (0..rows.len())
        .filter(|&row| rows.width[row] > 0 && rows.width[row] <= 300)
        .map(|row| rows.id[row])
        .take(3)
        .collect();
    let mut preferences = ui.preferences.clone().unwrap();
    preferences.export.longest = 1024;
    // No less than the photos have.
    preferences.export.quality = 100;
    ui.engine.set_preferences(preferences.clone());
    let export = |ui: &mut Ui, format, folder: &Path| -> Exported {
        ui.engine.export(good.clone(), format, folder.into());
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < HANGS, "no answer");
            match ui.engine.poll().map(Event::without_photos) {
                Some(Event::Exported(_, result)) => return result,
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    };
    let done = export(&mut ui, ExportFormat::Jpeg, &out);
    assert_eq!((done.done, done.failed), (3, 0), "{:?}", done.error);
    let done = export(&mut ui, ExportFormat::Png, &out);
    assert_eq!((done.done, done.failed), (3, 0), "{:?}", done.error);
    let expected = [
        "0.jpg",
        "0.png",
        "1 (2).jpg",
        "1.jpg",
        "1.png",
        "2.jpg",
        "2.png",
    ];
    assert_eq!(listing(&out), expected);
    assert_eq!(fs::read(out.join("1.jpg")).unwrap(), b"mine");
    // A JPEG that nothing was changed about is given as it is.
    let original = fs::read(photos.join("2.jpg")).unwrap();
    assert_eq!(fs::read(out.join("2.jpg")).unwrap(), original);
    // Less quality than it has compresses it again.
    let small = dir.path().join("small");
    fs::create_dir(&small).unwrap();
    preferences.export.quality = 70;
    ui.engine.set_preferences(preferences);
    let done = export(&mut ui, ExportFormat::Jpeg, &small);
    assert_eq!((done.done, done.failed), (3, 0), "{:?}", done.error);
    assert!(fs::metadata(small.join("2.jpg")).unwrap().len() < original.len() as u64);
    // What has to be made from the pixels is upright, with nothing about the camera.
    let file = fs::read(out.join("0.png")).unwrap();
    let decoder = png::Decoder::new(std::io::Cursor::new(&file));
    let reader = decoder.read_info().unwrap();
    assert_eq!((reader.info().width, reader.info().height), (200, 300));
    // Copies among the photos would be taken for new ones.
    let refused = export(&mut ui, ExportFormat::Png, &photos);
    assert_eq!((refused.done, refused.failed), (0, 3));
    assert!(refused.error.unwrap().contains("library"));
    assert_eq!(listing(&photos), before);
}

#[test]
fn exporting_goes_on_after_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let (data, photos) = (dir.path().join("data"), dir.path().join("photos"));
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    for seed in 0..3 {
        write_photo(&photos.join(format!("{seed}.jpg")), seed, 1);
    }
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(3);
    let ids: Vec<PhotoId> = ui.scene.snapshot.photos.id.iter().copied().collect();
    let format = memories_engine::ExportFormat::Jpeg;
    ui.engine.export(vec![ids[0]], format, out.clone());
    ui.until("the first", |ui| ui.exported.len() == 1);
    drop(ui);
    let process = std::process::id() + 1;
    fs::write(out.join(format!(".memories-export-{process}-0.part")), b"x").unwrap();
    // The first one was written, but that was not noted any more.
    let mut text = format!("jpeg {process} 90 0\ninto {}\n", out.display());
    ids.iter()
        .for_each(|id| text += &format!("photo {}\n", id.0));
    leave_unfinished(&data, &text);
    let mut ui = Ui::start(&data);
    ui.until("the rest", |ui| ui.exported.len() == 1);
    assert_eq!(ui.resumed, [[0, 1]]);
    assert_eq!((ui.exported[0].done, ui.exported[0].failed), (3, 0));
    // What was half written goes meanwhile.
    ui.until("only whole files", |_| {
        let names = fs::read_dir(&out).unwrap();
        let mut names: Vec<_> = names.map(|e| e.unwrap().file_name()).collect();
        names.sort();
        names == ["0.jpg", "1.jpg", "2.jpg"]
    });
}

#[test]
fn a_wrong_clock_is_corrected_undone_and_exported() {
    use memories_engine::{parse_time, time_text, ExportFormat};
    let dir = tempfile::tempdir().unwrap();
    let (photos, out) = (dir.path().join("photos"), dir.path().join("out"));
    fs::create_dir(&out).unwrap();
    // Two of the camera "Two" on one day and one on the next, and one of "One".
    for (seed, day) in [(1, 3), (3, 3), (5, 4), (2, 3)] {
        write_photo(&photos.join(format!("{seed}.jpg")), seed, day);
    }
    let before = listing(&photos);
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(4);
    let times = |ui: &Ui| -> Vec<String> {
        let photos = &ui.scene.snapshot.photos;
        let mut all: Vec<String> = photos.taken.iter().map(|t| time_text(*t)).collect();
        all.sort();
        all
    };
    let as_shot = [
        "2024-06-03 12:00",
        "2024-06-03 12:00",
        "2024-06-03 12:00",
        "2024-06-04 12:00",
    ];
    assert_eq!(times(&ui), as_shot);
    let index = |ui: &Ui, seconds: i64| {
        let taken = &ui.scene.snapshot.photos.taken;
        taken
            .iter()
            .position(|t| t.rem_euclid(60) == seconds)
            .unwrap()
    };
    let row = index(&ui, 1);
    let (photo, now) = {
        let photos = &ui.scene.snapshot.photos;
        (photos.id[row], photos.taken[row])
    };

    // All of the camera, which was a day and two hours behind.
    let right = parse_time("2024-06-04 14:00", now).unwrap();
    ui.engine.correct_clock(photo, right, false);
    let all = [
        "2024-06-03 12:00",
        "2024-06-04 14:00",
        "2024-06-04 14:00",
        "2024-06-05 14:00",
    ];
    ui.until("the right time", |ui| times(ui) == all);
    // Only that day. What was corrected before does not count twice.
    let right = parse_time("2024-06-03 13:00", now).unwrap();
    ui.engine.correct_clock(photo, right, true);
    let day = [
        "2024-06-03 12:00",
        "2024-06-03 13:00",
        "2024-06-03 13:00",
        "2024-06-05 14:00",
    ];
    ui.until("only one day", |ui| times(ui) == day);

    // Turned, so that the copy has to be made and is not the file as it is.
    ui.engine
        .edit(vec![photo], memories_engine::EditChange::Turn(true));
    ui.until("turned", |ui| {
        !ui.scene.snapshot.photos.edit(photo).is_none()
    });
    ui.engine
        .export(vec![photo], ExportFormat::Jpeg, out.clone());
    ui.until("the export", |ui| !ui.exported.is_empty());
    ui.engine.undo();
    ui.until("not turned", |ui| {
        ui.scene.snapshot.photos.edit(photo).is_none()
    });
    let copy = memories_ingest::read_metadata(&out.join("1.jpg")).unwrap();
    let taken = copy
        .taken
        .expect("an exported photo knows when it was taken");
    assert_eq!(taken, right);
    assert_eq!(
        (copy.device, copy.location),
        (None, None),
        "and nothing else"
    );

    ui.engine.undo();
    ui.until("undone", |ui| times(ui) == all);
    ui.engine.undo();
    ui.until("undone", |ui| times(ui) == as_shot);
    ui.engine.redo();
    ui.until("done again", |ui| times(ui) == all);
    let device = ui.scene.snapshot.photos.device[row];
    ui.engine.reset_clock(device);
    ui.until("as the camera had it", |ui| times(ui) == as_shot);
    assert_eq!(listing(&photos), before, "the files stay as they were");
}

#[test]
fn photos_are_given_as_jpeg_without_touching_them() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("1.jpg"), 1, 3);
    let mut image = memories_codec::image::Image::new(300, 200);
    image.rgb.fill(90);
    image.rgb[..300 * 100 * 3].fill(200);
    let png = memories_codec::encode::png(&image).unwrap();
    fs::write(photos.join("2.png"), png).unwrap();
    let before = listing(&photos);
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(2);
    let find = |ui: &Ui, kind| (0..2).find(|&i| ui.scene.kinds(i) == [kind]).unwrap();
    let [jpg, png] = ["JPG", "PNG"].map(|kind| ui.scene.photo_id(find(&ui, kind)));

    ui.engine.as_jpeg(memories_engine::MAIN_VIEW, vec![png]);
    ui.until("the copy", |ui| ui.files.len() == 1);
    let [(made, size)] = &ui.files[0][..] else {
        panic!("{:?}", ui.files);
    };
    let made = made.clone();
    assert!(made.file_name().unwrap() == "2.jpg" && !made.starts_with(dir.path()));
    let file = fs::read(&made).unwrap();
    assert_eq!(file.len() as u64, *size);
    let same = memories_codec::image::decode(&file).unwrap();
    assert_eq!((same.width, same.height), (300, 200));
    assert!(same.rgb[0].abs_diff(200) < 4 && same.rgb[300 * 199 * 3].abs_diff(90) < 4);

    // One that is a JPEG already stays what it is, unless it was changed.
    ui.engine
        .as_jpeg(memories_engine::MAIN_VIEW, vec![jpg, png]);
    ui.until("both", |ui| ui.files.len() == 2);
    let names: Vec<&PathBuf> = ui.files[1].iter().map(|(path, _)| path).collect();
    assert_eq!(names.len(), 2);
    assert_eq!(*names[0], photos.join("1.jpg"));
    assert!(names[1].is_file() && !made.exists(), "the last one is gone");
    assert_eq!(ui.problems, Vec::<String>::new());
    drop(ui);
    assert_eq!(listing(&photos), before, "the photos must not change");
}

#[test]
fn the_time_of_several_photos_is_moved_together_and_not_in_their_files() {
    use memories_engine::Telling;
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..3 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1 + i as u32);
    }
    let before = fs::read(photos.join("1.jpg")).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(3);
    let ids: Vec<PhotoId> = (0..3).map(|i| ui.scene.photo_id(i)).collect();
    let times = |ui: &Ui| {
        let photos = &ui.scene.snapshot.photos;
        let at = |id: &PhotoId| photos.taken[photos.position(*id).unwrap()];
        ids.iter().map(at).collect::<Vec<i64>>()
    };
    let old = times(&ui);
    let later: Vec<i64> = old.iter().map(|taken| taken + 3600).collect();
    ui.engine.tell(ids.clone(), Telling::Later(3600));
    ui.until("they are later", |ui| times(ui) == later);
    ui.engine.tell(ids.clone(), Telling::Later(-3600));
    ui.until("and back", |ui| times(ui) == old);
    assert_eq!(fs::read(photos.join("1.jpg")).unwrap(), before);
}

#[test]
fn a_date_is_written_into_a_jpeg_and_beside_nothing_that_is_there() {
    use memories_engine::Telling;
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("a.jpg"), 1, 1);
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(1);
    let photo = ui.scene.photo_id(0);
    let at = |ui: &Ui| ui.scene.snapshot.photos.taken[0];
    ui.engine
        .tell(vec![photo], Telling::Taken(Some(1_000_000_000)));
    ui.until("told", |ui| at(ui) == 1_000_000_000);
    let path = photos.join("a.jpg");
    let before = fs::read(&path).unwrap();
    ui.engine.write_times(vec![photo]);
    ui.until("it is written", |_| fs::read(&path).unwrap() != before);
    ui.until("read again", |ui| ui.progress.is_idle());
    let now = memories_ingest::read_metadata(&path).unwrap();
    assert_eq!(now.taken, Some(1_000_000_000));
    assert_eq!(fs::read(&path).unwrap().len(), before.len());
    ui.until("noted", |ui| ui.old_dates == [1, 0]);
    ui.engine.restore_times();
    ui.until("put back", |ui| {
        ui.old_dates == [0, 0] && fs::read(&path).unwrap() == before
    });
}

#[test]
fn what_was_said_is_written_beside_the_photos() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("a.jpg"), 1, 1);
    write_photo(&photos.join("b.jpg"), 2, 2);
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(2);
    let ids: Vec<_> = (0..2).map(|i| ui.scene.photo_id(i)).collect();
    ui.engine.assign(vec![ids[0]], "Group", "Tokyo");
    ui.engine.assign(vec![ids[0]], "Person", "Ann");
    ui.engine.assign(vec![ids[0]], "Rating", "★★★★");
    ui.until("said", |ui| {
        ui.scene.values(0).len() + ui.scene.values(1).len() == 3
    });
    ui.engine.write_side_files(None, false);
    ui.until("written", |ui| !ui.side_files.is_empty());
    let done = ui.side_files.remove(0);
    assert_eq!((done.made, done.failed, done.others.len()), (1, 0, 0));
    let files = fs::read_dir(&photos).unwrap().map(|f| f.unwrap().path());
    let mut beside = files.filter(|path| path.extension().is_some_and(|end| end == "xmp"));
    let text = fs::read_to_string(beside.next().unwrap()).unwrap();
    assert!(beside.next().is_none());
    for part in [
        "<xmp:Rating>4<",
        "<rdf:li>Tokyo<",
        "<rdf:li>Group|Tokyo<",
        "<rdf:li>Person|Ann<",
        "<Iptc4xmpExt:PersonInImage>",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
    assert!(!text.to_lowercase().contains("gps"));
}

#[test]
fn files_that_cannot_be_shown_are_told_once() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("a.jpg"), 1, 1);
    let data = include_bytes!("../../../codec/tests/data/rgb.tif");
    fs::write(photos.join("b.tif"), data).unwrap();
    fs::write(photos.join("film.rmvb"), "x").unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(2);
    ui.until("told", |ui| ui.ignored.last().is_some_and(|told| told.1));
    assert_eq!(
        ui.ignored.last().unwrap().0,
        [("RMVB".to_owned(), 1)].into()
    );
    ui.ignored.clear();
    ui.engine.rescan();
    ui.until("again", |ui| !ui.ignored.is_empty());
    assert!(ui.ignored.iter().all(|(all, new)| all.len() == 1 && !new));
}

#[test]
fn documents_are_photos_only_if_the_user_wants_it() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("a.jpg"), 1, 1);
    let data = include_bytes!("../../../codec/tests/data/simple.pdf");
    fs::write(photos.join("b.pdf"), data).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(1);
    ui.until("told", |ui| ui.ignored.last().is_some_and(|told| told.1));
    assert_eq!(ui.ignored.last().unwrap().0, [("PDF".to_owned(), 1)].into());

    let mut new = ui.preferences.clone().unwrap();
    new.documents = true;
    ui.engine.set_preferences(new.clone());
    ui.until_imported(2);
    // It stays when new ones are not wanted any more.
    new.documents = false;
    ui.engine.set_preferences(new);
    fs::write(photos.join("c.pdf"), data).unwrap();
    ui.ignored.clear();
    ui.engine.rescan();
    ui.until("told again", |ui| !ui.ignored.is_empty());
    ui.until_imported(2);
    assert_eq!(ui.ignored.last().unwrap().0, [("PDF".to_owned(), 1)].into());
}
