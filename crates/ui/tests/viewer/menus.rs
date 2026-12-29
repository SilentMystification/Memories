use super::*;

#[test]
fn colors_and_stars_show_from_a_distance_and_not_up_close() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    test.input(Input::Key(Key::Settings));
    test.rest();
    test.tap_control(Mouse, MOTION);
    test.input(Input::Key(Key::Settings));
    test.rest();
    let place = |t: &Test, i: usize| t.viewer.photo_position(i);
    // Those in the middle, away from all controls.
    let mut order: Vec<usize> = (0..9).collect();
    let from_center = |i: &usize| {
        let [x, y] = place(&test, *i);
        ((x - 400.0).hypot(y - 300.0) * 100.0) as u32
    };
    order.sort_by_key(from_center);
    let [five, one, red] = [order[0], order[1], order[2]];
    let line = (SIZE[0] * 4).next_multiple_of(256) as usize / 4;
    // A point beside the middle of an edge, `by` pixels out of the photo.
    let beside = |t: &Test, pixels: &[u32], i: usize, by: f32| {
        let [x, y] = t.viewer.photo_position(i);
        let photo = t.viewer.scene().base[i];
        let (sin, cos) = (t.viewer.photo_angle(i) as f32).sin_cos();
        let up = photo.height * t.viewer.view().zoom as f32 / 2.0 + by;
        // Not at the very middle, where a button is above an open photo.
        let along = if t.viewer.focused().is_some() {
            60.0
        } else {
            0.0
        };
        let at = [x + up * sin + along * cos, y - up * cos + along * sin];
        let [r, g, b, _] = pixels[at[1] as usize * line + at[0] as usize].to_le_bytes();
        [r, g, b].map(i32::from)
    };
    let before = test.pixels();
    let id = |i: usize| test.viewer.scene().photo_id(i);
    let marks = [
        (id(five), Key::Digit(5)),
        (id(one), Key::Digit(1)),
        (id(red), Key::Digit(6)),
    ];
    for (photo, key) in marks {
        let scene = test.viewer.scene();
        let index = (0..9).find(|&i| scene.photo_id(i) == photo).unwrap();
        let at = test.viewer.photo_position(index);
        test.tap(Mouse, at);
        assert_eq!(test.viewer.selected(), Some(index));
        test.input(Input::Key(key));
        test.until("the mark", |t| t.viewer.scene().marks.contains_key(&photo));
        test.input(Input::Key(Key::Home));
        // Away from all photos: the one under the mouse has a line of its own.
        test.input(Input::Move(Mouse, 7, [2.0, 598.0]));
        test.rest();
    }
    let after = test.pixels();
    let zoom = test.viewer.view().zoom as f32;
    let change = |i, by| {
        let [old, new] = [&before, &after].map(|pixels| beside(&test, pixels, i, by * zoom));
        [new[0] - old[0], new[1] - old[1], new[2] - old[2]]
    };
    // Five stars reach further than one, and are golden.
    let [near, far] = [0.015, 0.15];
    assert!(change(one, near)[0] > 20, "{:?}", change(one, near));
    assert!(change(one, far)[0].abs() < 8, "{:?}", change(one, far));
    let golden = change(five, far);
    assert!(golden[0] > 25 && golden[0] > golden[2] + 15, "{golden:?}");
    assert!(change(red, near)[0].abs() < 8);
    let [r, g, b] = beside(&test, &after, red, -2.0);
    assert!(r > g + 50 && r > b + 50, "no red line: {:?}", [r, g, b]);

    // Nothing of it is left around an open photo, which fills most of the window.
    test.input(Input::Key(Key::Settings));
    test.rest();
    test.input(Input::Key(Key::Settings));
    test.rest();
    for i in [five, red] {
        let at = test.viewer.photo_position(i);
        test.tap(Mouse, at);
        test.input(Input::Key(Key::Enter));
        test.rest();
        assert_eq!(test.viewer.focused(), Some(i));
        let pixels = test.pixels();
        let [r, g, b] = beside(&test, &pixels, i, 6.0);
        assert!(
            (r - b).abs() < 25 && r < 90,
            "{:?} beside photo {i}",
            [r, g, b]
        );
        test.input(Input::Key(Key::Home));
        test.rest();
    }
}

