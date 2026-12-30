use super::*;

/// From menu.rs in `ui`.
pub(crate) const COPY_FILES: u64 = 1737;
pub(crate) const COPY_JPEG: u64 = 1738;
pub(crate) const FILES: u64 = 1760;

#[test]
fn files_are_copied_to_the_clipboard() {
    let Some(mut test) = Test::with_files() else {
        return;
    };
    let copied = |t: &mut Test| -> Vec<std::path::PathBuf> {
        let start = Instant::now();
        loop {
            match t.viewer.take_actions().pop() {
                Some(Action::CopyFiles(files, _)) => return files,
                Some(other) => panic!("{other:?}"),
                None => t.frame(),
            };
            assert!(start.elapsed() < HANGS);
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    // One file: at once.
    let at = test.viewer.photo_position(4);
    test.input(Input::Secondary(at));
    test.rest();
    test.tap_control(Mouse, COPY_FILES);
    let one = copied(&mut test);
    assert!(one.len() == 1 && one[0].is_file(), "{one:?}");

    // Keys do the same for the photo that is selected.
    for key in [Key::CopyFile, Key::CopyJpeg] {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.tap(Mouse, test.viewer.photo_position(4));
        test.rest();
        test.input(Input::Key(key));
        let by_key = copied(&mut test);
        assert_eq!(by_key.len(), 1, "{by_key:?}");
    }
    test.input(Input::Key(Key::Home));
    test.rest();

    // Others can be converted, in the same line of the menu.
    test.input(Input::Secondary(at));
    test.rest();
    assert!(!test.there(COPY_JPEG), "it is one");
    test.input(Input::Key(Key::Escape));
    test.rest();
    let mut image = memories_codec::image::Image::new(300, 200);
    image.rgb.fill(90);
    let png = memories_codec::encode::png(&image).unwrap();
    std::fs::write(test.photos.join("other.png"), png).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the PNG", |t| {
        t.viewer.scene().base.len() == 10 && t.shared.progress().is_idle()
    });
    test.quiet();
    test.rest();
    let scene = test.viewer.scene();
    let index = (0..10).find(|i| scene.kinds(*i) == ["PNG"]).unwrap();
    for (kind, id, name) in [
        (Touch, COPY_JPEG, "other.jpg"),
        (Mouse, COPY_FILES, "other.png"),
    ] {
        // No card about the last copy lies on the photo.
        test.quiet();
        test.input(Input::Secondary(test.viewer.photo_position(index)));
        test.rest();
        test.picture("pair");
        let [left, right] = [COPY_FILES, COPY_JPEG].map(|id| test.viewer.target_rect(id).unwrap());
        assert!(left.y == right.y && left.x + left.w < right.x);
        assert!([left, right].iter().all(|r| r.w >= 47.9 && r.h >= 47.9));
        test.tap_control(kind, id);
        let files = copied(&mut test);
        assert!(files.len() == 1 && files[0].ends_with(name), "{files:?}");
        test.rest();
    }

    // A copy of it in another folder, so another menu asks which.
    std::fs::create_dir(test.photos.join("Backup")).unwrap();
    let copy = test.photos.join("Backup").join(one[0].file_name().unwrap());
    std::fs::copy(&one[0], &copy).unwrap();
    test.input(Input::Key(Key::Rescan));
    let both = |t: &Test| {
        let scene = t.viewer.scene();
        (0..scene.base.len()).find(|i| scene.copies_of(*i).len() == 2)
    };
    test.until("the copy", |t| {
        both(t).is_some() && t.shared.progress().is_idle()
    });
    test.quiet();
    test.rest();
    let mut each = Vec::new();
    for (kind, entry) in [(Touch, 1), (Mouse, 2), (Mouse, 0)] {
        let at = test.viewer.photo_position(both(&test).unwrap());
        test.input(Input::Secondary(at));
        test.rest();
        test.tap_control(kind, COPY_FILES);
        test.until("the second menu", |t| t.there(FILES + 2));
        assert!(!test.there(COPY_FILES) && !test.there(FILES + 3));
        test.rest();
        test.picture("files");
        test.tap_control(kind, FILES + entry);
        each.push(copied(&mut test));
    }
    let all = each.pop().unwrap();
    assert_eq!(all, each.concat(), "one, the other, and both");
    assert!(all.len() == 2 && all.contains(&one[0]) && all.contains(&copy));
}

