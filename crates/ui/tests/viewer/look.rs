use super::*;

const EDIT_PHOTO: u64 = 4380;
const TURN_BACK: u64 = 4381;

#[test]
fn everything_works_with_fingers_and_with_a_mouse() {
    let Some(mut test) = Test::new() else { return };
    for kind in [Touch, Mouse] {
        // Settings open, change something and close.
        test.tap_control(kind, SEARCH);
        test.tap_control(kind, GROUP_BY_DEVICE);
        let grouped = |t: &Test| t.shared.preferences().criteria.contains(&Criterion::Device);
        assert!(grouped(&test));
        test.tap_control(kind, GROUP_BY_DEVICE);
        assert!(!grouped(&test));
        test.tap_control(kind, CLOSE_FINDER);
        assert!(test.viewer.target_rect(GROUP_BY_DEVICE).is_none());
        test.tap_control(kind, SETTINGS);
        test.tap_control(kind, THEME_PAPER);
        assert_eq!(test.shared.preferences().theme, "Paper");
        test.tap_control(kind, CLOSE);
        assert!(test.viewer.target_rect(CLOSE).is_none());

        // A tap selects a photo, two open it, and one more goes back.
        let at = test.viewer.photo_position(4);
        test.tap(kind, at);
        assert_eq!(test.viewer.selected(), Some(4), "{kind:?}");
        assert_eq!(test.viewer.focused(), None);
        test.double_tap(kind, at);
        assert_eq!(test.viewer.focused(), Some(4), "{kind:?}");
        let [x, y] = test.viewer.photo_position(4);
        assert!((x - 400.0).abs() < 1.0 && (y - 300.0).abs() < 1.0);
        test.tap(kind, [400.0, 300.0]);
        assert_eq!(test.viewer.focused(), None);
        assert_eq!(test.viewer.selected(), Some(4), "still selected");
        test.input(Input::Key(Key::Home));
        test.rest();
    }
}

#[test]
fn keys_act_on_a_selected_photo_at_any_zoom() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(2);
    let stars = move |t: &Test| t.viewer.scene().marks.get(&photo).map(|mark| mark.stars);
    let at = test.viewer.photo_position(2);
    test.tap(Mouse, at);
    // Zooming out by far keeps it.
    for (key, times, rating) in [(Key::Minus, 0, 5), (Key::Minus, 3, 2), (Key::Plus, 4, 4)] {
        for _ in 0..times {
            test.input(Input::Key(key));
            test.rest();
        }
        let view = test.viewer.view();
        test.input(Input::Key(Key::Digit(rating)));
        test.until("the rating", |t| stars(t) == Some(rating));
        assert_eq!(test.viewer.view(), view, "nothing moves");
        assert_eq!(test.viewer.selected(), Some(2));
        assert_eq!(test.viewer.focused(), None);
    }
    // Enter opens it, and zooming far out leaves it selected.
    test.input(Input::Key(Key::Enter));
    test.rest();
    assert_eq!(test.viewer.focused(), Some(2));
    for _ in 0..4 {
        test.input(Input::Key(Key::Minus));
        test.rest();
    }
    assert_eq!(test.viewer.focused(), None);
    assert_eq!(test.viewer.selected(), Some(2));
    // Escape and a tap beside the photos let go of it.
    test.input(Input::Key(Key::Escape));
    assert_eq!(test.viewer.selected(), None);
    test.input(Input::Key(Key::Home));
    test.rest();
    let at = test.viewer.photo_position(2);
    test.tap(Touch, at);
    assert_eq!(test.viewer.selected(), Some(2));
    test.tap(Touch, [400.0, 590.0]);
    assert_eq!(test.viewer.selected(), None);
}

