use super::*;

#[test]
fn backups_are_made_and_restored_from_the_settings() {
    const NOW: u64 = 70;
    const FILE: u64 = 71;
    const FOLDER: u64 = 72;
    const RESTORE: u64 = 1 << 23;
    const YES: u64 = 3011;
    let Some(mut test) = Test::with_files() else {
        return;
    };
    let second = test.photos.with_file_name("second");
    test.input(Input::Key(Key::Settings));
    test.rest();
    test.tap_control(Touch, FOLDER);
    assert_eq!(test.viewer.take_actions(), [Action::PickBackupFolder]);
    test.shared.backup_picked(Some(second.clone()));
    test.until("a backup", |t| t.titles().contains(&"Backup made"));
    assert_eq!(std::fs::read_dir(&second).unwrap().count(), 1);
    test.tap_control(Mouse, FOLDER);
    assert_eq!(test.shared.preferences().backup, None);
    test.quiet();
    test.tap_control(Touch, NOW);
    test.until("another one", |t| t.titles().contains(&"Backup made"));
    assert_eq!(std::fs::read_dir(&second).unwrap().count(), 1);
    test.tap_control(Mouse, FILE);
    assert_eq!(test.viewer.take_actions(), [Action::PickBackup]);

    // Asks first.
    test.tap_control(Touch, RESTORE);
    assert!(test.viewer.take_actions().is_empty());
    test.tap_control(Touch, YES);
    let [Action::Restore(path)] = &test.viewer.take_actions()[..] else {
        panic!("nothing is restored");
    };
    assert!(path.exists());
}

/// Identifiers from welcome.rs and bring.rs.
pub(crate) const WELCOME_FOLDER: u64 = 903;
pub(crate) const WELCOME_IMPORT: u64 = 905;
pub(crate) const WELCOME_LIGHTROOM: u64 = 907;
pub(crate) const IMPORT: u64 = 53;
pub(crate) const BRING_CLOSE: u64 = 3200;
pub(crate) const REFERENCE: u64 = 3201;
pub(crate) const COPY: u64 = 3202;
pub(crate) const MOVE: u64 = 3203;
pub(crate) const PLACE: u64 = 3204;

#[test]
fn a_new_user_is_welcomed_until_there_is_a_folder() {
    let Some(mut test) = Test::for_pictures() else {
        return;
    };
    let gone = |t: &Test, id| t.viewer.target_rect(id).is_none();
    assert!(gone(&test, WELCOME_FOLDER) && gone(&test, WELCOME_IMPORT));
    let folder = test.shared.folders()[0].id;
    test.tap_control(Touch, SETTINGS);
    for id in [FOLDERS + 1, ROWS + 1] {
        // The buttons are further down.
        test.input(Input::Wheel([700.0, 300.0], -20.0));
        test.rest();
        test.tap_control(Touch, id);
    }
    test.until("no folder", |t| t.shared.folders().is_empty());
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert_eq!(test.viewer.scene().snapshot.folder(folder), None);
    // Before anything else, what the author promises. Nothing of it is cut off anywhere.
    assert!(gone(&test, WELCOME_FOLDER) && gone(&test, WELCOME_IMPORT));
    test.read_promise(Touch);
    for kind in [Touch, Mouse] {
        test.tap_control(kind, WELCOME_FOLDER);
        test.tap_control(kind, WELCOME_IMPORT);
        test.tap_control(kind, WELCOME_LIGHTROOM);
        let wanted = [
            Action::PickFolder(None),
            Action::PickImport,
            Action::PickLightroom,
        ];
        assert_eq!(test.viewer.take_actions(), wanted);
    }
    // On a phone there is less room.
    for size in [[360.0, 640.0], [640.0, 360.0], [320.0, 320.0]] {
        test.viewer.resize(size, 1.0);
        test.rest();
        for id in [WELCOME_FOLDER, WELCOME_IMPORT, WELCOME_LIGHTROOM] {
            let rect = test.viewer.target_rect(id).unwrap();
            assert!(rect.x >= 0.0 && rect.x + rect.w <= size[0], "{size:?}");
            assert!(rect.y >= 0.0 && rect.y + rect.h <= size[1], "{size:?}");
        }
    }
}

