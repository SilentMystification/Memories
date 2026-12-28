use super::*;

pub(crate) const FIND_STARS: u64 = 1130;
pub(crate) const FIND_COLORS: u64 = 1140;
pub(crate) const FIND_FLAGS: u64 = 1150;
pub(crate) const FIND_CLEAR: u64 = 1156;

#[test]
fn filters_narrow_down_the_library() {
    let Some(mut test) = Test::new() else { return };
    // Four stars and red, two stars, and one that is picked.
    for (index, keys) in [
        (1, vec![Key::Digit(4), Key::Digit(6)]),
        (3, vec![Key::Digit(2)]),
        (5, vec![Key::Flag(true)]),
    ] {
        test.tap(Mouse, test.viewer.photo_position(index));
        for key in keys {
            test.input(Input::Key(key));
        }
        test.rest();
    }
    test.until("the marks", |t| t.viewer.scene().marks.len() == 3);
    test.quiet();
    for kind in [Touch, Mouse] {
        test.tap_control(kind, SEARCH);
        test.tap_control(kind, FIND_STARS + 1);
        test.until("exactly two stars", |t| t.shown() == 1);
        test.tap_control(kind, FIND_STARS + 2);
        test.until("no photo has three", |t| t.shown() == 0);
        test.tap_control(kind, FIND_STARS + 3);
        test.until("four", |t| t.shown() == 1);
        test.tap_control(kind, FIND_COLORS);
        test.until("and red", |t| t.viewer.scene().search.contains("color:red"));
        assert_eq!(test.shown(), 1);
        // The same again takes it away.
        test.tap_control(kind, FIND_STARS + 3);
        test.until("only red", |t| {
            t.viewer.scene().search.trim() == "color:red"
        });
        test.tap_control(kind, FIND_COLORS + 1);
        test.until("yellow", |t| t.shown() == 0);
        test.tap_control(kind, FIND_COLORS + 1);
        test.until("all", |t| t.shown() == 9);
        test.tap_control(kind, FIND_FLAGS + 1);
        test.until("rejected", |t| t.shown() == 0);
        test.tap_control(kind, FIND_FLAGS);
        test.until("picked instead", |t| t.shown() == 1);
        test.tap_control(kind, FIND_CLEAR);
        test.until("all again", |t| t.shown() == 9);
        test.tap_control(kind, FIND_FLAGS + 2);
        test.until("without stars", |t| t.shown() == 7);
        // Closing keeps it, also with Escape. Only then Escape shows all again.
        test.tap_control(kind, CLOSE_FINDER);
        assert!(!test.viewer.wants_text() && test.shown() == 7);
        assert!(test.viewer.target_rect(LEAVE_SEARCH).is_some());
        test.input(Input::Key(Key::Search));
        test.rest();
        test.input(Input::Key(Key::Escape));
        test.rest();
        assert!(!test.viewer.wants_text() && test.shown() == 7);
        test.input(Input::Key(Key::Escape));
        test.until("all at the end", |t| t.shown() == 9);
        test.rest();
    }
    // Without a pointer: to the first star of the filter, and press it.
    test.input(Input::Key(Key::Search));
    test.rest();
    for _ in 0..40 {
        if test.viewer.focused_control() == Some(FIND_STARS) {
            break;
        }
        test.input(Input::Key(Key::Tab(false)));
        test.frame();
    }
    assert_eq!(test.viewer.focused_control(), Some(FIND_STARS));
    test.input(Input::Key(Key::Enter));
    test.until("exactly one star, which none has", |t| {
        t.viewer.scene().search.trim() == "★" && t.shown() == 0
    });
    // The key that opens it closes it as well.
    test.input(Input::Key(Key::Search));
    test.rest();
    assert!(!test.viewer.wants_text() && test.shown() == 0);
}