#[test]
fn fingers_pinch_and_drag() {
    let Some(mut test) = Test::new() else { return };
    // While everything can be seen, there is nowhere to drag it to.
    test.input(Input::Magnify([400.0, 300.0], 3.0));
    test.rest();
    let before = test.viewer.view();
    test.input(Input::Down(Touch, 1, [300.0, 300.0]));
    test.input(Input::Down(Touch, 2, [500.0, 300.0]));
    test.input(Input::Move(Touch, 1, [200.0, 300.0]));
    test.input(Input::Move(Touch, 2, [600.0, 300.0]));
    let zoomed = test.viewer.view();
    assert!((zoomed.zoom / before.zoom - 2.0).abs() < 0.01);
    assert!(
        (zoomed.x - before.x).abs() * zoomed.zoom < 1.0,
        "center stays"
    );
    test.input(Input::Up(Touch, 1, [200.0, 300.0]));
    test.input(Input::Up(Touch, 2, [600.0, 300.0]));

    let before = test.viewer.view();
    test.input(Input::Down(Touch, 3, [400.0, 300.0]));
    test.input(Input::Move(Touch, 3, [430.0, 300.0]));
    let moved = test.viewer.view();
    assert!(((before.x - moved.x) * moved.zoom - 30.0).abs() < 0.01);
    test.input(Input::Cancel);
}

/// Two fingers around the middle of the window, turned from one angle to another in degrees.
fn turn_fingers(test: &mut Test, from: i32, to: i32) {
    let at = |side: f32, angle: i32| {
        let (sin, cos) = (angle as f32).to_radians().sin_cos();
        [400.0 + side * cos, 300.0 + side * sin]
    };
    let step = if to > from { 3 } else { -3 };
    for i in 1..=(to - from) / step {
        for (id, side) in [(1, -150.0), (2, 150.0)] {
            test.input(Input::Move(Touch, id, at(side, from + i * step)));
        }
        test.frame();
    }
}

/// Turning is only looking: the photos stay as they are.
#[test]
fn two_fingers_turn_the_view() {
    let Some(mut test) = Test::for_pictures() else {
        return;
    };
    let put = |test: &mut Test| {
        test.input(Input::Down(Touch, 1, [250.0, 300.0]));
        test.input(Input::Down(Touch, 2, [550.0, 300.0]));
    };
    let lift = |test: &mut Test| {
        for id in [1, 2] {
            test.input(Input::Up(Touch, id, [400.0, 300.0]));
        }
        test.rest();
    };
    let turn = |test: &Test| test.viewer.turn().to_degrees();
    // In the cloud, what is below the fingers stays there.
    test.rest();
    let before = test.viewer.view();
    put(&mut test);
    // Fingers that pinch turn a little as well.
    turn_fingers(&mut test, 0, 12);
    assert_eq!(turn(&test), 0.0);
    turn_fingers(&mut test, 12, 72);
    test.picture("cloud-turned");
    lift(&mut test);
    // It stays as it was let go.
    let cloud = turn(&test);
    assert!((40.0..55.0).contains(&cloud), "{cloud}");
    let after = test.viewer.view();
    assert!((after.zoom / before.zoom - 1.0).abs() < 0.02);

    // Opening the photo in the middle leaves the view turned.
    test.input(Input::Key(Key::Fit));
    test.rest();
    assert_eq!(turn(&test), cloud);
    let open = test.viewer.focused().expect("a photo is open");
    let seen = |test: &Test| {
        let photo = test.viewer.scene().base[open];
        let side = test.viewer.view().zoom * test.viewer.photo_swell(open);
        let (w, h) = (photo.width as f64 * side, photo.height as f64 * side);
        let (sin, cos) = test.viewer.turn().sin_cos();
        [w * cos.abs() + h * sin.abs(), w * sin.abs() + h * cos.abs()]
    };
    let fits = |test: &Test| {
        let [w, h] = seen(test);
        // The rest is the margin, and photos breathe.
        assert!(w < 745.0 && h < 550.0, "{w} x {h}");
        assert!(w > 650.0 || h > 430.0, "{w} x {h}");
        let [x, y] = test.viewer.photo_position(open);
        assert!((x - 400.0).hypot(y - 300.0) < 20.0, "at {x}, {y}");
    };
    fits(&test);

    // An open photo stays in the window at any angle, and close to a quarter it goes there.
    put(&mut test);
    for from in (0..72).step_by(12) {
        turn_fingers(&mut test, from, from + 12);
        fits(&test);
    }
    lift(&mut test);
    test.picture("photo-turned");
    assert!((turn(&test) - 90.0).abs() < 0.01, "{}", turn(&test));
    fits(&test);

    // The compass turns it back.
    test.tap_control(Touch, TURN_BACK);
    test.rest();
    assert_eq!(turn(&test), 0.0);
    assert!(!test.there(TURN_BACK));
    fits(&test);

    // On a trackpad, first too little and then enough.
    for (steps, turned) in [(3, false), (15, true)] {
        for _ in 0..steps {
            test.input(Input::Twist(0.08));
            test.frame();
        }
        test.input(Input::TwistEnd);
        test.rest();
        assert_eq!(turn(&test) != 0.0, turned);
    }
    // So does the key for everything.
    test.input(Input::Key(Key::Home));
    test.rest();
    assert_eq!(turn(&test), 0.0);
    assert!(test.edit_of(open).is_none(), "no photo was changed");
}