#[test]
fn dropped_files_are_shown_copied_or_moved() {
    let Some(mut test) = Test::new() else { return };
    let library = test.photos.with_file_name("library");
    let new = test.photos.with_file_name("new");
    std::fs::create_dir(&new).unwrap();
    let file = |i: u64| {
        let path = new.join(format!("{i}.jpg"));
        let seed = 60 + i;
        let photo = jpeg(&JpegSpec {
            seed,
            ..Default::default()
        });
        std::fs::write(&path, photo).unwrap();
        path
    };
    let files: Vec<_> = (0..4).map(file).collect();
    test.shared.library_picked(library.clone());

    // Nothing happens before the user has chosen.
    test.viewer.set_hovering(true);
    test.rest();
    test.viewer.dropped(vec![files[0].clone()]);
    test.rest();
    test.tap(Touch, [10.0, 590.0]);
    assert!(test.viewer.target_rect(REFERENCE).is_none(), "closed");
    test.viewer.dropped(vec![files[0].clone()]);
    test.rest();
    test.tap_control(Mouse, BRING_CLOSE);
    assert!(test.viewer.target_rect(REFERENCE).is_none(), "closed");
    test.viewer.dropped(vec![files[0].clone()]);
    test.rest();
    test.tap_control(Touch, PLACE);
    assert_eq!(test.viewer.take_actions(), [Action::PickLibrary]);
    assert!(!library.exists());

    test.tap_control(Touch, REFERENCE);
    test.until("the first", |t| t.viewer.scene().base.len() == 10);
    // Two at once, and one that arrives a moment later.
    test.viewer.dropped(vec![files[1].clone()]);
    test.rest();
    test.viewer.dropped(vec![files[2].clone()]);
    test.rest();
    test.tap_control(Mouse, COPY);
    let copied = "2 photos copied into the library";
    test.until("copying", |t| t.titles().contains(&copied));
    test.until("both", |t| t.viewer.scene().base.len() == 12);
    assert!(files.iter().all(|file| file.exists()));
    // Single files are in a folder of their day.
    let dated = |name: &str| {
        let folders = |folder: &Path| -> Vec<std::path::PathBuf> {
            let entries = std::fs::read_dir(folder).unwrap().flatten();
            entries
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect()
        };
        let years = folders(&library).into_iter();
        years
            .flat_map(|year| folders(&year))
            .any(|day| day.join(name).exists())
    };
    assert!(dated("1.jpg") && dated("2.jpg"));

    test.viewer.dropped(vec![files[3].clone()]);
    test.rest();
    test.tap_control(Touch, MOVE);
    let moved = "1 photo moved into the library";
    test.until("moving", |t| t.titles().contains(&moved));
    test.until("the last", |t| t.viewer.scene().base.len() == 13);
    assert!(!files[3].exists() && dated("3.jpg"));

    // The same without dropping anything, for fingers.
    test.tap_control(Touch, SETTINGS);
    test.input(Input::Wheel([700.0, 300.0], -20.0));
    test.rest();
    test.tap_control(Touch, IMPORT);
    test.rest();
    // A folder, in the window that asks where they come from.
    test.tap_control(Touch, 3321);
    assert_eq!(test.viewer.take_actions(), [Action::PickImport]);
}

