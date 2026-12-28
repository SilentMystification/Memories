use super::*;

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
fn a_double_tap_shows_a_photo_as_large_as_its_thumbnail() {
    let Some(mut test) = Test::new() else { return };
    // The largest thumbnail has 512 pixels, which fit into this window.
    let longest = |t: &Test, i: usize| {
        let photo = t.viewer.scene().base[i];
        photo.width.max(photo.height) * t.viewer.view().zoom as f32
    };
    for kind in [Touch, Mouse] {
        // The first tap selects it at once and moves nothing.
        let home = test.viewer.view();
        let at = test.viewer.photo_position(4);
        test.input(Input::Down(kind, 7, at));
        test.input(Input::Up(kind, 7, at));
        for _ in 0..6 {
            test.frame();
        }
        assert_eq!(test.viewer.view(), home, "{kind:?}");
        assert_eq!(test.viewer.selected(), Some(4), "{kind:?}");
        test.input(Input::Down(kind, 7, at));
        test.input(Input::Up(kind, 7, at));
        assert_eq!(test.viewer.focused(), Some(4), "at once");
        test.now += 0.5;
        test.rest();
        assert_eq!(test.viewer.focused(), Some(4), "{kind:?}");
        assert!((longest(&test, 4) - 512.0).abs() < 1.0);
        let [x, y] = test.viewer.photo_position(4);
        assert!((x - 400.0).abs() < 1.0 && (y - 300.0).abs() < 1.0);
        // The next one shows it in the whole window, and it is loaded by then.
        let photo = test.viewer.scene().photo_id(4);
        test.until("the whole photo", |t| {
            t.shared.original_size(photo).is_some()
        });
        test.double_tap(kind, [400.0, 300.0]);
        assert_eq!(test.viewer.focused(), Some(4), "{kind:?}");
        // And from there back to that size.
        assert!(longest(&test, 4) > 600.0);
        test.double_tap(kind, [400.0, 300.0]);
        assert_eq!(test.viewer.focused(), Some(4), "{kind:?}");
        assert!((longest(&test, 4) - 512.0).abs() < 1.0);
        test.input(Input::Key(Key::Home));
        test.rest();
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
}

#[test]
fn a_photo_answers_to_the_mouse() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let at = test.viewer.photo_position(4);
    let before = test.pixels();
    let widest = |t: &mut Test| {
        let still = t.viewer.photo_angle(4);
        let mut most = 0f64;
        for _ in 0..25 {
            t.frame();
            most = most.max((t.viewer.photo_angle(4) - still).abs());
        }
        most
    };
    test.input(Input::Move(Mouse, 7, at));
    assert!(widest(&mut test) > 0.004);
    assert_eq!(test.viewer.selected(), None, "only looked at");
    assert!(test.pixels() != before, "it has an outline");
    // Also for those who want everything to stay in its place.
    let mut new = test.shared.preferences().clone();
    new.still = true;
    test.shared.change_preferences(new);
    test.frame();
    test.input(Input::Down(Mouse, 7, at));
    test.input(Input::Up(Mouse, 7, at));
    // Not after coming to rest, because the shaking is over then.
    assert!(widest(&mut test) > 0.004);
    assert_eq!(test.viewer.selected(), Some(4));
}

/// Once when the mouse reaches it, and not again while it stays or moves on it.
#[test]
fn a_photo_shakes_once_under_the_mouse() {
    let Some(mut test) = Test::new() else { return };
    let mut new = test.shared.preferences().clone();
    new.still = true;
    test.shared.change_preferences(new);
    test.rest();
    let widest = |t: &mut Test, still: f64| {
        let mut most = 0f64;
        for _ in 0..90 {
            t.frame();
            most = most.max((t.viewer.photo_angle(4) - still).abs());
        }
        most
    };
    let still = test.viewer.photo_angle(4);
    let at = test.viewer.photo_position(4);
    test.input(Input::Move(Mouse, 7, at));
    assert!(widest(&mut test, still) > 0.004);
    test.rest();
    // What is left fades without an end, but can no longer be seen.
    assert!(widest(&mut test, still) < 1e-4, "it stays there");
    test.input(Input::Move(Mouse, 7, [at[0] + 3.0, at[1] + 2.0]));
    assert!(widest(&mut test, still) < 1e-4, "still the same photo");
    test.input(Input::Move(Mouse, 7, [2.0, 598.0]));
    test.rest();
    test.input(Input::Move(Mouse, 7, at));
    assert!(widest(&mut test, still) > 0.004, "it comes back");

    // Not when it is large, and not when a zoom brings it below the mouse.
    test.input(Input::Move(Mouse, 7, [2.0, 598.0]));
    test.rest();
    test.input(Input::Key(Key::Home));
    test.rest();
    let at = test.viewer.photo_position(4);
    test.double_tap(Touch, at);
    assert_eq!(test.viewer.focused(), Some(4));
    let still = test.viewer.photo_angle(4);
    test.input(Input::Move(Mouse, 7, [400.0, 300.0]));
    assert!(widest(&mut test, still) < 1e-4, "it is looked at");
}