#[test]
fn the_mouse_turns_the_view_with_a_key() {
    let Some(mut test) = Test::for_pictures() else {
        return;
    };
    let turn = |test: &Test| test.viewer.turn().to_degrees();
    test.open(4);
    test.rest();
    // Around the middle of the window.
    let at = |angle: i32| {
        let (sin, cos) = (angle as f32).to_radians().sin_cos();
        [400.0 + 180.0 * cos, 300.0 + 180.0 * sin]
    };
    let drag = |test: &mut Test, to: i32| {
        test.input(Input::Down(Mouse, 9, at(0)));
        for i in 1..=to.abs() / 2 {
            test.input(Input::Move(Mouse, 9, at(2 * i * to.signum())));
            test.frame();
        }
    };
    test.input(Input::TurnKey(true));
    drag(&mut test, -70);
    assert!((turn(&test) + 70.0).abs() < 0.1, "{}", turn(&test));
    test.picture("compass");
    // The key can be let go before the button.
    test.input(Input::TurnKey(false));
    test.input(Input::Up(Mouse, 9, at(-70)));
    test.rest();
    assert!((turn(&test) + 70.0).abs() < 0.1, "{}", turn(&test));
    // The mouse drags what is below it, in any direction, and the wheel leaves it there.
    let place = test.viewer.photo_position(4);
    test.input(Input::Down(Mouse, 9, [400.0, 300.0]));
    test.input(Input::Move(Mouse, 9, [450.0, 320.0]));
    let moved = test.viewer.photo_position(4);
    let by = [moved[0] - place[0], moved[1] - place[1]];
    assert!(
        (by[0] - 50.0).abs() < 8.0 && (by[1] - 20.0).abs() < 8.0,
        "{by:?}"
    );
    test.input(Input::Cancel);
    assert!((turn(&test) + 70.0).abs() < 0.1, "nothing else turns it");
    // Another program that comes to the front ends it, and nothing springs back.
    test.input(Input::TurnKey(true));
    drag(&mut test, 40);
    test.input(Input::Cancel);
    test.input(Input::Move(Mouse, 9, at(80)));
    test.rest();
    assert!((turn(&test) + 30.0).abs() < 0.1, "{}", turn(&test));
    assert!(test.edit_of(4).is_none(), "no photo was changed");

    // Changing the photo itself has a button of its own.
    test.input(Input::TurnKey(false));
    test.tap_control(Mouse, EDIT_PHOTO);
    test.until("the editor", |t| t.viewer.editor().is_some());
}

#[test]
fn the_middle_button_moves_the_view() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Magnify([400.0, 300.0], 3.0));
    test.rest();
    let moved = |test: &mut Test| {
        let before = test.viewer.view();
        test.input(Input::Grab([400.0, 300.0]));
        test.input(Input::Move(Mouse, 9, [401.0, 300.0]));
        test.input(Input::Move(Mouse, 9, [430.0, 310.0]));
        let after = test.viewer.view();
        assert_eq!(after.zoom, before.zoom);
        let by = [before.x - after.x, before.y - after.y].map(|by| by * after.zoom);
        test.input(Input::Cancel);
        test.input(Input::Move(Mouse, 9, [500.0, 300.0]));
        assert_eq!(test.viewer.view(), after, "it was let go");
        by.map(f64::round)
    };
    assert_eq!(moved(&mut test), [30.0, 10.0]);
    // Also while the left button draws around photos, which chooses none.
    test.input(Input::Key(Key::Select));
    assert_eq!(moved(&mut test), [30.0, 10.0]);
    assert!(test.viewer.chosen().is_empty());
}