/// Identifiers from menu.rs, for a photo inside a group.
pub(crate) const MENU_PHOTO: u64 = 910;
pub(crate) const MENU_PHOTO_WINDOW: u64 = 911;
pub(crate) const MENU_DETAILS: u64 = 912;
pub(crate) const MENU_GROUP_WINDOW: u64 = 914;

#[test]
fn right_click_and_long_press_open_the_same_menu() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(2);
    let view = test.viewer.view();
    let mut menus = Vec::new();
    for touch in [false, true] {
        if touch {
            test.input(Input::Down(Touch, 1, at));
            test.now += 0.6;
            test.frame();
            // A finger never rests completely.
            test.input(Input::Move(Touch, 1, [at[0] + 1.0, at[1]]));
            // Lifting the finger is neither a tap nor a choice.
            test.input(Input::Up(Touch, 1, at));
        } else {
            test.input(Input::Secondary(at));
        }
        test.frame();
        let entry = |id| {
            let rect = test.viewer.target_rect(id);
            rect.unwrap_or_else(|| panic!("{id} is not in the menu, {touch}"))
        };
        menus.push([MENU_PHOTO, MENU_DETAILS, MENU_GROUP_WINDOW].map(entry));
        assert_eq!(test.viewer.focused(), None);
        assert_eq!(test.viewer.view(), view);
        // A tap beside the menu closes it and does nothing else.
        test.tap(Touch, [60.0, 100.0]);
        assert!(test.viewer.target_rect(MENU_PHOTO).is_none());
        assert_eq!(test.viewer.view(), view);
    }
    assert_eq!(menus[0], menus[1]);

    // It appears gradually, but can be used from its first frame.
    test.input(Input::Secondary(at));
    assert!(test.frame(), "it starts to open");
    let entry = test.center(MENU_PHOTO);
    test.input(Input::Down(Mouse, 7, entry));
    test.input(Input::Up(Mouse, 7, entry));
    test.frame();
    assert_eq!(test.viewer.focused(), Some(2));
    test.input(Input::Key(Key::Escape));
    test.input(Input::Key(Key::Home));
    test.rest();

    test.input(Input::Secondary(at));
    test.frame();
    // Not `tap`, which waits until the message is gone.
    let entry = test.center(MENU_DETAILS);
    test.input(Input::Down(Touch, 7, entry));
    test.input(Input::Up(Touch, 7, entry));
    test.until("the path", |t| {
        t.viewer.message().is_some_and(|text| text.contains(".jpg"))
    });
    assert!(test.viewer.message().unwrap().contains("900 × 600"));
}

#[test]
fn photos_and_groups_open_in_windows_of_their_own() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(2);
    let photo = test.viewer.scene().photo_id(2);
    for (entry, count) in [(MENU_PHOTO_WINDOW, 1), (MENU_GROUP_WINDOW, 9)] {
        test.input(Input::Secondary(at));
        test.frame();
        let position = test.center(entry);
        test.input(Input::Down(Mouse, 7, position));
        test.input(Input::Up(Mouse, 7, position));
        test.frame();
        let actions = test.viewer.take_actions();
        let [Action::OpenWindow(id, title)] = &actions[..] else {
            panic!("expected a new window, not {actions:?}");
        };
        assert!(!title.is_empty());
        let size = SIZE.map(|side| side as f32);
        let window = Viewer::with_id(&test.shared, *id, size, 1.0);
        test.windows.push(window);
        test.until("the window", |t| {
            t.windows.last().unwrap().scene().base.len() == count
        });
    }
    test.rest();
    let single = &mut test.windows[0];
    assert_eq!(single.scene().photo_id(0), photo);
    // It fills the window at once, and has no controls of the library.
    assert_eq!(single.focused(), Some(0));
    assert!(single.target_rect(SETTINGS).is_none());
    // Escape closes it, because there is nothing further out.
    single.input(&mut test.shared, Input::Key(Key::Escape));
    assert_eq!(single.take_actions(), [Action::CloseWindow]);
    let closed = test.windows.remove(0);
    test.shared.close(&closed);
    test.rest();
    assert_eq!(test.viewer.scene().base.len(), 9);
}