#[test]
fn a_lightroom_catalog_is_imported_once_or_linked() {
    const LIGHTROOM: u64 = 54;
    const ONCE: u64 = 3201;
    const LINK: u64 = 3202;
    const LINKED: u64 = 1 << 22;
    let Some(mut test) = Test::with_files() else {
        return;
    };
    let catalog = test.photos.with_file_name("My photos.lrcat");
    let sample = Sample::new(&catalog);
    sample.root(1, &format!("{}/", test.photos.display()), None);
    sample.photo(10, 1, "", "3", "jpg", "rating = 5");
    sample.photo(11, 1, "", "4", "jpg", "pick = 1");
    drop(sample);
    let has = |t: &Test, name: &str| {
        let mut values = t.viewer.scene().snapshot.fields.values.iter();
        values.any(|v| v.name == name && v.photos.len() == 1)
    };
    for (kind, choice) in [(Touch, ONCE), (Mouse, LINK)] {
        test.tap_control(kind, SETTINGS);
        test.tap_control(kind, LIGHTROOM);
        assert_eq!(test.viewer.take_actions(), [Action::PickLightroom]);
        test.viewer.dropped(vec![catalog.clone()]);
        test.rest();
        for gone in [MOVE, PLACE] {
            assert!(test.viewer.target_rect(gone).is_none(), "is about files");
        }
        test.tap_control(kind, choice);
        test.until("the end", |t| {
            t.titles().contains(&"Lightroom catalog imported")
        });
        test.until("stars", |t| has(t, "★★★★★") && has(t, "Picked"));
    }
    test.tap_control(Mouse, SETTINGS);
    // The stars are from the first import, so the second one may still be running.
    test.until("the link", |t| t.viewer.target_rect(LINKED).is_some());
    // The settings are still sliding in.
    test.rest();
    test.tap_control(Mouse, LINKED);
    test.until("no link", |t| t.viewer.target_rect(LINKED).is_none());
    assert!(has(&test, "★★★★★"));

    // With files beside it, the question is about those.
    test.viewer.dropped(vec![catalog, test.photos.clone()]);
    test.rest();
    assert!(test.viewer.target_rect(MOVE).is_some());
}

impl Test {
    /// A frame without the engine's news: nothing that is asked for arrives, so
    /// that the test decides what does.
    pub(crate) fn unheard(&mut self) {
        self.now += self.step;
        let view = self.texture.create_view(&Default::default());
        self.viewer.frame(&mut self.shared, &view, self.now);
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
    }

    /// Longest side of a photo on screen.
    pub(crate) fn longest(&self, index: usize) -> f64 {
        let photo = &self.viewer.scene().base[index];
        photo.width.max(photo.height) as f64 * self.viewer.view().zoom
    }

    /// Sizes of the originals asked for, of one photo.
    pub(crate) fn asked(&self, index: usize) -> Vec<u32> {
        let photo = self.viewer.scene().photo_id(index);
        let asked = self.shared.originals_asked().into_iter();
        asked.filter(|a| a.0 == photo).map(|a| a.1).collect()
    }

    pub(crate) fn wheel(&mut self, index: usize, notches: f32) {
        let at = self.viewer.photo_position(index);
        self.input(Input::Wheel(at, notches));
    }
}

#[test]
fn import_asks_where_the_photos_come_from() {
    /// From importing.rs.
    const WAYS: [u64; 3] = [3321, 3322, 3323];
    let Some(mut test) = Test::new() else { return };
    let actions = [Action::PickImport, Action::PickFiles, Action::PickLightroom];
    for kind in [Mouse, Touch] {
        for (way, action) in WAYS.into_iter().zip(actions.clone()) {
            test.input(Input::Key(Key::Import));
            test.rest();
            test.viewer.take_actions();
            test.tap_control(kind, way);
            assert_eq!(test.viewer.take_actions(), [action]);
            test.rest();
            assert!(!test.viewer.has_popup());
        }
    }
}