#[test]
fn a_finger_that_the_system_takes_away_is_gone() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Magnify([400.0, 300.0], 3.0));
    test.rest();
    test.input(Input::Down(Touch, 1, [100.0, 300.0]));
    test.input(Input::Lost(1));
    // It moves the view, and does not zoom together with the lost one.
    let before = test.viewer.view();
    test.input(Input::Down(Touch, 2, [400.0, 300.0]));
    // The message can also come after a finger was lifted.
    test.input(Input::Lost(1));
    test.input(Input::Move(Touch, 2, [430.0, 300.0]));
    let moved = test.viewer.view();
    assert_eq!(moved.zoom, before.zoom);
    assert!(((before.x - moved.x) * moved.zoom - 30.0).abs() < 0.01);
    test.input(Input::Up(Touch, 2, [430.0, 300.0]));

    // On a button, it does not press it.
    let at = test.center(SETTINGS);
    test.input(Input::Down(Touch, 3, at));
    test.input(Input::Lost(3));
    test.input(Input::Up(Touch, 3, at));
    test.frame();
    assert!(!test.there(SYSTEM_NOTICES), "nothing was opened");
}

#[test]
fn sliding_over_a_control_does_not_press_it() {
    let Some(mut test) = Test::new() else { return };
    test.tap_control(Touch, SETTINGS);
    let before = test.shared.preferences().clone();
    let view = test.viewer.view();
    let [x, y] = test.center(THEME_PAPER);
    let scroll_from = test.center(THEME_PAPER)[1];
    test.input(Input::Down(Touch, 1, [x, y]));
    test.input(Input::Move(Touch, 1, [x, y - 60.0]));
    test.frame();
    test.input(Input::Move(Touch, 1, [x, y]));
    test.input(Input::Up(Touch, 1, [x, y]));
    test.rest();
    assert_eq!(*test.shared.preferences(), before);
    assert_eq!(test.viewer.view(), view, "the canvas behind stays put");
    // The panel is taller than this window, so it scrolls.
    test.input(Input::Wheel([x, y], -3.0));
    test.frame();
    assert!(test.center(THEME_PAPER)[1] < scroll_from);
}

#[test]
fn everything_works_with_keys() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Enter));
    test.rest();
    let first = test.viewer.focused().expect("Enter opens a photo");
    let (key, next) = if first < 8 {
        (Key::Right, first + 1)
    } else {
        (Key::Left, first - 1)
    };
    test.input(Input::Key(key));
    test.rest();
    assert_eq!(test.viewer.focused(), Some(next));
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert_eq!(test.viewer.focused(), None);

    // Tab reaches the settings button, and Enter presses it.
    test.tab_to(SETTINGS);
    test.input(Input::Key(Key::Enter));
    test.rest();
    assert!(test.viewer.target_rect(CLOSE).is_some());
}

/// The graphics card works out where the smallest photos are, and the processor the
/// others. Both have to agree, also with what a click hits.
#[test]
fn photos_are_drawn_where_they_are_said_to_be() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let line = SIZE[0] as usize;
    // As large as thumbnails, and so small that only the base layer has them.
    let mut tilts = Vec::new();
    for (px, pause, shrink) in [(60.0, 7.0, 1.0), (10.5, 3.0, 4.0)] {
        // A small window has small photos. Its picture is stretched here.
        let size = SIZE.map(|side| side as f32 / shrink);
        test.viewer.resize(size, 1.0);
        test.input(Input::Key(Key::Home));
        test.rest();
        let notches = (px / 0.83 / test.viewer.view().zoom).ln() / 1.25f64.ln();
        test.input(Input::Wheel(size.map(|side| side / 2.0), notches as f32));
        for _ in 0..(pause * 60.0) as u32 {
            test.frame();
        }
        let pixels = test.pixels();
        let zoom = test.viewer.view().zoom as f32;
        assert!((zoom * 0.83 - px as f32).abs() < 1.0, "{zoom}");
        // The background is dark, and the photos are bright inside their lines.
        let bright = |[x, y]: Point| {
            let [x, y] = [x, y].map(|v| (v * shrink) as usize);
            let [r, g, b, _] = pixels[y * line + x].to_le_bytes();
            r.max(g).max(b) > 100
        };
        for i in 0..9 {
            let [x, y] = test.viewer.photo_position(i);
            // The buttons are above it, and in the small window the card about the library below.
            if y < 80.0 || shrink > 1.0 && y > 90.0 {
                continue;
            }
            let photo = test.viewer.scene().base[i];
            let angle = test.viewer.photo_angle(i) as f32;
            tilts.push(angle.abs());
            let (sin, cos) = angle.sin_cos();
            let at = |dx: f32, dy: f32| [x + dx * cos - dy * sin, y + dx * sin + dy * cos];
            let size = zoom * test.viewer.photo_swell(i) as f32;
            let half = [photo.width, photo.height].map(|side| side * size / 2.0);
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let corner = |more: f32| at(sx * (half[0] + more), sy * (half[1] + more));
                let place = format!("photo {i} at {px} pixels, {:?}", corner(0.0));
                // A photo can be dark in one spot.
                let inside = [-0.8, -1.8, -2.8].iter().any(|by| bright(corner(*by)));
                assert!(inside, "nothing inside the corner of {place}");
                assert!(
                    !bright(corner(1.8)),
                    "something outside the corner of {place}"
                );
            }
        }
    }
    assert!(tilts.iter().any(|tilt| *tilt > 0.08), "{tilts:?}");
}