#[test]
fn animations_take_equally_long_at_every_frame_rate() {
    let Some(mut test) = Test::new() else { return };
    let mut views = Vec::new();
    for rate in [8.0, 30.0, 144.0] {
        test.step = 1.0 / rate;
        test.input(Input::Key(Key::Home));
        test.rest();
        test.input(Input::Key(Key::Enter));
        // The first frame after a pause is shorter, so start counting there.
        test.frame();
        let start = test.now;
        while test.now < start + 0.25 - 1e-9 {
            test.frame();
        }
        views.push(test.viewer.view().zoom);
    }
    let target = views.iter().fold(0.0, |a: f64, b| a.max(*b));
    for zoom in &views {
        assert!((zoom / target - 1.0).abs() < 0.12, "{views:?}");
    }
}

#[test]
fn an_open_menu_survives_changes_of_the_library() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(5);
    let at = test.viewer.photo_position(5);
    test.input(Input::Secondary(at));
    test.rest();
    // Older than all others, so every index changes.
    let older = jpeg(&JpegSpec {
        seed: 50,
        ..Default::default()
    });
    std::fs::write(test.photos.join("older.jpg"), older).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the new photo", |t| t.viewer.scene().base.len() == 10);
    let entry = test.center(MENU_PHOTO);
    test.input(Input::Down(Mouse, 7, entry));
    test.input(Input::Up(Mouse, 7, entry));
    test.frame();
    let opened = test.viewer.focused().expect("the menu still works");
    assert_eq!(test.viewer.scene().photo_id(opened), photo);

    // If the photo itself disappears, so does the menu.
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.input(Input::Secondary(test.viewer.photo_position(opened)));
    test.rest();
    assert!(test.viewer.target_rect(MENU_PHOTO).is_some());
    for entry in std::fs::read_dir(&test.photos).unwrap() {
        let path = entry.unwrap().path();
        if !path.ends_with("older.jpg") {
            std::fs::remove_file(path).unwrap();
        }
    }
    test.input(Input::Key(Key::Rescan));
    test.until("the change", |t| t.viewer.scene().base.len() == 1);
    test.rest();
    assert!(test.viewer.target_rect(MENU_PHOTO).is_none());
}

#[test]
fn notices_can_be_closed_with_fingers_mouse_and_keys() {
    let Some(mut test) = Test::new() else { return };
    let before = test.viewer.view();
    for (id, kind) in [(1, Some(Touch)), (2, Some(Mouse)), (3, None)] {
        test.shared.report_problem(&format!("Problem {id}"));
        test.rest();
        assert_eq!(test.titles(), ["Something went wrong"]);
        // A tap on the card itself does not reach the photos behind it.
        let card = test.card();
        let [x, y] = test.center(card);
        test.tap(Touch, [x - 150.0, y]);
        assert_eq!(test.titles().len(), 1);
        match kind {
            Some(kind) => test.tap(kind, [x, y]),
            None => {
                test.tab_to(card);
                test.input(Input::Key(Key::Enter));
                test.rest();
            }
        }
        assert!(test.titles().is_empty(), "{kind:?}");
        assert!(test.viewer.target_rect(card).is_none());
    }
    assert_eq!(test.viewer.view(), before);
}

