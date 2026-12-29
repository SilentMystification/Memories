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
        // The other eye would be as far from it as both are from each other.
        apart > 60.0 && same < apart / 4.0
    });
    assert!(right, "{all:?}");
}