/// Shift+F4 and the menu for fingers go back through the random photos, one at a time.
#[test]
fn random_photos_are_gone_back_to() {
    const MORE: u64 = 4314;
    const BACK: u64 = 3346;
    let Some(mut test) = Test::new() else { return };
    let open = |t: &Test| {
        let scene = t.viewer.scene();
        t.viewer.focused().map(|index| scene.photo_id(index))
    };
    test.input(Input::Key(Key::RandomBack));
    assert_eq!(open(&test), None, "there is none yet");
    let mut seen = Vec::new();
    for _ in 0..4 {
        test.input(Input::Key(Key::Random));
        test.rest();
        seen.push(open(&test).unwrap());
    }
    assert!(seen.windows(2).all(|two| two[0] != two[1]), "{seen:?}");
    // After looking elsewhere, the last one comes first.
    test.input(Input::Key(Key::Home));
    test.rest();
    for photo in seen.iter().rev() {
        test.input(Input::Key(Key::RandomBack));
        test.rest();
        assert_eq!(open(&test), Some(*photo), "{seen:?}");
    }
    test.input(Input::Key(Key::RandomBack));
    assert_eq!(open(&test), Some(seen[0]), "the first one stays");
    test.input(Input::Key(Key::Home));
    test.rest();
    test.tap_control(Touch, MORE);
    test.rest();
    test.tap_control(Touch, BACK);
    assert_eq!(open(&test), Some(seen[0]));
}