#[test]
fn a_photo_fills_the_window_with_one_key() {
    let Some(mut test) = Test::new() else { return };
    let filled = |t: &Test, index: usize| {
        let [x, y] = t.viewer.photo_position(index);
        let base = &t.viewer.scene().base[index];
        let side = base.width * t.viewer.view().zoom as f32;
        assert!((x - 400.0).abs() < 2.0 && (y - 300.0).abs() < 2.0);
        side
    };
    // The one below the mouse, from far away.
    let at = test.viewer.photo_position(4);
    test.input(Input::Move(Mouse, 7, at));
    test.frame();
    test.input(Input::Key(Key::Fit));
    test.rest();
    let side = filled(&test, 4);
    // The same from closer.
    for _ in 0..4 {
        test.input(Input::Key(Key::Plus));
    }
    test.rest();
    let base = test.viewer.scene().base[4].width;
    assert!(base * test.viewer.view().zoom as f32 > 1.5 * side);
    test.input(Input::Key(Key::Fit));
    test.rest();
    assert!((filled(&test, 4) - side).abs() < 1.0);
}

/// Control can stay held down meanwhile.
#[test]
fn control_and_delete_take_one_word_of_the_search_at_a_time() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Search));
    test.rest();
    test.input(Input::Text("camera:nobody text:ramen".into()));
    let control = |control| Input::Modifiers {
        shift: false,
        control,
    };
    test.input(control(true));
    for left in ["camera:nobody text:", "camera:nobody ", "camera:", ""] {
        test.input(Input::Key(Key::EraseWord));
        test.until(left, |t| t.viewer.scene().search.trim() == left.trim());
    }
    test.input(control(false));
}

/// All that goes on is in one place, which steps back for photos.
#[test]
fn what_goes_on_is_told_in_one_place() {
    use memories_engine::{Background, Quiet};
    /// From workers.rs in `ui`.
    const WORKERS: u64 = 1520;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let quiet = |what, done, all| Quiet { what, done, all };
    let progress = memories_engine::Progress {
        background: vec![
            quiet(Background::Faces, 1204, 9876),
            quiet(Background::Texts, 5310, 9876),
        ],
        thumbs_left: 740,
        thumbs_done: 260,
        file: "IMG_1204.jpg".into(),
        ..Default::default()
    };
    let run = |t: &mut Test, seconds: f64| {
        for _ in 0..(seconds * 60.0) as usize {
            t.shared.pretend(progress.clone());
            t.frame();
        }
    };
    let opacity = |t: &Test| t.shared.workers().opacity();
    assert!(opacity(&test) == 0.0 && !test.there(WORKERS));
    run(&mut test, 4.0);
    assert_eq!(opacity(&test), 1.0);
    assert!(test.titles().is_empty(), "nothing is told twice");
    test.picture("workers-folded");
    for kind in [Mouse, Touch] {
        let folded = test.viewer.target_rect(WORKERS).unwrap();
        let at = folded.center();
        test.touch_and_go(kind, at);
        run(&mut test, 1.0);
        let place = test.shared.workers().rect().unwrap();
        assert!(place.h > 3.0 * folded.h && place.x < 20.0, "{place:?}");
        test.picture("workers");
        test.touch_and_go(kind, at);
        run(&mut test, 1.0);
        let place = test.shared.workers().rect().unwrap();
        assert!((place.h - folded.h).abs() < 1.0);
    }
    // As a photo fills the window it is faint, until the mouse is there. Closer it is gone.
    test.input(Input::Move(Mouse, 7, [790.0, 300.0]));
    let photo = test.viewer.photo_position(4);
    test.input(Input::Magnify(photo, 6.5));
    test.input(Input::Key(Key::Fit));
    run(&mut test, 1.5);
    let faint = opacity(&test);
    assert!(faint > 0.0 && faint < 0.3, "{faint}");
    let place = test.shared.workers().rect().unwrap();
    test.input(Input::Move(Mouse, 7, place.center()));
    run(&mut test, 1.0);
    assert_eq!(opacity(&test), 1.0);
    test.input(Input::Move(Mouse, 7, [790.0, 300.0]));
    test.input(Input::Magnify([400.0, 300.0], 2.0));
    run(&mut test, 1.0);
    assert_eq!(opacity(&test), 0.0);
    assert!(!test.there(WORKERS), "the photo gets all taps");
    let place = test.shared.workers().rect().unwrap();
    test.input(Input::Move(Mouse, 7, place.center()));
    run(&mut test, 1.0);
    assert_eq!(opacity(&test), 0.0, "the mouse does not bring it back");
    // And it goes with the work.
    test.input(Input::Key(Key::Home));
    test.shared.pretend(Default::default());
    // Not at once, because more often comes.
    (0..500).for_each(|_| {
        test.frame();
    });
    assert!(opacity(&test) == 0.0 && !test.there(WORKERS));
}