#[test]
fn photos_are_exported_from_the_menu() {
    use memories_engine::ExportFormat;
    const EXPORT: u64 = 956;
    const FOLDER: u64 = 84;
    const EACH_TIME: u64 = 85;
    let Some(mut test) = Test::new() else { return };
    let out = test.photos.with_file_name("out");
    std::fs::create_dir(&out).unwrap();
    let files = |ending: &str| {
        let entries = std::fs::read_dir(&out).unwrap().flatten();
        entries
            .filter(|e| e.path().extension().is_some_and(|other| other == ending))
            .count()
    };
    for (kind, id, format, ending) in [
        (Touch, EXPORT, ExportFormat::Jpeg, "jpg"),
        (Mouse, EXPORT + 1, ExportFormat::Png, "png"),
    ] {
        let photo = test.viewer.scene().photo_id(2);
        test.menu(kind, test.viewer.photo_position(2));
        test.tap_control(kind, id);
        // Without a folder, the user is asked.
        let what = Some((vec![photo], format));
        let asked = test.viewer.take_actions();
        assert_eq!(asked, [Action::PickExportFolder(what.clone())]);
        assert_eq!(files(ending), 0);
        test.shared.export_picked(what, out.clone());
        let title = format!("1 photo exported as {}", format.name());
        test.until("the export", |t| t.titles().contains(&title.as_str()));
        assert_eq!(files(ending), 1);
        assert!(test.shared.preferences().export.folder.is_none());
        test.quiet();
    }
    // With one, it goes ahead.
    test.tap_control(Touch, SETTINGS);
    test.tap_control(Touch, FOLDER);
    let asked = test.viewer.take_actions();
    assert_eq!(asked, [Action::PickExportFolder(None)]);
    test.shared.export_picked(None, out.clone());
    test.tap_control(Touch, CLOSE);
    test.menu(Mouse, test.viewer.photo_position(4));
    test.tap_control(Mouse, EXPORT);
    assert!(test.viewer.take_actions().is_empty());
    test.until("the second", |_| files("jpg") == 2);
    test.quiet();
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, EACH_TIME);
    assert!(test.shared.preferences().export.folder.is_none());
}

#[test]
fn the_new_settings_change_what_they_say() {
    const SIZE_OF_EXPORTS: u64 = 86;
    const QUALITY: u64 = 87;
    const MEMORY: u64 = 88;
    const CHANGES: u64 = 4100;
    const IMPORTS: u64 = 89;
    let Some(mut test) = Test::new() else { return };
    for kind in [Touch, Mouse] {
        test.tap_control(kind, SETTINGS);
        for (id, share) in [(SIZE_OF_EXPORTS, 0.01), (QUALITY, 0.99), (MEMORY, 0.99)] {
            test.reveal(id);
            let rect = test.viewer.target_rect(id).unwrap();
            let at = [rect.x + rect.w * share, rect.center()[1]];
            test.tap(kind, at);
        }
        let now = test.shared.preferences();
        assert_eq!((now.export.longest, now.export.quality), (1024, 100));
        assert_eq!(now.settings.photo_memory, 4096);
        assert!(!now.export.plain);
        test.tap_control(kind, CHANGES);
        assert!(test.shared.preferences().export.plain);
        test.tap_control(kind, IMPORTS);
        assert_eq!(test.viewer.take_actions(), [Action::PickLibrary]);
        test.shared.change_preferences(Default::default());
        test.tap_control(kind, CLOSE);
    }
}

/// The first of three buttons, from stereo.rs.
pub(crate) const EYES: u64 = 1120;

impl Test {
    /// Adds a file for 3D, whose picture for the right eye looks different, and one that has
    /// only one picture. Returns their places in the scene.
    pub(crate) fn add_stereo(&mut self) -> [usize; 2] {
        let picture = |seed, height| {
            jpeg(&JpegSpec {
                width: 480,
                height,
                seed,
                ..Default::default()
            })
        };
        let file = mpo(
            &[picture(20, 480), picture(34, 480)],
            Views::Numbered([1, 2]),
        );
        std::fs::write(self.photos.join("both.mpo"), file).unwrap();
        std::fs::write(self.photos.join("one.mpo"), picture(22, 320)).unwrap();
        self.shared.look_again();
        self.until("files for 3D", |t| {
            t.shared.progress().thumbs_done == 11 && t.viewer.scene().base.len() == 11
        });
        self.step = 0.2;
        self.shared.dismiss_notices();
        self.rest();
        self.step = 1.0 / 60.0;
        self.rest();
        let scene = self.viewer.scene();
        let found = |square: bool| {
            let mut all = 0..scene.base.len();
            let fits = |i: &usize| {
                let photo = scene.base[*i];
                scene.kinds(*i) == ["MPO"] && (photo.width == photo.height) == square
            };
            all.find(fits).unwrap()
        };
        [found(true), found(false)]
    }

