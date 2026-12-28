use super::*;

#[test]
fn backups_are_made_and_restored_from_the_settings() {
    const NOW: u64 = 70;
    const FILE: u64 = 71;
    const FOLDER: u64 = 72;
    const RESTORE: u64 = 1 << 23;
    const YES: u64 = 3011;
    let Some(mut test) = Test::new() else { return };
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

/// The levels belong to the whole process, so this is the only test that changes them.
#[test]
fn the_log_has_two_levels() {
    use memories_log::{levels, LevelFilter, Levels};
    const LOG: u64 = 56;
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Settings));
    test.rest();
    test.reveal(LOG + 1);
    let rect = test.viewer.target_rect(LOG + 1).unwrap();
    // The right end is everything.
    test.tap(Touch, [rect.x + rect.w - 2.0, rect.center()[1]]);
    let (console, file) = (LevelFilter::Off, LevelFilter::Trace);
    assert_eq!(levels(), Levels { console, file });
    assert_eq!(test.shared.preferences().log, levels());
    let rect = test.viewer.target_rect(LOG).unwrap();
    test.tap(Mouse, rect.center());
    assert!(levels().console > LevelFilter::Off && levels().file == file);
    for _ in 0..2 {
        test.input(Input::Key(Key::Undo));
        test.rest();
    }
    test.until("both off", |_| levels() == Levels::OFF);
}

/// The recorder belongs to the whole process, so this is the only test that uses it.
#[test]
fn the_speed_is_recorded_and_saved() {
    const RECORD: u64 = 48;
    let Some(mut test) = Test::new() else { return };
    let folder = test._dir.path().join("data").join("profiles");
    // Once with Shift+F4, once with a finger.
    for (number, key) in [(1, true), (2, false)] {
        if key {
            test.input(Input::Key(Key::Profile));
            test.until("a notice", |t| t.titles().contains(&"Recording the speed"));
            test.input(Input::Key(Key::Rescan));
            test.frame();
            test.input(Input::Key(Key::Profile));
        } else {
            test.input(Input::Key(Key::Settings));
            test.rest();
            test.tap_control(Touch, RECORD);
            test.until("a notice", |t| t.titles().contains(&"Recording the speed"));
            test.input(Input::Key(Key::Rescan));
            test.tap_control(Touch, RECORD);
        }
        test.until("the file", |t| t.titles().contains(&"Recording saved"));
        let file = folder.join(format!("profile-{number}.json"));
        let path = file.display().to_string();
        assert!(test.shared.notices().any(|n| n.note == path), "{path}");
        let trace = std::fs::read_to_string(&file).unwrap();
        for part in ["frame", "frame: plan", "take news", "engine: command"] {
            assert!(trace.contains(&format!("{{\"name\":\"{part}\"")), "{part}");
        }
        // It may be sent to somebody.
        assert!(!trace.contains(".jpg") && !trace.contains("photos/"));
        assert!(file.with_extension("txt").exists());
    }
}