#[test]
fn opening_a_photo_asks_for_it_at_once() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Enter));
    test.unheard();
    let open = test.viewer.focused().unwrap();
    assert!(test.viewer.is_heading());
    assert!(test.longest(open) < 512.0);
    assert_eq!(test.asked(open), [900]);
}

#[test]
fn passing_many_photos_quickly_loads_none_of_them() {
    let Some(mut test) = Test::new() else { return };
    // Close enough that every photo in view needs its original.
    test.input(Input::Magnify([400.0, 300.0], 11.0));
    for _ in 0..30 {
        test.unheard();
    }
    let before = test.shared.originals_asked();
    assert!(!before.is_empty());
    assert!(before.len() < 9, "not the whole library");

    let new = |test: &Test| {
        let asked = test.shared.originals_asked();
        asked.iter().filter(|a| !before.contains(a)).count()
    };
    // Dragged, with frames in which the pointer did not move.
    for i in 0..60 {
        if i % 3 != 2 {
            let direction = if i < 30 { 1.0 } else { -1.0 };
            test.input(Input::Scroll(40.0 * direction, 25.0 * direction));
        }
        test.unheard();
        assert_eq!(new(&test), 0, "frame {i}");
    }
    // Flung.
    test.input(Input::Down(Touch, 7, [700.0, 500.0]));
    for i in 1..6 {
        test.input(Input::Move(Touch, 7, [700.0 - 100.0 * i as f32, 500.0]));
        test.unheard();
    }
    test.input(Input::Up(Touch, 7, [200.0, 500.0]));
    for i in 0..10 {
        test.unheard();
        assert_eq!(new(&test), 0, "frame {i}");
    }
    // Going to one of them loads it.
    for _ in 0..100 {
        test.unheard();
    }
    test.input(Input::Key(Key::Enter));
    for _ in 0..40 {
        test.unheard();
    }
    let open = test.viewer.focused().unwrap();
    assert_eq!(test.asked(open).len(), 1);
}

impl Test {
    /// The rows of the window one after another, each as long as it is wide.
    pub(crate) fn pixels(&self) -> Vec<u32> {
        let (width, height) = (self.texture.width(), self.texture.height());
        assert_ne!(width, UNSEEN[0], "use Test::with_pixels");
        let test = self;
        let row = width * 4;
        let padded = row.next_multiple_of(256);
        let buffer =
            memories_gpu::storage_buffer(&test.gpu, "pixels", (padded / 4 * height) as u64);
        let mut encoder = test.gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            test.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: None,
                },
            },
            test.texture.size(),
        );
        test.gpu.queue.submit([encoder.finish()]);
        // The rows of the buffer are longer than those of the window.
        let pixels = test.gpu.read_u32(&buffer);
        let rows = pixels.chunks(padded as usize / 4);
        rows.flat_map(|row| &row[..width as usize])
            .copied()
            .collect()
    }

    /// Green of the last frame.
    pub(crate) fn green(&self) -> impl Fn(i32, i32) -> i32 {
        let pixels = self.pixels();
        let width = self.texture.width() as usize;
        move |x, y| (pixels[y as usize * width + x as usize] >> 8 & 255) as i32
    }
}