#[test]
fn a_result_waits_for_the_mouse_and_for_the_user() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Rescan));
    test.frame();
    test.step = 0.2;
    test.until("result", |t| t.titles() == ["No new photos found"]);
    let card = test.card();
    let [x, y] = test.center(card);
    // Somebody is there, or not.
    let wait = |test: &mut Test, at: Option<Point>| {
        (0..150).for_each(|_| {
            if let Some(at) = at {
                test.input(Input::Move(Mouse, 7, at));
            }
            test.frame();
        })
    };

    wait(&mut test, Some([x - 200.0, y]));
    assert!(
        test.viewer.target_rect(card).is_some(),
        "the mouse is on it"
    );
    let away = Some([100.0, 500.0]);
    test.shared.set_active(false);
    wait(&mut test, away);
    assert!(test.viewer.target_rect(card).is_some(), "in the background");
    test.shared.set_active(true);
    test.input(Input::Move(Mouse, 7, [100.0, 501.0]));
    wait(&mut test, None);
    assert!(test.viewer.target_rect(card).is_some(), "left alone");
    wait(&mut test, away);
    assert!(test.viewer.target_rect(card).is_none());
    assert_eq!(test.titles(), ["No new photos found"], "it is in the shelf");
}

#[test]
fn what_popups_say_can_be_copied() {
    /// From viewer.rs and notices.rs in `ui`.
    const COPY_MESSAGE: u64 = 1510;
    const COPY: u64 = 1 << 36;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let copied = |t: &mut Test| {
        let actions = t.viewer.take_actions().into_iter();
        let texts = actions.filter_map(|action| match action {
            Action::Copy(text) => Some(text),
            _ => None,
        });
        texts.collect::<Vec<_>>()
    };
    assert!(!test.there(COPY_MESSAGE));
    let text = "This video cannot be played: it is damaged";
    let frames = |t: &mut Test| {
        (0..3).for_each(|_| {
            t.frame();
        });
    };
    for kind in [Mouse, Touch] {
        test.viewer.show_error(text.into());
        frames(&mut test);
        let at = test.center(COPY_MESSAGE);
        test.touch_and_go(kind, at);
        frames(&mut test);
        assert_eq!(copied(&mut test), [text]);
    }
    test.viewer.show_error(text.into());
    test.shared.report_problem("a.jpg cannot be read");
    (0..60).for_each(|_| {
        test.frame();
    });
    test.picture("popups");
    // Each kind has its color.
    test.shared.show_on_this_day(12);
    test.shared
        .report_problem("Memories had a failure. It could not load texts. Other tasks continue.");
    test.shared.confirm("Backup made");
    (0..60).for_each(|_| {
        test.frame();
    });
    test.picture("popups-colors");
    let button = test.card() + COPY;
    test.tap_control(Touch, button);
    assert_eq!(copied(&mut test).len(), 1);
}

#[test]
fn many_notices_are_stacked_and_closed_with_one_button() {
    /// From notices.rs in `ui`.
    const DISMISS_ALL: u64 = NOTICES - 1;
    const SHOW: u64 = 1 << 33;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let cards = |t: &Test| {
        let all = NOTICES..NOTICES + 20;
        all.filter(|id| t.viewer.target_rect(*id).is_some()).count()
    };
    for (i, name) in ["One", "Two", "Three", "Four"].into_iter().enumerate() {
        test.shared.report_problem(name);
        test.rest();
        assert_eq!(cards(&test), [1, 2, 1, 1][i]);
        assert_eq!(test.there(DISMISS_ALL), i > 0);
    }
    test.picture("stacked");
    let card = test.card();
    for id in [card, card + SHOW, DISMISS_ALL] {
        let rect = test.viewer.target_rect(id).unwrap();
        assert!(rect.w >= 47.9 && rect.h >= 47.9, "{rect:?}");
    }
    let [all, first] = [DISMISS_ALL, card].map(|id| test.center(id)[1]);
    assert!(all < first, "at the top");
    test.tap_control(Touch, card + SHOW);
    test.rest();
    // The last one has to wait until there is room.
    assert_eq!((cards(&test), test.titles().len()), (3, 4));
    test.picture("spread");
    test.tap_control(Mouse, DISMISS_ALL);
    test.rest();
    assert!(test.titles().is_empty());
    assert!(!test.there(DISMISS_ALL));
    // A stack also goes away as one.
    for name in ["Five", "Six", "Seven"] {
        test.shared.report_problem(name);
    }
    test.rest();
    let card = test.card();
    test.tap_control(Touch, card);
    test.rest();
    assert!(test.titles().is_empty());
}