#[test]
fn the_debug_overlay_measures_only_while_it_is_on() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    // The photos drift otherwise, and so do the pixels around them.
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, MOTION);
    test.tap_control(Mouse, CLOSE);
    let plain = test.pixels();
    assert_eq!(test.shared.measurements(), None);
    assert_eq!(test.viewer.overlay_rect(), None);

    test.input(Input::Key(Key::Debug));
    assert!(test.shared.is_measuring());
    test.until("two measurements", |t| !t.shared.is_measuring());
    test.rest();
    // In the lower left corner, but clear of the line with the photo's text.
    let rect = test.viewer.overlay_rect().unwrap();
    assert_eq!(rect.x, 12.0);
    assert!(rect.y > 60.0 && rect.x + rect.w < 400.0, "{rect:?}");
    assert_eq!(rect.y + rect.h, 600.0 - 12.0 - 40.0 - 12.0);
    let line = (SIZE[0] * 4).next_multiple_of(256) as usize / 4;
    let pixel = |all: &[u32], x: f32, y: f32| all[y as usize * line + x as usize];
    let with = test.pixels();
    let [x, y] = rect.center();
    for at in [[rect.x + 5.0, rect.y + 20.0], [x, rect.y + rect.h - 3.0]] {
        let [before, after] = [&plain, &with].map(|all| pixel(all, at[0], at[1]));
        assert_ne!(before, after, "nothing drawn at {at:?}");
    }
    assert_eq!(pixel(&plain, 790.0, 590.0), pixel(&with, 790.0, 590.0));

    // It asks for no frames, and does not keep the pointer from the photos.
    assert!(!test.frame());
    let before = test.viewer.view();
    test.input(Input::Wheel([x, y], 1.0));
    test.rest();
    assert!(test.viewer.view().zoom > before.zoom);
    test.input(Input::Down(Mouse, 7, [x, y]));
    test.input(Input::Move(Mouse, 7, [x + 40.0, y]));
    assert_ne!(test.viewer.view().x, before.x);
    test.input(Input::Up(Mouse, 7, [x + 40.0, y]));
    test.rest();

    // Nor does it measure while no window can be seen.
    test.shared.set_hidden(true);
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1500) {
        test.frame();
    }
    assert_eq!(test.shared.measurements(), Some(0));
    test.shared.set_hidden(false);
    test.until("measuring again", |t| !t.shared.is_measuring());

    // The same key turns it off, and then nothing is measured any more.
    test.input(Input::Key(Key::Debug));
    test.frame();
    assert_eq!(test.shared.measurements(), None);
    assert_eq!(test.viewer.overlay_rect(), None);

    // The switch in the settings does the same, for those without a keyboard.
    for kind in [Touch, Mouse] {
        test.tap_control(kind, SETTINGS);
        // It is at the end of the panel, which is taller than the window.
        test.input(Input::Wheel([700.0, 300.0], -100.0));
        test.rest();
        test.tap_control(kind, OVERLAY);
        assert!(test.shared.measurements().is_some(), "{kind:?}");
        test.tap_control(kind, OVERLAY);
        assert_eq!(test.shared.measurements(), None);
        test.tap_control(kind, CLOSE);
    }
}

#[test]
fn the_debug_overlay_draws_what_was_measured() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    // Alone, so that nothing shines through.
    test.input(Input::Wheel([400.0, 300.0], -40.0));
    test.rest();
    test.input(Input::Key(Key::Debug));
    let gpu = |name: &str, load, memory_total| GpuLoad {
        name: name.into(),
        load,
        memory_used: Some(1 << 30),
        memory_total,
    };
    let stats = Stats {
        threads: Some(59),
        memory: Some(Memory {
            total: 32 << 30,
            available: 8 << 30,
            app: 8 << 30,
        }),
        gpus: vec![
            gpu(
                "NVIDIA GeForce RTX 4070 Laptop GPU",
                Some(0.5),
                Some(8 << 30),
            ),
            gpu("Intel(R) Iris(R) Xe Graphics", None, None),
        ],
        disk: Some(Transfer {
            read: 1.5e9,
            write: 2e6,
        }),
        last_original: Some((123.4, 6000, 4000)),
        ..Default::default()
    };
    // The engine measures as well, but its news are not taken in between.
    test.shared.give_measurement(stats.clone(), test.now);
    test.shared.give_measurement(stats, test.now + 1.0);
    let view = test.texture.create_view(&Default::default());
    test.viewer.frame(&mut test.shared, &view, test.now);
    let rect = test.viewer.overlay_rect().unwrap();
    let pixels = test.pixels();
    let line = (SIZE[0] * 4).next_multiple_of(256) as usize / 4;
    let at = |x: f32, y: f32| pixels[(rect.y + y) as usize * line + (rect.x + x) as usize];
    // The pie, from the top on: a quarter for the app, two for others, one free.
    let slice = |turn: f32| {
        let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
        at(39.0 + 15.0 * sin, 39.0 - 15.0 * cos)
    };
    // Its colors are those of the squares beside the names.
    let near = |a: u32, b: u32| {
        let pairs = a.to_le_bytes().into_iter().zip(b.to_le_bytes());
        pairs.map(|(a, b)| a.abs_diff(b)).max().unwrap() <= 4
    };
    for (row, turns) in [&[0.03, 0.12, 0.22][..], &[0.28, 0.5, 0.72], &[0.78, 0.97]]
        .iter()
        .enumerate()
    {
        let legend = at(82.0, 21.0 + 18.0 * row as f32);
        for turn in *turns {
            assert!(near(slice(*turn), legend), "{row}: {turn}");
        }
    }
    let colors = [0.12, 0.5, 0.9].map(slice);
    assert!(!near(colors[0], colors[1]) && !near(colors[1], colors[2]));
    // The bar of the first GPU is half full, and that of the second is empty.
    let bar = 12.0 + 54.0 + 8.0 + 36.0 + 8.0 + 18.0 + 2.5;
    assert!(near(at(100.0, bar), colors[0]), "filled");
    assert!(!near(at(200.0, bar), colors[0]), "not filled");
    assert!(!near(at(20.0, bar + 49.0), colors[0]), "not reported");
}