#[test]
fn originals_are_turned_as_their_orientation_says() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    // Nothing moves by itself, which would move what is compared.
    let mut new = test.shared.preferences().clone();
    new.still = true;
    test.shared.change_preferences(new);
    test.rest();
    let index = 4;
    let at = test.viewer.photo_position(index);
    test.input(Input::Magnify(at, 600.0 / test.longest(index) as f32));
    // Clear of the buttons.
    test.input(Input::Scroll(400.0 - at[0], 300.0 - at[1]));
    test.unheard();
    let photo = test.viewer.scene().photo_id(index);
    // Stored 3 by 2, each sixth of it with a brightness of its own.
    const WIDTH: u32 = 300;
    const HEIGHT: u32 = 200;
    let value = |x: u32, y: u32| (40 + 35 * (x / 100 + 3 * (y / 100))) as u8;
    let pixels = (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y)));
    let rgba: Vec<u8> = pixels
        .flat_map(|(x, y)| [value(x, y), value(x, y), value(x, y), 255])
        .collect();
    let grey = memories_codec::image::Image {
        width: WIDTH,
        height: HEIGHT,
        rgb: rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect(),
    };
    for orientation in 1..=8 {
        test.shared.give_original(Original {
            key: 0,
            photo,
            // Each replaces the last one, which only a sharper one does.
            width: WIDTH,
            height: HEIGHT,
            orientation,
            rgba: rgba.clone(),
            full: true,
            substitute: true,
        });
        for _ in 0..60 {
            test.unheard();
        }
        let green = test.green();
        let upright = grey.clone().oriented(orientation);
        // The place of the photo keeps its shape, so compare in shares of it.
        let [cx, cy] = test.viewer.photo_position(index);
        let width = test.longest(index) as f32;
        let height = width * 2.0 / 3.0;
        for (column, row) in (0..6).flat_map(|c| (0..6).map(move |r| (c, r))) {
            let share = |i: u32| (2 * i + 1) as f32 / 12.0;
            let x = (cx - width / 2.0 + share(column) * width) as i32;
            let y = (cy - height / 2.0 + share(row) * height) as i32;
            let from = (share(row) * upright.height as f32) as u32 * upright.width
                + (share(column) * upright.width as f32) as u32;
            let expected = upright.rgb[from as usize * 3] as i32;
            // Away from the borders between the sixths.
            let border = |i: u32, side: u32| {
                let at = share(i) * side as f32;
                (at % 100.0).min(100.0 - at % 100.0) < 6.0
            };
            if border(column, upright.width) || border(row, upright.height) {
                continue;
            }
            let shown = green(x, y);
            assert!(
                (shown - expected).abs() <= 2,
                "orientation {orientation} at {column},{row}: {shown} {expected}"
            );
        }
    }
}

/// The photos that were viewed last stay in memory, with all of their pixels.
#[test]
fn coming_back_to_a_photo_reads_nothing_again() {
    let Some(mut test) = Test::with_files() else {
        return;
    };
    let known: Vec<_> = (0..9).map(|i| test.viewer.scene().photo_id(i)).collect();
    let file = jpeg(&JpegSpec {
        width: 3000,
        height: 2000,
        seed: 77,
        ..Default::default()
    });
    std::fs::write(test.photos.join("large.jpg"), file).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the large photo", |t| {
        t.viewer.scene().base.len() == 10 && t.shared.progress().is_idle()
    });
    test.quiet();
    test.rest();
    let scene = test.viewer.scene();
    let large = (0..10)
        .find(|&i| !known.contains(&scene.photo_id(i)))
        .unwrap();
    let photo = scene.photo_id(large);
    let at = test.viewer.photo_position(large);
    // A new layout between the taps would move the photo away from under them.
    for _ in 0..2 {
        test.input(Input::Down(Mouse, 7, at));
        test.unheard();
        test.input(Input::Up(Mouse, 7, at));
        test.unheard();
    }
    test.rest();
    assert_eq!(test.viewer.focused(), Some(large));
    // First what the window needs, then the rest, without zooming in.
    test.until("some of it", |t| t.shared.original_size(photo).is_some());
    test.until("all of it", |t| t.shared.original_size(photo) == Some(3000));

    for _ in 0..2 {
        test.input(Input::Key(Key::Home));
        for _ in 0..90 {
            test.unheard();
            assert_eq!(test.asked(large), [0; 0], "zooming out");
        }
        for _ in 0..30 {
            test.wheel(large, 1.0);
            for _ in 0..3 {
                test.unheard();
                assert_eq!(test.asked(large), [0; 0], "zooming in");
            }
        }
        assert!(test.longest(large) > 512.0, "{}", test.longest(large));
        assert_eq!(test.shared.original_size(photo), Some(3000));
    }
}