#[test]
fn the_system_shows_notices_once_turned_on() {
    let Some(mut test) = Test::new() else { return };
    test.shared.set_active(false);
    test.shared.report_problem("One");
    assert!(test.shared.take_system_notices().is_empty(), "off at first");
    test.shared.set_active(true);
    test.tap_control(Touch, SETTINGS);
    test.input(Input::Wheel([700.0, 300.0], -6.0));
    test.rest();
    test.tap_control(Touch, SYSTEM_NOTICES);
    assert!(test.shared.preferences().system_notices);
    let told = test.shared.take_system_notices();
    assert_eq!(told.len(), 1, "shows that it works");
    test.shared.report_problem("Two");
    assert!(test.shared.take_system_notices().is_empty(), "in front");
    test.shared.set_active(false);
    test.shared.report_problem("Three");
    let told = test.shared.take_system_notices();
    assert_eq!(told[0].note, "Three");
}

#[test]
fn all_notices_can_be_switched_off() {
    /// From panel.rs in `ui`.
    const ALL_NOTICES: u64 = 49;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    assert!(test.shared.preferences().notices, "on at first");
    test.shared.report_problem("One");
    test.tap_control(Touch, SETTINGS);
    test.input(Input::Wheel([700.0, 300.0], -6.0));
    test.rest();
    test.picture("notices");
    test.tap_control(Touch, ALL_NOTICES);
    test.rest();
    assert!(!test.shared.preferences().notices && test.titles().is_empty());
    assert!(!test.there(SYSTEM_NOTICES), "there is nothing to pass on");
    test.shared.report_problem("Two");
    test.shared.set_active(false);
    test.shared.report_problem("Three");
    assert!(test.titles().is_empty() && test.shared.take_system_notices().is_empty());
    test.shared.set_active(true);
    test.tap_control(Mouse, ALL_NOTICES);
    test.shared.report_problem("Four");
    assert_eq!(test.titles().len(), 1);
}

#[test]
fn a_notice_can_be_silenced_and_brought_back() {
    let Some(mut test) = Test::new() else { return };
    test.shared.report_problem("The disk is full");
    test.rest();
    let card = test.card();
    // The switch alone does nothing yet, and can be switched back.
    test.tap_control(Touch, card + SILENCE);
    test.tap_control(Touch, card + SILENCE);
    test.tap_control(Touch, card);
    test.rest();
    assert!(test.titles().is_empty() && test.shared.preferences().silenced.is_empty());
    test.shared.report_problem("The disk is full, too");
    test.rest();
    let card = test.card();
    test.tap_control(Touch, card + SILENCE);
    assert!(test.shared.preferences().silenced.is_empty());
    test.tap_control(Touch, card);
    test.rest();
    assert!(test.titles().is_empty());
    assert_eq!(
        test.shared.preferences().silenced,
        ["The disk is full, too"]
    );
    test.shared.report_problem("The disk is full, too");
    assert!(test.titles().is_empty());

    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, SHOW_HIDDEN);
    assert!(test.shared.preferences().silenced.is_empty());
    assert!(test.viewer.target_rect(SHOW_HIDDEN).is_none());
}