#[test]
fn badges_fade_with_the_zoom() {
    let Some(mut test) = Test::new() else { return };
    // From where none can be seen to where all can.
    test.input(Input::Wheel([400.0, 300.0], -20.0));
    test.rest();
    let mut seen = vec![test.viewer.badges()];
    let at = test.viewer.photo_position(4);
    for _ in 0..200 {
        test.input(Input::Magnify(at, 1.02));
        test.frame();
        seen.push(test.viewer.badges());
    }
    assert!(seen[0] == 0.0 && *seen.last().unwrap() == 1.0, "{seen:?}");
    let steps = seen.windows(2).map(|pair| pair[1] - pair[0]);
    let steps: Vec<f32> = steps.collect();
    assert!(
        steps.iter().all(|step| (0.0..0.15).contains(step)),
        "{steps:?}"
    );
    // On a screen with twice the pixels, a photo needs twice as many.
    test.input(Input::Key(Key::Home));
    test.rest();
    let zoom_at_half = |t: &mut Test| {
        let at = t.viewer.photo_position(4);
        while t.viewer.badges() < 0.5 {
            t.input(Input::Magnify(at, 1.01));
            t.frame();
        }
        t.viewer.view().zoom
    };
    let usual = zoom_at_half(&mut test);
    test.input(Input::Key(Key::Home));
    test.viewer.resize([1600.0, 1200.0], 2.0);
    test.rest();
    let fine = zoom_at_half(&mut test);
    assert!((fine / usual - 2.0).abs() < 0.05, "{usual} and {fine}");
}

/// The numbers fade in once the whole library is in the window, wherever the user was
/// before, and out again on the way to a photo.
#[test]
fn numbers_of_the_library_show_while_all_of_it_can_be_seen() {
    let Some(mut test) = Test::new() else { return };
    let numbers = test.viewer.scene().numbers;
    assert_eq!((numbers.photos, numbers.copies), (9, 0));
    assert!(numbers.size > 9 * 1000);
    assert_eq!(test.viewer.numbers_shown(), 1.0);

    // Into a corner, away from the middle.
    let corner = [600.0, 200.0];
    let mut seen = Vec::new();
    test.input(Input::Magnify(corner, 6.0));
    for _ in 0..60 {
        test.frame();
        seen.push(test.viewer.numbers_shown());
    }
    assert_eq!(seen.last(), Some(&0.0));
    assert!(seen.windows(2).all(|two| (two[0] - two[1]).abs() < 0.2));
    assert!(seen.iter().any(|shown| (0.2..0.8).contains(shown)));
    test.rest();
    let away = test.viewer.view();
    assert!(away.x.hypot(away.y) * away.zoom > 100.0);

    // And out again, with the mouse in that corner.
    for _ in 0..12 {
        test.input(Input::Wheel(corner, -1.0));
        test.rest();
    }
    let view = test.viewer.view();
    assert_eq!((view.x, view.y), (0.0, 0.0));
    assert_eq!(test.viewer.numbers_shown(), 1.0);
}