#[test]
fn another_library_is_opened_from_the_menu_or_when_this_one_is_taken() {
    /// From toolbar.rs, menu.rs and welcome.rs.
    const MORE: u64 = 4314;
    const OPEN_LIBRARY: u64 = 3340;
    const SECOND_WINDOW: u64 = 3341;
    const OPEN: u64 = 1123;
    const CLOSE: u64 = 1124;
    const RECENT_ON_SCREEN: u64 = 3360;
    const RECENT_IN_MENU: u64 = 3350;
    let Some(mut test) = Test::new() else { return };
    for (kind, entry, new_window) in [(Mouse, OPEN_LIBRARY, false), (Touch, SECOND_WINDOW, true)] {
        test.tap_control(kind, MORE);
        test.rest();
        test.viewer.take_actions();
        test.tap_control(kind, entry);
        let open = Action::OpenLibrary { new_window };
        assert_eq!(test.viewer.take_actions(), [open]);
        test.rest();
    }
    let taken = memories_ui::Absence::InUse("elsewhere".into());
    test.shared.set_absence(Some(taken));
    test.rest();
    test.tap_control(Touch, OPEN);
    let open = Action::OpenLibrary { new_window: false };
    assert_eq!(test.viewer.take_actions(), [open]);

    // The screen can be put aside, and then there is no library. Another one is opened
    // from there, also one that was open lately.
    test.shared.set_recent_libraries(vec!["lately".into()]);
    for escape in [true, false] {
        let taken = memories_ui::Absence::InUse("elsewhere".into());
        test.shared.set_absence(Some(taken));
        test.rest();
        match escape {
            true => test.input(Input::Key(Key::Escape)),
            false => test.tap_control(Mouse, CLOSE),
        }
        test.rest();
        let closed = memories_ui::Absence::Closed;
        assert_eq!(test.shared.absence(), Some(&closed));
    }
    test.viewer.take_actions();
    test.tap_control(Touch, RECENT_ON_SCREEN);
    let lately = Action::OpenRecent("lately".into());
    assert_eq!(test.viewer.take_actions(), std::slice::from_ref(&lately));

    test.shared.set_absence(None);
    test.rest();
    test.tap_control(Mouse, MORE);
    test.rest();
    test.tap_control(Mouse, RECENT_IN_MENU);
    assert_eq!(test.viewer.take_actions(), [lately]);
}

#[test]
fn the_user_chooses_which_versions_to_hear_of() {
    const UPDATE: u64 = 1767;
    const TRACKS: u64 = 4350;
    let Some(mut test) = Test::new() else { return };
    test.quiet();
    assert_eq!(test.shared.preferences().track, Track::Release);
    let alpha = Release {
        version: "0.4.2-7".into(),
        file: None,
        page: Some("https://github.com/a/b/actions/runs/5#artifacts".into()),
    };
    test.input(Input::Key(Key::Settings));
    test.rest();
    test.tap_control(Touch, TRACKS + 2);
    test.rest();
    assert_eq!(test.shared.preferences().track, Track::Alpha);
    test.shared.show_update(Update::Found(alpha.clone()));
    test.rest();
    assert_eq!(test.titles(), ["Memories 0.4.2-7 is there"]);
    // Whoever has heard enough of it, or of all later ones, is not told again. The settings
    // still have it.
    const PASSED: u64 = 4353;
    const UPDATES: u64 = 1766;
    for control in [PASSED, UPDATES] {
        test.tap_control(Touch, control);
        // Another track takes the notice away.
        test.tap_control(Touch, TRACKS);
        test.tap_control(Touch, TRACKS + 2);
        test.shared.show_update(Update::Found(alpha.clone()));
        test.rest();
        assert_eq!(test.titles(), [""; 0]);
        test.tap_control(Touch, control);
    }
    test.shared.show_update(Update::Found(alpha.clone()));
    test.rest();
    assert_eq!(test.titles(), ["Memories 0.4.2-7 is there"]);
    // GitHub only gives it to those who are signed in, so the browser fetches it.
    test.tap_control(Touch, UPDATE);
    let page = alpha.page.clone().unwrap();
    assert_eq!(test.viewer.take_actions(), [Action::OpenPage(page)]);
    // Then not any more: it is no beta.
    test.tap_control(Mouse, TRACKS + 1);
    test.rest();
    assert_eq!(test.shared.preferences().track, Track::Beta);
    assert_eq!(test.titles(), [""; 0]);
}