#[test]
fn an_open_photo_that_breaks_is_replaced_and_marked() {
    let Some(mut test) = Test::new() else { return };
    // The same picture, larger.
    let decoded = memories_codec::image::decode(&std::fs::read(test.photos.join("4.jpg")).unwrap());
    let small = decoded.unwrap().shrunk(450, 300);
    let file = std::fs::File::create(test.photos.join("small.png")).unwrap();
    let mut encoder = png::Encoder::new(file, small.width, small.height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&small.rgb).unwrap();
    writer.finish().unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the copy", |t| t.viewer.scene().copies.contains(&2));
    test.step = 0.2;
    test.shared.dismiss_notices();
    test.rest();
    test.step = 1.0 / 60.0;
    let copies = &test.viewer.scene().copies;
    let index = copies.iter().position(|n| *n == 2).unwrap();
    assert_eq!(test.viewer.scene().photo_size(index), (900, 600));
    std::fs::write(test.photos.join("4.jpg"), b"\xff\xd8 broken").unwrap();
    let at = test.viewer.photo_position(index);
    test.input(Input::Move(Mouse, 7, at));
    test.input(Input::Key(Key::Home));
    // Open it the way the keyboard does, whatever is in the middle first.
    test.input(Input::Key(Key::Enter));
    while test.viewer.focused() != Some(index) {
        let key = if test.viewer.focused() < Some(index) {
            Key::Right
        } else {
            Key::Left
        };
        test.input(Input::Key(key));
    }
    test.until("the other file", |t| {
        let scene = t.viewer.scene();
        let open = t.viewer.focused();
        open.is_some_and(|i| scene.photo_size(i) == (450, 300) && !scene.troubles.is_empty())
    });
    assert_eq!(test.viewer.scene().base.len(), 9);
    // It is where the user is looking.
    let [x, y] = test.viewer.photo_position(test.viewer.focused().unwrap());
    assert!(
        (x - 400.0).abs() < 1.0 && (y - 300.0).abs() < 1.0,
        "{x} {y}"
    );
    // A line around the photo says so, and the notice for damaged photos.
    assert_eq!(test.titles(), ["1 photo is damaged"]);
}

#[test]
fn a_window_for_one_photo_shows_all_its_pixels() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(2);
    let photo = test.viewer.scene().photo_id(2);
    test.input(Input::Secondary(at));
    test.frame();
    let entry = test.center(MENU_PHOTO_WINDOW);
    test.input(Input::Down(Mouse, 7, entry));
    test.input(Input::Up(Mouse, 7, entry));
    test.frame();
    let actions = test.viewer.take_actions();
    let [Action::OpenWindow(id, _)] = &actions[..] else {
        panic!("expected a new window, not {actions:?}");
    };
    let window = Viewer::with_id(&test.shared, *id, SIZE.map(|side| side as f32), 1.0);
    test.windows.push(window);
    // More than fit into the window.
    test.until("all pixels", |t| t.shared.original_size(photo) == Some(900));
    test.rest();
    let input = |test: &mut Test, input| test.windows[0].input(&mut test.shared, input);
    let place = |test: &Test| test.windows[0].photo_position(0);
    assert_eq!(place(&test), [400.0, 300.0]);

    // Tapping changes nothing. Dragging far away leaves a corner in the middle.
    for (from, to) in [
        ([500.0, 300.0], [500.0, 300.0]),
        ([100.0, 100.0], [790.0, 590.0]),
    ] {
        for kind in [Touch, Mouse] {
            input(&mut test, Input::Down(kind, 7, from));
            input(&mut test, Input::Move(kind, 7, to));
            input(&mut test, Input::Up(kind, 7, to));
            test.now += 1.0;
            test.rest();
        }
    }
    let [x, y] = place(&test);
    // The photo is 720 x 480 here.
    assert!(
        (x - 760.0).abs() < 1.0 && (y - 540.0).abs() < 1.0,
        "{x} {y}"
    );

    // A double tap shows its pixels as they are, the next one all of it.
    for zoom in [900.0, 720.0] {
        for _ in 0..2 {
            input(&mut test, Input::Down(Touch, 7, [400.0, 300.0]));
            input(&mut test, Input::Up(Touch, 7, [400.0, 300.0]));
            test.frame();
        }
        test.now += 1.0;
        test.rest();
        let width = test.windows[0].view().zoom * test.windows[0].scene().base[0].width as f64;
        assert!((width - zoom).abs() < 1.0, "{width}");
    }
    assert_eq!(place(&test), [400.0, 300.0]);
}