#[test]
fn a_double_tap_beside_the_photos_does_nothing() {
    let Some(mut test) = Test::new() else { return };
    // Spots in the group, where one tap would fly to it, and outside.
    let near = |t: &Test, at: Point| {
        (0..9).any(|i| {
            let [x, y] = t.viewer.photo_position(i);
            (x - at[0]).hypot(y - at[1]) < 0.6 * t.viewer.view().zoom as f32
        })
    };
    let all = (0..40).flat_map(|x| (0..30).map(move |y| [x as f32 * 20.0, y as f32 * 20.0]));
    let middle = |at: &Point| (at[0] - 400.0).hypot(at[1] - 300.0);
    let free: Vec<Point> = all.filter(|at| !near(&test, *at)).collect();
    let inside = free
        .iter()
        .copied()
        .min_by(|a, b| middle(a).total_cmp(&middle(b)));
    let home = test.viewer.view();
    for kind in [Touch, Mouse] {
        for at in [inside.unwrap(), [400.0, 590.0]] {
            test.double_tap(kind, at);
            assert_eq!(test.viewer.view(), home, "{kind:?} at {at:?}");
            assert_eq!(test.viewer.focused(), None);
        }
    }
}

#[test]
fn a_slider_sets_how_close_photos_are() {
    let Some(mut test) = Test::new() else { return };
    let spacing = |t: &Test| t.shared.preferences().spacing;
    let shown = |t: &mut Test, percent: u8| {
        assert_eq!(spacing(t), percent);
        t.until("the spacing", |t| t.viewer.scene().spacing == percent);
        t.rest();
        t.viewer.scene().layout.groups[0].radius
    };
    let usual = shown(&mut test, 100);
    for kind in [Touch, Mouse] {
        test.tap_control(kind, SETTINGS);
        let area = test.viewer.target_rect(SPACING).unwrap();
        let y = area.center()[1];
        let end = area.x + area.w - 2.0;
        // A tap at the end, then dragged back beyond the other end.
        test.tap(kind, [end, y]);
        assert!(shown(&mut test, 65) < 0.85 * usual, "{kind:?}");
        test.input(Input::Down(kind, 7, [end, y]));
        test.frame();
        for x in [end - 40.0, area.center()[0], area.x - 60.0] {
            test.input(Input::Move(kind, 7, [x, y + 4.0]));
            test.frame();
        }
        assert_eq!(spacing(&test), 120, "it follows the pointer");
        test.input(Input::Up(kind, 7, [area.x - 60.0, y + 4.0]));
        test.frame();
        assert!(shown(&mut test, 120) > usual);
        // Scrolling the settings from here changes nothing.
        test.input(Input::Down(kind, 7, area.center()));
        test.input(Input::Move(kind, 7, [area.center()[0] + 3.0, y - 40.0]));
        test.frame();
        test.input(Input::Up(kind, 7, [area.center()[0] + 3.0, y - 40.0]));
        test.frame();
        assert_eq!(spacing(&test), 120);
        // With keys.
        while test.viewer.focused_control() != Some(SPACING) {
            test.input(Input::Key(Key::Tab(false)));
            test.frame();
        }
        for _ in 0..2 {
            test.input(Input::Key(Key::Right));
            test.frame();
        }
        assert!((shown(&mut test, 100) - usual).abs() < 1e-3);
        test.tap_control(kind, CLOSE);
    }
}

#[test]
fn the_first_setup_can_be_opened_again() {
    let Some(mut test) = Test::new() else { return };
    let photos = test.viewer.scene().base.len();
    for (kind, by_key) in [(Touch, false), (Mouse, true)] {
        test.tap_control(kind, SETTINGS);
        test.input(Input::Wheel([700.0, 300.0], -60.0));
        test.rest();
        test.tap_control(kind, SETUP);
        test.read_promise(kind);
        // It covers everything, and shows what a new user sees.
        assert!(test.viewer.target_rect(CLOSE).is_none());
        assert!(test.viewer.target_rect(SETTINGS).is_none());
        test.tap_control(kind, WELCOME_FOLDER);
        test.tap_control(kind, WELCOME_IMPORT);
        let wanted = [Action::PickFolder(None), Action::PickImport];
        assert_eq!(test.viewer.take_actions(), wanted);
        if by_key {
            test.input(Input::Key(Key::Escape));
            test.rest();
        } else {
            test.tap_control(kind, WELCOME_DONE);
        }
        assert!(test.viewer.target_rect(WELCOME_DONE).is_none());
        assert!(test.viewer.target_rect(SETTINGS).is_some());
    }
    // Nothing was reset.
    assert_eq!(test.viewer.scene().base.len(), photos);
    assert_eq!(test.shared.folders().len(), 1);
}