#[test]
fn the_debug_overlay_fits_into_small_windows() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Debug));
    test.until("two measurements", |t| !t.shared.is_measuring());
    for size in [[320.0, 600.0], [800.0, 300.0], [200.0, 130.0]] {
        test.viewer.resize(size, 1.0);
        test.frame();
        let rect = test.viewer.overlay_rect().unwrap();
        assert!(rect.x + rect.w <= size[0], "{rect:?} in {size:?}");
        assert!(
            rect.y >= 0.0 && rect.y + rect.h <= size[1],
            "{rect:?} in {size:?}"
        );
    }
}

#[test]
fn controls_stay_clear_of_what_a_phone_covers() {
    let Some(mut test) = Test::new() else { return };
    let insets = [30.0, 90.0, 20.0, 40.0];
    test.viewer.set_insets(insets);
    test.viewer
        .set_tabs(&["Library", "Rome", "Oslo", "Paris"], 2);
    test.shared.report_problem("The disk is full");
    test.rest();
    let [w, h] = SIZE.map(|side| side as f32);
    let check = |test: &Test, ids: &[u64]| {
        for id in ids {
            let rect = test.viewer.target_rect(*id);
            let r = rect.unwrap_or_else(|| panic!("control {id} is not there"));
            let inside = r.x >= insets[0] && r.y >= insets[1];
            let inside = inside && r.x + r.w <= w - insets[2] && r.y + r.h <= h - insets[3];
            assert!(inside, "{id}: {r:?}");
        }
    };
    check(
        &test,
        &[900, 901, 902, TABS, TABS + 2, CLOSE_TAB, test.card()],
    );
    let free = |at: &Point| at[0] < 380.0 && (200.0..420.0).contains(&at[1]);
    let mut places = (0..9).map(|i| test.viewer.photo_position(i));
    let at = places.find(free).expect("a photo beside all controls");
    test.menu(Touch, at);
    check(&test, &[MENU_PHOTO, GROUP_TAB, ASSIGN_GROUP]);
    test.tap_control(Touch, ASSIGN_PHOTO);
    check(&test, &[PICKER_KEYS, PICKER_KEYS + 38]);
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.tap_control(Touch, SETTINGS);
    test.input(Input::Wheel([600.0, 300.0], -7.0));
    test.rest();
    check(&test, &[CLOSE, MOTION]);
}

/// Identifiers from welcome.rs and bring.rs.
pub(crate) const WELCOME_FOLDER: u64 = 903;
pub(crate) const WELCOME_IMPORT: u64 = 905;
pub(crate) const WELCOME_DONE: u64 = 906;
pub(crate) const WELCOME_LIGHTROOM: u64 = 907;
pub(crate) const SETUP: u64 = 33;
pub(crate) const IMPORT: u64 = 53;
pub(crate) const BRING_CLOSE: u64 = 3200;
pub(crate) const REFERENCE: u64 = 3201;
pub(crate) const COPY: u64 = 3202;
pub(crate) const MOVE: u64 = 3203;
pub(crate) const PLACE: u64 = 3204;

#[test]
fn a_new_user_is_welcomed_until_there_is_a_folder() {
    let Some(mut test) = Test::with_pixels() else {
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
    let Some(mut test) = Test::new() else { return };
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

    /// An original of one of the photos, as if it had been decoded.
    pub(crate) fn give(&mut self, index: usize, width: u32, full: bool) {
        let photo = self.viewer.scene().photo_id(index);
        let height = width * 2 / 3;
        self.shared.give_original(Original {
            key: 0,
            photo,
            width,
            height,
            orientation: 1,
            rgba: vec![200; (width * height * 4) as usize],
            full,
            substitute: false,
        });
    }
}

#[test]
fn any_photo_fills_the_window_with_f4_and_with_the_die() {
    const DIE: u64 = 4313;
    let Some(mut test) = Test::new() else { return };
    assert_eq!(test.viewer.focused(), None);
    let mut seen = std::collections::HashSet::new();
    let mut before = None;
    for turn in 0..6 {
        // Once with F4, once with a finger.
        match turn % 2 {
            0 => test.input(Input::Key(Key::Random)),
            _ => test.tap_control(Touch, DIE),
        }
        test.rest();
        let now = test.viewer.focused();
        assert!(now.is_some() && now != before, "another one: {now:?}");
        seen.insert(now);
        before = now;
    }
    assert!(seen.len() > 2, "{seen:?}");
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