/// Where the window is higher than wide, the buttons at the left are below each other, and
/// nothing else is there. The search and those at the right stay at the top. In a wide window
/// all are in a row.
#[test]
fn the_buttons_are_a_column_in_a_tall_window() {
    const WAYS: std::ops::Range<u64> = 4320..4327;
    const ALL: u64 = 4325;
    // In their order, from Import on, and from the search to the settings.
    const COLUMN: [u64; 7] = [901, 902, 1101, 4313, 4310, 4311, 4312];
    const TOP: [u64; 4] = [1100, 4314, 1110, 900];
    let Some(mut test) = Test::for_pictures() else {
        return;
    };
    // Hardly high enough, as on a phone with bars of the system.
    test.viewer.resize([420.0, 680.0], 1.0);
    let places = |t: &Test, ids: &[u64]| -> Vec<Rect> {
        let rects = ids.iter().filter_map(|id| t.viewer.target_rect(*id));
        rects.collect()
    };
    test.rest();
    test.picture("column-0");
    let column = places(&test, &COLUMN);
    assert_eq!(column.len(), COLUMN.len());
    let top = places(&test, &TOP);
    assert_eq!(top.len(), TOP.len());
    for two in top.windows(2) {
        assert!(two[0].y == column[0].y && two[0].x + two[0].w < two[1].x);
    }
    assert!(top[0].center()[0] == 210.0 && top[3].x + top[3].w > 400.0);
    for two in column.windows(2) {
        assert!(two[0].x == two[1].x && two[0].y + two[0].h < two[1].y);
    }

    // The ways to choose come out to the right, and what is said about the photos stays clear
    // of them and of the buttons.
    test.tap_control(Touch, SEARCH);
    test.write("!stars>=4");
    test.until("searched", |t| !t.viewer.scene().search.is_empty());
    test.tap_control(Touch, CLOSE_FINDER);
    test.rest();
    test.tap_control(Touch, 1101);
    test.rest();
    test.tap_control(Touch, ALL);
    test.rest();
    test.tap_control(Touch, 1101);
    test.rest();
    test.picture("column-1");
    let ways: Vec<Rect> = WAYS.filter_map(|id| test.viewer.target_rect(id)).collect();
    assert_eq!(ways.len(), 7);
    let lines = [1102, 1103].map(|id| test.viewer.target_rect(id).unwrap());
    let all = column.iter().chain(&top).chain(&ways).chain(&lines);
    let all: Vec<Rect> = all.copied().collect();
    for (i, one) in all.iter().enumerate() {
        assert!(one.x >= 0.0 && one.x + one.w <= 420.0, "{one:?}");
        for other in &all[i + 1..] {
            let apart = one.x + one.w <= other.x
                || other.x + other.w <= one.x
                || one.y + one.h <= other.y
                || other.y + other.h <= one.y;
            assert!(apart, "{one:?} {other:?}");
        }
    }

    // Groups are beside the buttons, and an open photo has the whole width. The ways are closed
    // first, and then choosing ends.
    test.input(Input::Key(Key::Escape));
    test.input(Input::Key(Key::Escape));
    test.input(Input::Key(Key::Home));
    test.rest();
    let end = column[0].x + column[0].w;
    for i in 0..9 {
        assert!(test.viewer.photo_position(i)[0] > end);
    }
    // The menu of a photo does not shorten its entries.
    test.menu(Touch, test.viewer.photo_position(0));
    assert!(test.viewer.target_rect(1739).unwrap().w > 200.0);
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.input(Input::Key(Key::Random));
    test.rest();
    let open = test.viewer.focused().unwrap();
    assert!((test.viewer.photo_position(open)[0] - 210.0).abs() < 5.0);
    // The buttons are faint in front of it, and can still be pressed.
    test.tap_control(Touch, 902);
    test.rest();
    assert_eq!(test.viewer.focused(), None);
    // In a narrower one, what is least needed goes. All stars fit when photos are sorted.
    test.viewer.resize([360.0, 780.0], 1.0);
    test.rest();
    assert_eq!(TOP.map(|id| test.there(id)), [true, false, true, true]);
    test.input(Input::Key(Key::Sort));
    test.rest();
    assert!((4520..4525).all(|id| test.there(id)));
    test.input(Input::Key(Key::Sort));
    test.rest();

    // A low one keeps those that are needed most, and a tiny one has no room for a column.
    test.viewer.resize([360.0, 400.0], 1.0);
    test.rest();
    assert!([901, 1101, 1100, 900, 4311]
        .iter()
        .all(|id| test.there(*id)));
    assert!(!test.there(4312));
    test.viewer.resize([860.0, 420.0], 1.0);
    test.rest();
    let row = places(&test, &[&COLUMN[..], &TOP].concat());
    assert!(row.iter().all(|rect| rect.y == row[0].y));
}