/// Zooming in brings the photo under the mouse to the middle, but never away from under
/// the mouse, so that the next turn of the wheel is still on it. Also at its edge, and
/// after small movements of the hand.
#[test]
fn the_wheel_zooms_in_on_the_photo_under_the_mouse() {
    let Some(mut test) = Test::new() else { return };
    let far = |t: &Test, i: usize| {
        let [x, y] = t.viewer.photo_position(i);
        (x - 400.0).hypot(y - 300.0)
    };
    let photo = (0..9)
        .max_by(|a, b| far(&test, *a).total_cmp(&far(&test, *b)))
        .unwrap();
    let start = far(&test, photo);
    let [x, y] = test.viewer.photo_position(photo);
    let mut at = [0.0; 2];
    for edge in [0.0, 0.25] {
        test.input(Input::Key(Key::Home));
        test.rest();
        let [x, y] = if edge == 0.0 {
            [x, y]
        } else {
            test.viewer.photo_position(photo)
        };
        // On the side that is away from the middle, which it would leave first.
        let out = edge * test.viewer.view().zoom as f32 / start;
        at = [x + (x - 400.0) * out, y + (y - 300.0) * out];
        test.input(Input::Move(Mouse, 7, at));
        test.rest();
        for notch in 0..12 {
            // One that is under the mouse gets a line.
            assert_eq!(test.viewer.hovered(), Some(photo), "{edge} after {notch}");
            test.input(Input::Wheel(at, 1.0));
            test.rest();
        }
    }
    assert!(far(&test, photo) < 0.2 * start, "{start}");
    // Once it fills the window, the mouse tells which part to see.
    for _ in 0..12 {
        test.input(Input::Wheel(at, 1.0));
        test.rest();
    }
    let part = [500.0, 380.0];
    let place = |t: &Test| {
        let [x, y] = t.viewer.photo_position(photo);
        let zoom = t.viewer.view().zoom as f32;
        [(part[0] - x) / zoom, (part[1] - y) / zoom]
    };
    let before = place(&test);
    test.input(Input::Wheel(part, 2.0));
    test.rest();
    let after = place(&test);
    assert!((after[0] - before[0]).hypot(after[1] - before[1]) < 0.01);
}

/// The hand moves a little, so that the mouse is just beside the photo. Changes of the
/// library, as during an import, must not make the wheel forget which one it was.
#[test]
fn the_wheel_keeps_its_photo_when_the_library_changes() {
    let Some(mut test) = Test::new() else { return };
    let from_middle = |t: &Test, i: usize| {
        let [x, y] = t.viewer.photo_position(i);
        ([x, y], (x - 400.0).hypot(y - 300.0))
    };
    let photo = (0..9)
        .max_by(|a, b| {
            let far = |i: usize| from_middle(&test, i).1;
            far(*a).total_cmp(&far(*b))
        })
        .unwrap();
    test.tap(Mouse, test.viewer.photo_position(photo));
    assert_eq!(test.viewer.selected(), Some(photo));
    let ([x, y], far) = from_middle(&test, photo);
    // So many pixels farther out than the photo.
    let beyond = |by: f32| [x + (x - 400.0) / far * by, y + (y - 300.0) / far * by];
    let edge = 0.27 * test.viewer.view().zoom as f32;
    test.input(Input::Key(Key::Digit(3)));
    test.input(Input::Wheel(beyond(edge), 1.0));
    test.until("stars", |t| !t.viewer.scene().marks.is_empty());
    test.rest();
    // Less than what counts as another place.
    let at = beyond(edge + 23.0);
    test.input(Input::Move(Mouse, 7, at));
    test.rest();
    assert_ne!(test.viewer.hovered(), Some(photo), "beside it");
    for _ in 0..8 {
        test.input(Input::Wheel(at, 1.0));
        test.rest();
        assert_eq!(test.viewer.hovered(), Some(photo));
    }
}