#[test]
fn one_window_edits_everything_about_the_chosen_photos() {
    let Some(mut test) = Test::new() else { return };
    let [first, second] = [0, 1].map(|i| test.viewer.scene().photo_id(i));
    // One of them has a note already.
    test.menu(Mouse, test.viewer.photo_position(0));
    test.edit_line(Mouse, NOTE_LINE);
    test.write("Frame it");
    test.input(Input::Key(Key::Enter));
    test.until("the note", |t| t.viewer.metadata_lines()[4] == "Frame it");
    test.rest();
    assert_eq!(test.viewer.metadata_lines()[3], "None");
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(test.viewer.metadata_lines().is_empty());

    for kind in [Mouse, Touch] {
        test.input(Input::Key(Key::SelectAll));
        test.rest();
        test.menu(kind, test.viewer.photo_position(1));
        test.tap_control(kind, METADATA);
        let lines = test.viewer.metadata_lines();
        assert!(lines[4].starts_with("Varies"), "{lines:?}");
        assert_eq!(lines[3], "None", "{lines:?}");
        test.tap_control(kind, METADATA_CLOSE);
        test.input(Input::Key(Key::Escape));
        test.rest();
    }

    // What is said for all of them is then the same.
    test.input(Input::Key(Key::SelectAll));
    test.rest();
    test.menu(Mouse, test.viewer.photo_position(1));
    test.edit_line(Mouse, NOTE_LINE);
    test.write("All of them");
    test.input(Input::Key(Key::Enter));
    test.until("one note", |t| {
        t.viewer.metadata_lines()[4] == "All of them"
    });
    let notes = &test.viewer.scene().snapshot.photos.notes;
    assert!([first, second]
        .iter()
        .all(|photo| notes.contains_key(photo)));
}

#[test]
fn a_flicked_list_goes_on_and_a_touch_holds_it() {
    let Some(mut test) = Test::new() else { return };
    test.tap_control(Touch, SETTINGS);
    test.rest();
    // Some control of the settings, to see where the list is.
    let mut targets = test.viewer.targets();
    targets.retain(|(id, rect)| *id != SETTINGS && rect.h >= 47.9 && rect.y > 150.0);
    let (marker, rect) = targets[0];
    let x = rect.center()[0];
    let top = |t: &Test| t.viewer.target_rect(marker).map_or(f32::MIN, |r| r.y);
    let flick = |t: &mut Test| {
        t.input(Input::Down(Touch, 7, [x, 400.0]));
        t.frame();
        for y in [388.0, 376.0, 364.0] {
            t.input(Input::Move(Touch, 7, [x, y]));
            t.frame();
        }
        t.input(Input::Up(Touch, 7, [x, 364.0]));
        t.frame();
    };
    let start = top(&test);
    flick(&mut test);
    let let_go = top(&test);
    test.rest();
    let rested = top(&test);
    assert!(rested < let_go - 20.0, "{start}, {let_go}, {rested}");

    // A finger put on it while it goes holds it, and presses nothing.
    test.input(Input::Wheel([x, 300.0], 100.0));
    test.rest();
    flick(&mut test);
    let before = test.viewer.targets().len();
    test.input(Input::Down(Touch, 7, [x, 300.0]));
    test.frame();
    let held = top(&test);
    test.input(Input::Up(Touch, 7, [x, 300.0]));
    test.rest();
    assert_eq!(top(&test), held);
    assert_eq!(test.viewer.targets().len(), before);
}