/// Every key, and a tap, a long press and the wheel all over the window.
pub(crate) fn try_everything(test: &mut Test) {
    use Key::*;
    let keys = [
        Left,
        Right,
        Up,
        Down,
        Plus,
        Minus,
        Home,
        Enter,
        Left,
        Right,
        Menu,
        Escape,
        AddToGroup,
        Escape,
        Keywords,
        Escape,
        Rename,
        Escape,
        Undo,
        Redo,
        Help,
        Help,
        Search,
        Escape,
        Timeline,
        Timeline,
        Select,
        Escape,
        Flag(true),
        Flag(false),
        Digit(0),
        Digit(3),
        Digit(7),
        NextTab(false),
        NextTab(true),
        CloseTab,
        Backspace,
        Rescan,
        FindDuplicates,
        Remove,
        Digit(1),
        Right,
        Down,
        Escape,
        Debug,
        Settings,
        Tab(false),
        Tab(true),
        Settings,
        Debug,
        Escape,
        Escape,
        Home,
    ];
    for key in keys {
        test.input(Input::Key(key));
        test.frame();
    }
    for at in [[400.0, 300.0], [100.0, 500.0], [799.0, 599.0], [0.0, 0.0]] {
        for input in [
            Input::Wheel(at, 3.0),
            Input::Wheel(at, -60.0),
            Input::Wheel(at, 60.0),
            Input::Secondary(at),
            Input::Key(Escape),
            Input::Magnify(at, 0.5),
            Input::Scroll(1e6, -1e6),
            Input::Down(Touch, 1, at),
            Input::Up(Touch, 1, at),
            Input::Cancel,
            Input::Key(Home),
        ] {
            test.input(input);
            test.frame();
        }
    }
    test.viewer.take_actions();
    let view = test.viewer.view();
    assert!(view.x.is_finite() && view.y.is_finite() && view.zoom.is_finite() && view.zoom > 0.0);
}

#[test]
fn none_one_and_two_photos() {
    let Some(mut test) = Test::with_files() else {
        return;
    };
    let file = |i: usize| test.photos.join(format!("{i}.jpg"));
    let files: Vec<_> = (0..9).map(file).collect();
    // From nine down to one, while everything is tried.
    for left in [2, 1] {
        files[left..]
            .iter()
            .for_each(|file| drop(std::fs::remove_file(file)));
        test.input(Input::Key(Key::Rescan));
        test.until("fewer photos", |t| t.viewer.scene().base.len() == left);
        try_everything(&mut test);
        test.input(Input::Key(Key::Home));
        test.unheard();
        test.rest();
        // They are where they can be seen, and large enough to recognize.
        for i in 0..left {
            let [x, y] = test.viewer.photo_position(i);
            assert!(
                (0.0..800.0).contains(&x) && (0.0..600.0).contains(&y),
                "{x} {y}"
            );
        }
        assert!(
            test.viewer.view().zoom > 60.0,
            "{}",
            test.viewer.view().zoom
        );
    }
    // One photo that is open when it goes away with its folder.
    test.input(Input::Key(Key::Enter));
    test.frame();
    assert_eq!(test.viewer.focused(), Some(0));
    let empty = test.photos.parent().unwrap().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let folder = test.shared.folders()[0].id;
    test.shared.folder_picked(None, empty);
    test.until("the empty folder", |t| t.shared.folders().len() == 2);
    test.forget(folder);
    test.until("no photo", |t| t.viewer.scene().base.is_empty());
    assert_eq!(test.viewer.focused(), None);
    try_everything(&mut test);
    // Nothing moves where nothing is.
    test.unheard();
    test.rest();
    assert!(test.viewer.target_rect(SETTINGS).is_some());
}