#[test]
fn the_user_mixes_a_background() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    test.tap_control(Touch, SETTINGS);
    let brightness = OWN + 5;
    assert!(test.viewer.target_rect(brightness).is_none());
    test.tap_control(Touch, OWN);
    let first = test.shared.preferences().theme.clone();
    assert!(first.starts_with("own "), "{first}");
    let before = test.pixels();
    for (kind, which) in [(Touch, OWN + 1), (Mouse, OWN + 2)] {
        test.tap_control(kind, which);
        let old = test.shared.preferences().theme.clone();
        test.reveal(brightness);
        let rect = test.viewer.target_rect(brightness).unwrap();
        test.tap(kind, [rect.x + rect.w * 0.8, rect.y + rect.h / 2.0]);
        assert_ne!(test.shared.preferences().theme, old);
    }
    let corner = |pixels: &[u32]| {
        pixels[5].to_le_bytes()[..3]
            .iter()
            .map(|v| *v as u32)
            .sum::<u32>()
    };
    let after = test.pixels();
    assert!(
        corner(&after) > corner(&before) + 60,
        "the edge is brighter"
    );
}

#[test]
fn the_user_chooses_a_font() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    test.tap_control(Touch, SETTINGS);
    test.input(Input::Wheel([700.0, 300.0], -10.0));
    test.rest();
    assert!(test.viewer.target_rect(FONTS).is_none());
    test.tap_control(Touch, FONT);
    // The first one is the usual font, which is used already.
    assert_eq!(test.shared.take_font_request(), None);
    let before = test.pixels();
    test.tap_control(Mouse, FONTS + 1);
    let name = test.shared.preferences().font.clone();
    assert!(!name.is_empty());
    // One that comes too late is not used.
    assert_eq!(test.shared.take_font_request(), Some(name.clone()));
    assert_eq!(test.shared.take_font_request(), None);
    test.shared.set_fonts(Fonts::load(""));
    test.shared.set_fonts(Fonts::load(&name));
    assert!(test.pixels() != before);
    test.tap_control(Mouse, FONTS);
    assert_eq!(test.shared.take_font_request(), Some(String::new()));
    // A font that is not installed any more.
    test.shared.set_fonts(Fonts::load("No such font"));
    assert!(!Fonts::load("No such font").is_empty());
}

#[test]
fn an_open_photo_stays_in_place_when_the_spacing_changes() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(4);
    test.double_tap(Mouse, at);
    let before = (test.viewer.photo_position(4), test.viewer.view().zoom);
    let photo = test.viewer.scene().photo_id(4);
    let mut new = test.shared.preferences().clone();
    new.spacing = 65;
    test.shared.change_preferences(new);
    test.until("the spacing", |t| t.viewer.scene().spacing == 65);
    test.rest();
    let open = test.viewer.focused().unwrap();
    assert_eq!(test.viewer.scene().photo_id(open), photo);
    let [x, y] = test.viewer.photo_position(open);
    assert!((x - before.0[0]).hypot(y - before.0[1]) < 1.0);
    assert_eq!(test.viewer.view().zoom, before.1);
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

#[test]
fn the_cloud_always_drifts_unless_it_is_turned_off() {
    let Some(mut test) = Test::new() else { return };
    let position = |t: &Test| t.viewer.photo_position(8);
    let run = |t: &mut Test, seconds: f64| {
        for _ in 0..(seconds * 60.0) as usize {
            t.frame();
        }
    };
    let distance = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]);
    // Nine photos fill this window, so look at them from further away.
    test.input(Input::Wheel([400.0, 300.0], -20.0));
    run(&mut test, 2.0);
    let start = position(&test);
    run(&mut test, 6.0);
    assert!(distance(start, position(&test)) > 2.0, "nothing drifts");

    // Whatever the user does, it goes on.
    for control in [
        Input::Move(Mouse, 7, [100.0, 500.0]),
        Input::Key(Key::Settings),
        Input::Secondary(position(&test)),
    ] {
        test.input(control.clone());
        run(&mut test, 1.0);
        let before = position(&test);
        run(&mut test, 2.0);
        assert_ne!(position(&test), before, "{control:?}");
        test.input(Input::Key(Key::Escape));
        run(&mut test, 1.0);
    }
    // Only a finger or button that is held down stops it.
    test.input(Input::Down(Touch, 7, [100.0, 500.0]));
    run(&mut test, 0.3);
    let held = position(&test);
    run(&mut test, 0.3);
    assert_eq!(position(&test), held);
    test.input(Input::Cancel);

    // And it can be turned off.
    test.input(Input::Key(Key::Settings));
    run(&mut test, 0.5);
    test.tap_control(Touch, STILL);
    let now = test.shared.preferences();
    assert!(now.still && !now.moves() && !now.breathes());
    assert!(now.motion && now.breathing, "remembered for later");
    // The others cannot be used meanwhile.
    for id in [MOTION, BREATHING] {
        assert!(test.viewer.target_rect(id).is_none());
    }
    test.input(Input::Key(Key::Settings));
    run(&mut test, 3.0);
    let held = position(&test);
    run(&mut test, 5.0);
    assert_eq!(position(&test), held);
}