#[test]
fn notifications_are_behind_a_bell() {
    /// From notices.rs in `ui`.
    const SHELF: u64 = NOTICES - 2;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    test.shared.report_problem("One");
    test.rest();
    // Long enough for it to go to the shelf, with somebody there.
    test.step = 0.1;
    for _ in 0..200 {
        test.input(Input::Modifiers {
            shift: false,
            control: false,
        });
        test.frame();
    }
    test.rest();
    let bell = test.viewer.target_rect(SHELF).expect("no bell");
    assert!(bell.w >= 47.9 && bell.w < 60.0, "{bell:?}");
    assert!(bell.x + bell.w > 700.0, "in the corner: {bell:?}");
    test.picture("bell");
}

#[test]
fn a_folder_is_chosen_without_a_window_of_the_system() {
    /// From browser.rs in `ui`.
    const USE: u64 = 3402;
    const ROWS: u64 = 1 << 35;
    let Some(mut test) = Test::new() else { return };
    let top = std::env::temp_dir().join(format!("memories-chooser-{}", std::process::id()));
    for folder in ["b", "A", ".hidden"] {
        std::fs::create_dir_all(top.join(folder)).unwrap();
    }
    test.viewer
        .choose_folder(&test.shared, None, vec![top.clone()]);
    test.until("its folders are listed", |t| t.there(ROWS + 1));
    test.rest();
    assert!(!test.there(ROWS + 2), "hidden folders are left out");
    // Into the first one, "A".
    test.tap_control(Touch, ROWS);
    test.until("it is listed", |t| !t.there(ROWS));
    test.tap_control(Touch, USE);
    test.until("the folder is added", |t| {
        let folders = &t.viewer.scene().snapshot.folders;
        folders.iter().any(|folder| folder.path.ends_with("A"))
    });
    test.until("the chooser is gone", |t| !t.there(USE));
    std::fs::remove_dir_all(&top).unwrap();
}

#[test]
fn forward_returns_to_where_going_back_began() {
    let Some(mut test) = Test::new() else { return };
    let view = |t: &Test| t.viewer.view();
    let all = view(&test);
    test.input(Input::Key(Key::Fit));
    test.rest();
    let photo = view(&test);
    assert!(photo.zoom > all.zoom * 2.0);
    test.input(Input::Key(Key::Escape));
    test.rest();
    let out = view(&test);
    assert!(out.zoom < photo.zoom);
    test.input(Input::Key(Key::Forward));
    test.rest();
    // Photos drift a little, so it is not to the last digit.
    let back = view(&test);
    assert_eq!(back.zoom, photo.zoom);
    assert!(
        (back.x - photo.x).hypot(back.y - photo.y) < 0.01,
        "{back:?}, {photo:?}"
    );

    // Also what was closed, one step at a time.
    test.input(Input::Key(Key::Help));
    test.rest();
    let help = test.viewer.targets().len();
    test.input(Input::Key(Key::Escape));
    test.rest();
    let closed = test.viewer.targets().len();
    assert!(closed < help);
    test.input(Input::Key(Key::Forward));
    test.rest();
    assert_eq!(test.viewer.targets().len(), help);

    // Going elsewhere forgets the way forward.
    test.input(Input::Key(Key::Escape));
    test.input(Input::Key(Key::Home));
    test.rest();
    test.input(Input::Key(Key::Forward));
    test.rest();
    assert_eq!(view(&test), all);
}

#[test]
fn the_name_of_a_file_in_a_notice_leads_to_it() {
    /// From notices.rs in `ui`.
    const LINK: u64 = 3 << 34;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let all = test.viewer.view().zoom;
    test.shared.report_problem("4.jpg cannot be read");
    test.rest();
    let link = test.card() + LINK;
    test.tap_control(Touch, link);
    test.until("the photo is open", |t| t.viewer.focused().is_some());
    test.rest();
    assert!(test.viewer.view().zoom > all * 2.0);
    assert!(!test.viewer.wants_text(), "no search on the way");
}