/// The button in the corner arranges the same groups as a grid, and back.
#[test]
fn photos_are_shown_in_a_grid_and_in_the_cloud_again() {
    const GRID: u64 = 4382;
    let Some(mut test) = Test::with_files() else {
        return;
    };
    test.add_places(&[[41.9, 12.5], [48.85, 2.35]]);
    test.input(Input::Key(Key::Home));
    test.rest();
    let is_grid = |t: &Test| t.viewer.scene().layout.is_grid();
    let anchors = |t: &Test| -> Vec<_> {
        let layout = &t.viewer.scene().layout;
        layout.photos.iter().map(|p| (p.row, p.x, p.y)).collect()
    };
    let before = anchors(&test);
    test.tap_control(Touch, GRID);
    test.until("the grid", is_grid);
    test.rest();
    test.picture("grid");
    // As wide as the window, from the top, and nothing moves.
    let columns = |t: &Test| t.viewer.scene().layout.shape.unwrap().columns;
    let wide = |t: &Test| {
        let half = t.viewer.scene().layout.blocks[0].half[0];
        2.0 * half * t.viewer.view().zoom
    };
    assert!((wide(&test) - 800.0).abs() < 1.0);
    let all = columns(&test);
    assert_eq!(all, 7);
    let first = test.viewer.photo_position(0);
    assert!(
        first[0] < 120.0 && first[1] > 90.0 && first[1] < 300.0,
        "{first:?}"
    );
    test.frame();
    assert_eq!(test.viewer.photo_position(0), first);

    // With Ctrl, the wheel makes photos larger, and the one below it stays in its line. Without
    // it, it scrolls.
    let control = |t: &mut Test, control: bool| {
        t.input(Input::Modifiers {
            shift: false,
            control,
        });
    };
    control(&mut test, true);
    test.input(Input::Wheel(first, 1.0));
    test.until("larger photos", |t| columns(t) < all);
    test.rest();
    control(&mut test, false);
    assert!((wide(&test) - 800.0).abs() < 1.0);
    let now = test.viewer.photo_position(0);
    assert!((now[1] - first[1]).abs() < 40.0, "{first:?} {now:?}");
    test.input(Input::Wheel(first, -1.0));
    test.rest();
    assert!(test.viewer.photo_position(0)[1] < now[1] - 50.0);
    // Fingers can stop anywhere, and the grid fills the window again.
    for _ in 0..12 {
        test.input(Input::Magnify([400.0, 300.0], 0.93));
        test.frame();
    }
    test.until("smaller photos", |t| columns(t) > all);
    test.rest();
    assert!((wide(&test) - 800.0).abs() < 1.0);
    test.input(Input::Key(Key::Home));
    test.rest();

    // A photo opens, where the button is not in the way. Then it is one of the grid again. The
    // name of a group has the menu of the group.
    let small = columns(&test);
    let place = test.viewer.photo_position(0);
    test.tap(Touch, place);
    test.rest();
    test.input(Input::Key(Key::Enter));
    test.rest();
    assert!(test.viewer.focused().is_some() && !test.there(GRID));
    assert!(test.viewer.view().zoom > 400.0);
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(test.viewer.focused().is_none() && columns(&test) == small);
    assert!((wide(&test) - 800.0).abs() < 1.0);
    test.input(Input::Key(Key::Home));
    test.rest();
    let layout = test.viewer.scene().layout.clone();
    let last = layout.groups.len() - 1;
    let [left, below, high] = layout.blocks[last].name;
    let group = &layout.groups[last];
    let place = [group.x + left + 0.2, group.y + below - high / 2.0];
    let at = test.viewer.canvas_position(place);
    test.menu(Touch, at);
    test.rest();
    assert!(test.there(913), "the menu of a group");
    test.input(Input::Key(Key::Escape));
    test.rest();

    // The cloud is as it was.
    test.input(Input::Key(Key::Grid));
    test.until("the cloud", |t| !is_grid(t));
    test.rest();
    assert_eq!(anchors(&test), before);
}

/// The GPU gets only the photo that has changed, and the glow belongs to the photos: nothing
/// of it is over a page.
#[test]
fn a_star_is_sent_alone_and_glows_only_around_photos() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    test.quiet();
    test.input(Input::Key(Key::Groups));
    test.rest();
    let page = test.pixels();
    test.input(Input::Key(Key::Escape));
    test.rest();
    for i in 0..9 {
        let before = test.viewer.scene().number;
        let photo = test.viewer.scene().photo_id(i);
        test.shared.assign(vec![photo], "Rating", "5");
        test.until("the star", |t| t.viewer.scene().glowing.len() == i + 1);
        let changed = test.viewer.scene().changed.clone().unwrap();
        assert_eq!(changed.since, before);
        let only = i as u32..i as u32 + 1;
        assert_eq!(changed.photos, [only]);
    }
    test.quiet();
    test.input(Input::Key(Key::Groups));
    test.rest();
    assert!(page == test.pixels(), "something is over the page");
    test.input(Input::Key(Key::Escape));
    test.rest();

    // The same picture as when all photos are sent again, in one buffer and in several. In a
    // small window only the base layer has them.
    test.viewer.resize(SIZE.map(|side| side as f32 / 4.0), 1.0);
    test.rest();
    test.step = 0.0;
    test.frame();
    let patched = test.pixels();
    for piece in [1 << 20, 4] {
        test.viewer.set_piece(&test.shared, piece);
        test.frame();
        assert!(patched == test.pixels(), "{piece} photos in a buffer");
    }
}