/// The switches under "Animation", each for itself.
#[test]
fn every_animation_can_be_turned_off() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Wheel([400.0, 300.0], -20.0));
    test.input(Input::Key(Key::Settings));
    let run = |t: &mut Test| {
        let sizes = |t: &Test| (0..9).map(|i| t.viewer.photo_swell(i)).collect::<Vec<_>>();
        let places = |t: &Test| (0..9).map(|i| t.viewer.photo_angle(i)).collect::<Vec<_>>();
        // Breathing takes some seconds to end.
        (0..240).for_each(|_| {
            t.frame();
        });
        let before = (places(t), sizes(t));
        (0..60).for_each(|_| {
            t.frame();
        });
        [places(t) != before.0, sizes(t) != before.1]
    };
    assert_eq!(run(&mut test), [true, true]);
    test.tap_control(Touch, MOTION);
    assert!(!test.shared.preferences().moves() && test.shared.preferences().breathes());
    assert_eq!(run(&mut test), [false, true]);
    test.tap_control(Mouse, BREATHING);
    assert!(!test.shared.preferences().breathes());
    assert_eq!(run(&mut test), [false, false]);
    test.tap_control(Touch, MOTION);
    assert_eq!(run(&mut test), [true, false]);

    let smooth = test.shared.preferences().smooth;
    test.tap_control(Mouse, SMOOTH);
    assert_eq!(test.shared.preferences().smooth, !smooth);
    test.tap_control(Touch, SMOOTH);
    assert_eq!(test.shared.preferences().smooth, smooth);
}

/// The graphics card works out where the smallest photos are, and the processor the
/// others. Both have to agree, also with what a click hits.
#[test]
fn photos_are_drawn_where_they_are_said_to_be() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let line = (SIZE[0] * 4).next_multiple_of(256) as usize / 4;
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
            // The buttons are above it.
            if y < 80.0 {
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

/// The photos of a very large library do not fit into one buffer of the GPU.
#[test]
fn several_buffers_look_like_one() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, STILL);
    test.tap_control(Mouse, CLOSE);
    for photo in [1, 5, 6] {
        test.input(Input::Key(Key::Escape));
        let at = test.viewer.photo_position(photo);
        test.tap(Mouse, at);
        test.input(Input::Key(Key::Digit(5)));
        test.until("stars", |t| {
            let marks = &t.viewer.scene().marks;
            marks.contains_key(&t.viewer.scene().photo_id(photo))
        });
    }
    test.input(Input::Key(Key::Escape));
    test.input(Input::Key(Key::Home));
    test.quiet();
    // Breathing takes some seconds to end.
    for _ in 0..400 {
        test.frame();
    }
    // Small enough that they come from the base layer.
    test.input(Input::Wheel([400.0, 300.0], -4.0));
    test.rest();
    assert!(test.viewer.view().zoom * 0.83 < 64.0);
    test.viewer.set_piece(&test.shared, 1 << 20);
    test.frame();
    let one = test.pixels();
    for piece in [1, 2, 4, 5, 9] {
        test.viewer.set_piece(&test.shared, piece);
        test.frame();
        assert!(test.pixels() == one, "{piece} in each");
    }

    // A new scene comes in parts, too, and is only shown when it is there.
    test.viewer.set_piece(&test.shared, 2);
    let stars = |t: &Test| t.viewer.scene().marks.len();
    for (key, count) in [(Key::Undo, 2), (Key::Redo, 3)] {
        test.input(Input::Key(key));
        test.until("another scene", |t| stars(t) == count);
        test.quiet();
        test.rest();
        assert_eq!(test.pixels() == one, count == 3);
    }
}