#[test]
fn settings_are_found_by_typing() {
    // Identifiers from panel.rs: something from each kind of settings, and the text box.
    const MOTION: u64 = 25;
    const NOTICES: u64 = 49;
    const BACK_UP: u64 = 70;
    const EXPORT_SIZE: u64 = 86;
    const LIBRARY_TAB: u64 = 82;
    const FIELD: u64 = 4960;
    const EMPTY: u64 = 4961;
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Settings));
    test.rest();
    let kinds = |t: &Test| [MOTION, NOTICES, BACK_UP, EXPORT_SIZE].map(|id| t.there(id));
    assert_eq!(kinds(&test), [true, false, false, false]);
    // Signs that are no words stay shortcuts until something was typed.
    assert!(test.viewer.takes_text("b") && !test.viewer.takes_text("+"));

    // It does not matter which kind of settings was open, and capital letters neither.
    test.input(Input::Text("Back".into()));
    test.input(Input::Text("up".into()));
    test.rest();
    assert_eq!(kinds(&test), [false, false, true, false]);
    // All words have to be there.
    test.input(Input::Text(" longest".into()));
    test.rest();
    assert_eq!(kinds(&test), [false; 4]);
    test.input(Input::Key(Key::EraseWord));
    test.rest();
    assert_eq!(kinds(&test), [false, false, true, false]);
    test.input(Input::Key(Key::SelectAll));
    test.input(Input::Paste("longest side".into()));
    test.rest();
    assert_eq!(kinds(&test), [false, false, false, true]);
    // The sorting of photos has the same letters, and did not get them.
    assert!(test.viewer.chosen().is_empty() && test.viewer.sorting().is_none());

    // What is found can be used, and by its own name too.
    test.tap_control(Touch, EMPTY);
    test.rest();
    assert_eq!(kinds(&test), [true, false, false, false]);
    test.input(Input::Text("notifications".into()));
    test.rest();
    assert!(test.shared.preferences().notices);
    test.tap_control(Touch, NOTICES);
    assert!(!test.shared.preferences().notices);

    // Another text box takes the letters while it is open.
    test.input(Input::Key(Key::Search));
    test.rest();
    test.input(Input::Text("backup".into()));
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(!test.there(BACK_UP));

    // Escape first goes back to all settings, and then closes them.
    if !test.there(FIELD) {
        test.input(Input::Key(Key::Settings));
        test.rest();
    }
    test.input(Input::Text("export".into()));
    test.rest();
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(test.there(FIELD) && test.there(LIBRARY_TAB) && !test.there(EMPTY));
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(!test.there(FIELD) && !test.viewer.wants_text());
}

#[test]
fn what_was_said_is_exported_and_files_of_others_are_asked_about_later() {
    const EXPORT: u64 = 4346;
    const UNDO: u64 = 4347;
    const YES: u64 = 3011;
    let Some(mut test) = Test::with_files_and_pixels() else {
        return;
    };
    const THEIRS: &str =
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"></rdf:RDF>";
    let files = std::fs::read_dir(&test.photos).unwrap();
    let files: Vec<_> = files
        .map(|file| file.unwrap().path().with_extension("xmp"))
        .collect();
    for file in &files {
        std::fs::write(file, THEIRS).unwrap();
    }
    let changed = || {
        let texts = files.iter().map(std::fs::read_to_string);
        texts
            .filter(|text| text.as_ref().unwrap() != THEIRS)
            .count()
    };
    let photo = test.viewer.scene().photo_id(0);
    test.shared.assign(vec![photo], "Rating", "★★★");
    test.until("stars", |t| !t.viewer.scene().marks.is_empty());
    test.input(Input::Key(Key::Settings));
    test.rest();
    test.tap_control(Touch, EXPORT);
    test.rest();
    test.picture("export-question");
    test.tap_control(Touch, YES);
    test.until("the answer", |t| t.titles().contains(&".xmp files written"));
    test.rest();
    test.picture("export-others");
    // The file of another program stays until the user agrees.
    assert_eq!(changed(), 0);
    test.tap_control(Touch, YES);
    test.until("added", |t| t.shared.side_files == 1);
    assert_eq!(changed(), 1);
    test.quiet();
    test.input(Input::Key(Key::Settings));
    test.rest();
    test.tap_control(Touch, UNDO);
    test.rest();
    test.tap_control(Touch, YES);
    test.until("undone", |t| t.shared.side_files == 0);
    assert_eq!(changed(), 0);
}