    pub(crate) fn open(&mut self, index: usize) {
        self.input(Input::Key(Key::Home));
        self.rest();
        let at = self.viewer.photo_position(index);
        self.double_tap(Mouse, at);
        assert_eq!(self.viewer.focused(), Some(index));
        // From the size of its thumbnail to the whole window.
        self.input(Input::Key(Key::Enter));
        self.rest();
    }

    /// For what arrives a little after a photo was opened.
    pub(crate) fn wait(&mut self) {
        for _ in 0..40 {
            self.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        self.rest();
    }
}

#[test]
fn pictures_for_3d_show_each_eye_and_what_is_between() {
    let Some(mut test) = Test::new() else { return };
    let [both, one] = test.add_stereo();
    let there = |t: &Test| t.viewer.target_rect(EYES).is_some();
    assert!(!there(&test), "not while nothing is open");
    let plain = (0..11).find(|i| ![both, one].contains(i)).unwrap();
    for index in [plain, one] {
        test.open(index);
        test.wait();
        assert!(!there(&test), "nothing for the other eye");
        test.input(Input::Key(Key::Eyes));
        test.rest();
        assert_eq!(test.viewer.eyes().0, None);
    }

    test.open(both);
    test.until("the control", there);
    test.rest();
    let rect = test.viewer.eyes_rect().unwrap();
    assert!(rect.x >= 0.0 && rect.y >= 0.0 && rect.y + rect.h <= 600.0);
    for i in 0..3 {
        let button = test.viewer.target_rect(EYES + i).unwrap();
        assert!(button.w >= 48.0 && button.h >= 48.0, "{button:?}");
    }
    for label in test.viewer.corner_labels() {
        assert!(!label.overlaps(&rect), "{label:?} and {rect:?}");
    }

    // The picture stays where it is, so what is held is beside the control.
    let on_it = [350.0, 250.0];
    for kind in [Touch, Mouse] {
        for (i, mode, tilt) in [(1, StereoMode::Right, 1.0), (0, StereoMode::Left, -1.0)] {
            let at = test.center(EYES + i);
            test.tap(kind, at);
            assert_eq!(test.viewer.eyes(), (Some(mode), tilt), "{kind:?}");
            assert_eq!(test.viewer.focused(), Some(both), "still open");
        }
        let at = test.center(EYES + 2);
        test.tap(kind, at);
        assert_eq!(test.viewer.eyes().0, Some(StereoMode::Deep));

        // Dragging tilts, and does not move the picture.
        let view = test.viewer.view();
        let hold = |t: &mut Test| {
            (0..90).for_each(|_| {
                t.frame();
            })
        };
        test.input(Input::Down(kind, 7, on_it));
        test.input(Input::Move(kind, 7, [on_it[0] - 400.0, on_it[1] + 40.0]));
        hold(&mut test);
        assert_eq!(test.viewer.eyes().1, -1.2, "beyond the left eye");
        test.input(Input::Move(kind, 7, [on_it[0] + 400.0, on_it[1]]));
        hold(&mut test);
        assert_eq!(test.viewer.eyes().1, 1.2, "beyond the right eye");
        assert_eq!(test.viewer.view(), view);
        test.input(Input::Up(kind, 7, [on_it[0] + 400.0, on_it[1]]));
        hold(&mut test);
        assert!(test.viewer.eyes().1 < 1.1, "it comes back");
        hold(&mut test);
        let tilt = test.viewer.eyes().1;
        hold(&mut test);
        assert!(test.viewer.eyes().1 != tilt, "and sways");
        assert_eq!(test.viewer.view(), view);
        assert_eq!(test.viewer.focused(), Some(both));

        // Beside it, everything moves as it does everywhere.
        let beside = [30.0, 300.0];
        test.input(Input::Down(kind, 7, beside));
        test.input(Input::Move(kind, 7, [beside[0] + 40.0, beside[1]]));
        assert!(test.viewer.view().x < view.x, "{kind:?}");
        test.input(Input::Cancel);
        test.open(both);
    }

    // Two fingers zoom also in 3D.
    let view = test.viewer.view();
    test.input(Input::Down(Touch, 1, [300.0, 200.0]));
    test.input(Input::Down(Touch, 2, [500.0, 200.0]));
    test.input(Input::Move(Touch, 1, [250.0, 200.0]));
    test.input(Input::Move(Touch, 2, [550.0, 200.0]));
    assert!((test.viewer.view().zoom / view.zoom - 1.5).abs() < 0.01);
    test.input(Input::Up(Touch, 1, [250.0, 200.0]));
    test.input(Input::Up(Touch, 2, [550.0, 200.0]));

    // With keys, and without movement of its own.
    test.input(Input::Key(Key::Settings));
    test.rest();
    test.tap_control(Mouse, MOTION);
    assert!(!test.shared.preferences().moves());
    test.input(Input::Key(Key::Settings));
    test.open(both);
    let mut modes = Vec::new();
    for _ in 0..3 {
        test.input(Input::Key(Key::Eyes));
        test.rest();
        modes.push(test.viewer.eyes().0.unwrap());
    }
    let expected = [StereoMode::Left, StereoMode::Right, StereoMode::Deep];
    assert_eq!(modes, expected);
    let before = test.viewer.eyes().1;
    test.input(Input::Key(Key::Tilt(true)));
    test.rest();
    let after = test.viewer.eyes().1;
    assert!((after - before - 0.35).abs() < 0.01, "{before} {after}");
    test.input(Input::Key(Key::Tilt(false)));
    test.rest();
    test.wait();
    assert!((test.viewer.eyes().1 - before).abs() < 0.01, "it stays");
    assert_eq!(test.viewer.focused(), Some(both));

    // Another photo has nothing of it.
    test.open(plain);
    test.wait();
    assert!(!there(&test));
}

#[test]
fn each_eye_sees_its_own_picture() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let [both, _] = test.add_stereo();
    test.open(both);
    test.until("the control", |t| t.viewer.target_rect(EYES).is_some());
    // The flat picture is as sharp as each eye then.
    test.until("the photo", |t| {
        let layers = t.viewer.layers(both);
        matches!(
            layers[..],
            [(Layer::Thumb(512..), _)] | [.., (Layer::Original, 1.0)]
        )
    });
    test.rest();
    // The middle, without the control.
    let middle = |t: &mut Test| -> Vec<u32> {
        t.input(Input::Move(Mouse, 7, [5.0, 300.0]));
        t.rest();
        let pixels = t.pixels();
        let rows = pixels.chunks(800).skip(150).take(250);
        rows.flat_map(|row| row[300..500].to_vec()).collect()
    };
    let difference = |a: &[u32], b: &[u32]| {
        let one = |(a, b): (&u32, &u32)| -> u32 {
            let bytes = a.to_le_bytes().into_iter().zip(b.to_le_bytes());
            bytes.map(|(a, b)| a.abs_diff(b) as u32).sum()
        };
        a.iter().zip(b).map(one).sum::<u32>() as f64 / a.len() as f64
    };
    // The engine can still arrange the photos while they are compared, which moves them by a
    // part of a pixel. Then all is looked at again.
    let mut all = Vec::new();
    let right = (0..5).any(|_| {
        let plain = middle(&mut test);
        let mut seen = Vec::new();
        for i in 0..2 {
            let at = test.center(EYES + i);
            test.tap(Touch, at);
            seen.push(middle(&mut test));
        }
        let apart = difference(&seen[0], &seen[1]);
        let same = difference(&seen[0], &plain);
        all.push((same, apart));
        test.open(both);
        test.until("the control", |t| t.viewer.target_rect(EYES).is_some());
        apart > 60.0 && same < apart / 8.0
    });
    assert!(right, "{all:?}");
}