/// Opens every part of the interface in windows of all shapes.
#[test]
fn everything_fits_into_every_window() {
    let Some(mut test) = Test::with_files() else {
        return;
    };
    test.add_places(&[[41.9, 12.5]]);
    test.step = 0.2;
    let sizes = [
        ([1280.0, 800.0], 1.0),
        ([360.0, 780.0], 1.0),
        ([780.0, 360.0], 1.0),
        ([200.0, 150.0], 1.0),
        ([7680.0, 4320.0], 1.0),
        ([1.0, 1.0], 1.0),
        ([1000.0, 700.0], 3.0),
    ];
    let mut wrong = Vec::new();
    let mut check = |test: &mut Test, what: &str, size: [f32; 2], scrolls: bool| {
        test.rest();
        let mut seen = std::collections::HashSet::new();
        for (id, rect) in test.viewer.targets() {
            // One would answer for the other.
            if !seen.insert(id) {
                wrong.push(format!("{what}: two controls have the number {id}"));
            }
            // What is scrolled away has no size.
            let hidden = rect.w <= 0.0 || rect.h <= 0.0;
            let inside = rect.x >= -0.5
                && rect.x + rect.w <= size[0] + 0.5
                && rect.y >= -0.5
                && rect.y + rect.h <= size[1] + 0.5;
            if hidden && !scrolls || !hidden && !inside {
                wrong.push(format!("{what}: {id} at {rect:?} in {size:?}"));
            }
        }
        if let Some(rect) = test.viewer.overlay_rect() {
            if rect.x + rect.w > size[0] || rect.y + rect.h > size[1] {
                wrong.push(format!("{what}: overlay {rect:?} in {size:?}"));
            }
        }
    };
    for (size, scale) in sizes {
        test.viewer.resize(size, scale);
        let usual = size[0].min(size[1]) >= 100.0;
        test.input(Input::Key(Key::Home));
        check(&mut test, "nothing open", size, false);
        // Tabs, and the overlay at the same time.
        test.viewer
            .set_tabs(&["Library", "A very long name of a group", "Third"], 1);
        test.input(Input::Key(Key::Debug));
        check(&mut test, "tabs", size, false);
        test.input(Input::Key(Key::Settings));
        check(&mut test, "settings", size, true);
        test.input(Input::Key(Key::Settings));
        test.viewer.set_tabs(&["Library"], 0);
        test.input(Input::Key(Key::Debug));
        test.input(Input::Key(Key::Help));
        check(&mut test, "the shortcuts", size, false);
        test.input(Input::Key(Key::Help));
        test.input(Input::Key(Key::Map));
        test.rest();
        // Where the photos are.
        test.finish();
        check(&mut test, "the map", size, false);
        test.input(Input::Key(Key::Right));
        assert!(test.viewer.map_chosen().is_some() || !usual);
        check(&mut test, "a place on the map", size, false);
        test.input(Input::Key(Key::Map));
        test.rest();
        test.input(Input::Key(Key::Sort));
        check(&mut test, "sorting", size, false);
        if let Some(at) = test.viewer.target_rect(SORT_NUMBERS) {
            test.tap(Mouse, at.center());
            check(&mut test, "sorting into groups", size, false);
            let at = test.viewer.target_rect(SORT_NUMBERS).unwrap();
            test.tap(Mouse, at.center());
        }
        for _ in 0..10 {
            test.input(Input::Key(Key::Right));
        }
        check(&mut test, "the end of sorting", size, false);
        test.input(Input::Key(Key::Sort));
        test.rest();
        // An open photo, the menu, and the question for a group.
        test.input(Input::Key(Key::Enter));
        check(&mut test, "a photo", size, false);
        if usual {
            test.input(Input::Key(Key::Menu));
            check(&mut test, "the menu", size, false);
            test.input(Input::Key(Key::Escape));
            test.input(Input::Key(Key::AddToGroup));
            check(&mut test, "the group", size, false);
            test.input(Input::Key(Key::Escape));
            test.input(Input::Key(Key::Home));
            test.input(Input::Key(Key::Search));
            check(&mut test, "the search", size, true);
            test.input(Input::Key(Key::Escape));
            test.input(Input::Key(Key::Select));
            check(&mut test, "choosing", size, false);
            test.input(Input::Key(Key::Escape));
            test.viewer.dropped(vec![test.photos.clone()]);
            check(&mut test, "the import", size, false);
            test.input(Input::Key(Key::Escape));
            test.viewer.dropped(vec!["a.lrcat".into()]);
            check(&mut test, "Lightroom", size, false);
            test.input(Input::Key(Key::Escape));
        }
        test.input(Input::Key(Key::Home));
        test.rest();
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // A very large screen shows the same, only larger.
    test.viewer.resize([7680.0, 4320.0], 1.0);
    assert!(test.viewer.scale() > 3.0);
    test.rest();
    assert!(test.viewer.target_rect(SETTINGS).unwrap().w > 3.0 * 48.0);
}