#[test]
fn photos_without_a_copy_are_copied_to_a_second_disk() {
    const CHECK: u64 = 4399;
    let Some(mut test) = Test::with_files_and_pixels() else {
        return;
    };
    let second = test.photos.with_file_name("second");
    let all = || std::fs::read_dir(&test.photos).unwrap().flatten();
    let count = all().count();
    std::fs::create_dir_all(&second).unwrap();
    let one = all().next().unwrap().path();
    std::fs::copy(&one, second.join("renamed.jpg")).unwrap();
    test.input(Input::Key(Key::Settings));
    test.rest();
    test.tap_control(Mouse, CHECK);
    assert_eq!(test.viewer.take_actions(), [Action::PickSecondDisk]);
    test.shared.second_disk_picked(second.clone());
    test.until("what it found", |t| t.viewer.has_popup());
    // Nothing is copied before the user says so.
    assert_eq!(std::fs::read_dir(&second).unwrap().count(), 1);
    test.rest();
    test.picture("second-disk");
    test.tap_control(Mouse, 3012);
    let name = test.photos.file_name().unwrap().to_owned();
    test.until("the copies", |t| !t.shared.second_disk_busy);
    let copies = std::fs::read_dir(second.join(name)).unwrap().count();
    assert_eq!(copies, count - 1);
    test.shared.second_disk_picked(second);
    test.until("that all have one", |t| t.viewer.has_popup());
}

/// It only makes lists, and what was rejected is not suggested again.
#[test]
fn photos_to_do_without_are_suggested() {
    const CLEAN_UP: u64 = 4396;
    const FIRST: u64 = 3011;
    let Some(mut test) = Test::with_files_and_pixels() else {
        return;
    };
    // Broad waves: nothing in it is sharp.
    let (width, height) = (900u32, 600u32);
    let mut image = memories_codec::image::Image::new(width, height);
    for (i, pixel) in image.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = (i as u32 % width, i as u32 / width);
        let wave = (x as f32 / 14.0).sin() * (y as f32 / 17.0).cos();
        pixel.fill((128.0 + 110.0 * wave) as u8);
    }
    let blurred = memories_codec::encode::jpeg(&image, 90, None).unwrap();
    std::fs::write(test.photos.join("waves.jpg"), blurred).unwrap();
    let screen = jpeg(&JpegSpec {
        seed: 77,
        ..Default::default()
    });
    std::fs::write(test.photos.join("Screenshot_20260101.jpg"), screen).unwrap();
    test.input(Input::Key(Key::Rescan));
    let before = test.viewer.scene().base.len();
    test.until("two more", |t| {
        t.viewer.scene().base.len() == before + 2 && t.shared.progress().thumbs_left == 0
    });
    test.quiet();

    let look = |test: &mut Test| {
        test.input(Input::Key(Key::Settings));
        test.rest();
        test.tap_control(Mouse, CLEAN_UP);
        test.until("the lists", |t| t.viewer.target_rect(FIRST).is_some());
        test.rest();
    };
    look(&mut test);
    test.picture("cleanup");
    test.viewer.take_actions();
    let button = test.center(FIRST);
    test.input(Input::Down(Mouse, 7, button));
    test.input(Input::Up(Mouse, 7, button));
    test.frame();
    let actions = test.viewer.take_actions();
    let [Action::OpenTab(id, title)] = &actions[..] else {
        panic!("no tab: {actions:?}")
    };
    assert_eq!(title, "Blurred photos");
    let view = Viewer::with_id(&test.shared, *id, SIZE.map(|side| side as f32), 1.0);
    let main = std::mem::replace(&mut test.viewer, view);
    test.windows.push(main);
    test.until("the blurred one", |t| t.viewer.scene().base.len() == 1);
    assert!(test.viewer.scene().marks.is_empty(), "nothing is rejected");
    test.rest();
    // Once it is rejected, only the other one is left.
    let blurred = test.viewer.scene().photo_id(0);
    test.watch(0);
    test.input(Input::Key(Key::Flag(false)));
    test.viewer = test.windows.pop().unwrap();
    test.until("rejected", |t| {
        t.viewer.scene().marks.contains_key(&blurred)
    });
    test.rest();
    look(&mut test);
    assert!(!test.there(FIRST + 1));
}
