use super::*;

pub(crate) const EDIT_TABS: u64 = 4000;
pub(crate) const EDIT_TURNS: u64 = 4010;
pub(crate) const EDIT_ANGLE: u64 = 4020;
pub(crate) const EDIT_SHAPES: u64 = 4030;
pub(crate) const EDIT_COLORS: u64 = 4040;
pub(crate) const EDIT_LENS: u64 = 4052;
pub(crate) const EDIT_KNOWN: u64 = 4054;
/// From menu.rs.
pub(crate) const CORRECT_LENS: u64 = 1723;
pub(crate) const EDIT_GRAY: u64 = 4050;
pub(crate) const EDIT_MORE: u64 = 4051;
pub(crate) const EDIT_COMPARE: u64 = 4061;
pub(crate) const SHOW_EDITED: u64 = 4064;
pub(crate) const SHOW_ORIGINAL: u64 = 4065;
pub(crate) const EDIT_CANCEL: u64 = 4062;
pub(crate) const EDIT_DONE: u64 = 4063;
pub(crate) const EDIT_CORNER: u64 = 4070;
pub(crate) const MENU_EDIT: u64 = 1710;
pub(crate) const MENU_COPY_EDIT: u64 = 1711;
pub(crate) const MENU_PASTE_EDIT: u64 = 1712;
pub(crate) const MENU_RESET_EDIT: u64 = 1713;
pub(crate) const MENU_TURNS: u64 = 1714;

impl Test {
    pub(crate) fn edit_of(&self, index: usize) -> memories_engine::Edit {
        let scene = self.viewer.scene();
        scene.snapshot.photos.edit(scene.photo_id(index))
    }

    /// Four for each pixel.
    pub(crate) fn bytes(&mut self) -> Vec<u8> {
        let pixels = self.pixels();
        let row = (SIZE[0] * 4).next_multiple_of(256) as usize / 4;
        let rows = pixels.chunks(row).flat_map(|row| &row[..SIZE[0] as usize]);
        rows.flat_map(|pixel| pixel.to_le_bytes()).collect()
    }

    /// Everything that is loaded shows the photo as it is now.
    pub(crate) fn until_shown(&mut self, index: usize) {
        self.until("the changed photo", |t| {
            let scene = t.viewer.scene();
            let photo = scene.photo_id(index);
            t.shared.progress().is_idle() && t.shared.is_original_current(photo, t.now)
        });
        // They lie over the photo, and one more or less depends on how busy the computer is.
        self.shared.dismiss_notices();
        self.rest();
    }
}

#[test]
fn a_photo_is_changed_in_the_editor() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let before = std::fs::read(test.photos.join("4.jpg")).unwrap();
    for kind in [Touch, Mouse] {
        test.input(Input::Key(Key::Home));
        test.rest();
        let at = test.viewer.photo_position(4);
        test.tap(kind, at);
        test.input(Input::Key(Key::Enter));
        test.rest();
        test.input(Input::Secondary([400.0, 300.0]));
        test.rest();
        test.tap_control(kind, MENU_EDIT);
        test.until("the photo", |t| t.viewer.editor().unwrap().is_ready());
        test.rest();
        // Everything can be reached with a finger.
        for (id, rect) in test.viewer.targets() {
            assert!(rect.w >= 47.4 && rect.h >= 47.4, "{id}: {rect:?}");
        }
        let at = test.center(EDIT_TURNS + 1);
        test.tap(kind, at);
        let edit = |t: &Test| t.viewer.editor().unwrap().edit;
        assert_eq!(edit(&test).turns, 1);
        // Upright now, so the corner is dragged inwards from there.
        let corner = test.center(EDIT_CORNER);
        let to = [corner[0] + 30.0, corner[1] + 70.0];
        test.drag(kind, corner, to);
        let [l, t, r, b] = edit(&test).crop;
        assert!(l > 3000 && t > 3000 && r == u16::MAX && b == u16::MAX);
        // Straight down as well.
        let corner = test.center(EDIT_CORNER);
        test.drag(kind, corner, [corner[0], corner[1] + 40.0]);
        assert!(edit(&test).crop[1] > t + 1000);
        let line = test.viewer.target_rect(EDIT_ANGLE).unwrap();
        let y = line.center()[1];
        test.drag(kind, line.center(), [line.center()[0] + 40.0, y]);
        assert!(edit(&test).angle > 100, "{:?}", edit(&test));
        let at = test.center(EDIT_SHAPES + 1);
        test.tap(kind, at);
        let (w, h) = edit(&test).size((900, 600));
        assert!(w.abs_diff(h) <= 1, "a square: {w} x {h}");

        let at = test.center(EDIT_TABS + 1);
        test.tap(kind, at);
        let line = test.viewer.target_rect(EDIT_COLORS).unwrap();
        test.tap(kind, [line.x + 0.8 * line.w, line.center()[1]]);
        assert!(edit(&test).light.brightness > 30);
        let at = test.center(EDIT_GRAY);
        test.tap(kind, at);
        assert!(edit(&test).light.gray);
        let at = test.center(EDIT_TABS + 2);
        test.tap(kind, at);
        for i in 0..2 {
            let line = test.viewer.target_rect(EDIT_LENS + i).unwrap();
            test.tap(kind, [line.x + 0.85 * line.w, line.center()[1]]);
        }
        let lens = edit(&test).lens;
        assert!(lens.bend > 40 && lens.corners > 40, "{lens:?}");
        // Without the buttons, which answer to the pointer.
        let photo = |t: &mut Test| {
            let mut bytes = t.bytes();
            bytes
                .chunks_mut(SIZE[0] as usize * 4)
                .for_each(|row| row[450 * 4..].fill(0));
            bytes
        };
        let shown = photo(&mut test);
        let at = test.center(EDIT_COMPARE);
        test.tap(kind, at);
        assert!(photo(&mut test) != shown, "the photo as it was");
        test.tap(kind, at);
        assert!(photo(&mut test) == shown);
        // With gray, all three colors are the same in the middle of the photo.
        let rect = test.viewer.editor().unwrap().crop_rect();
        let place = |[x, y]: Point| (y as usize * SIZE[0] as usize + x as usize) * 4;
        let look = |pixels: &[u8], rect: Rect| -> Vec<f32> {
            let mut out = Vec::new();
            for i in 1..8 {
                for j in 1..8 {
                    let x = rect.x + rect.w * i as f32 / 8.0;
                    let y = rect.y + rect.h * j as f32 / 8.0;
                    // A few pixels together, because the size is another one.
                    let near = (-2..=2).flat_map(|a| (-2..=2).map(move |b| (a, b)));
                    let sum: f32 = near
                        .map(|(a, b)| pixels[place([x + a as f32, y + b as f32])] as f32)
                        .sum();
                    out.push(sum / 25.0);
                }
            }
            out
        };
        let at = place(rect.center());
        assert!(shown[at].abs_diff(shown[at + 1]) < 2 && shown[at].abs_diff(shown[at + 2]) < 2);

        // Nothing changes until the user is done.
        assert!(test.edit_of(4).is_none());
        let chosen = edit(&test);
        let in_editor = look(&shown, rect);
        let at = test.center(EDIT_DONE);
        test.tap(kind, at);
        test.until("the end", |t| t.viewer.editor().is_none());
        assert_eq!(test.edit_of(4), chosen);
        test.input(Input::Key(Key::Enter));
        test.until_shown(4);
        // The photo looks as it did in the editor.
        let photo = test.viewer.scene().base[4];
        let zoom = test.viewer.view().zoom as f32;
        let (w, h) = (photo.width * zoom, photo.height * zoom);
        let [x, y] = test.viewer.photo_position(4);
        let rect = Rect::new(x - w / 2.0, y - h / 2.0, w, h);
        let outside = look(&test.bytes(), rect);
        let pairs = in_editor.iter().zip(&outside);
        let far = pairs.map(|(a, b)| (a - b).abs()).sum::<f32>() / outside.len() as f32;
        assert!(
            far < 6.0,
            "{far} with {:?}, notices {:?}, in the editor {in_editor:.0?}, outside {outside:.0?}",
            test.viewer.view(),
            test.titles()
        );

        test.input(Input::Key(Key::Undo));
        test.until("the original", |t| t.edit_of(4).is_none());
    }
    assert_eq!(std::fs::read(test.photos.join("4.jpg")).unwrap(), before);
}

/// The brightness of red at 49 places of a part of the window, a few pixels together.
pub(crate) fn look(pixels: &[u8], rect: Rect) -> Vec<f32> {
    let place = |x: f32, y: f32| (y as usize * SIZE[0] as usize + x as usize) * 4;
    let mut out = Vec::new();
    for (i, j) in (1..8).flat_map(|i| (1..8).map(move |j| (i, j))) {
        let x = rect.x + rect.w * i as f32 / 8.0;
        let y = rect.y + rect.h * j as f32 / 8.0;
        let near = (-2..=2).flat_map(|a| (-2..=2).map(move |b| (a as f32, b as f32)));
        let sum: f32 = near.map(|(a, b)| pixels[place(x + a, y + b)] as f32).sum();
        out.push(sum / 25.0);
    }
    out
}

#[test]
fn a_known_lens_is_corrected_in_the_editor() {
    use memories_testkit::exif::Shot;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let shot = |lens| Shot {
        time: [1, 100],
        aperture: [4, 1],
        iso: 100,
        bias: [0, 1],
        focal: 24,
        bracket: false,
        lens,
    };
    for (name, lens) in [
        ("known", "FE 24-105mm F4 G OSS"),
        ("strange", "XY 24-99mm F4"),
    ] {
        let file = jpeg(&JpegSpec {
            width: 900,
            height: 600,
            seed: 60 + name.len() as u64,
            exif: Some(Exif {
                make: "SONY",
                model: "ILCE-7M4",
                taken: if name == "known" {
                    "2024:07:01 12:00:00"
                } else {
                    "2024:07:02 12:00:00"
                },
                orientation: 1,
                gps: None,
                shot: Some(shot(lens)),
            }),
            ..Default::default()
        });
        std::fs::write(test.photos.join(format!("{name}.jpg")), file).unwrap();
    }
    test.input(Input::Key(Key::Rescan));
    test.until("two more", |t| {
        t.viewer.scene().base.len() == 11 && t.shared.progress().is_idle()
    });
    test.quiet();
    let place = |t: &Test, day: i64| {
        let scene = t.viewer.scene();
        let photos = &scene.snapshot.photos;
        let taken = |i: &usize| {
            let row = photos.position(scene.photo_id(*i)).unwrap();
            photos.taken[row].div_euclid(86_400) == day
        };
        (0..11).find(taken).unwrap()
    };
    // The first and the second of July 2024.
    let (known, strange) = (place(&test, 19_905), place(&test, 19_906));
    let edit = |t: &mut Test, index| {
        t.input(Input::Key(Key::Home));
        t.rest();
        t.open(index);
        t.input(Input::Secondary([400.0, 300.0]));
        t.rest();
        t.tap_control(Mouse, MENU_EDIT);
        t.until("the photo", |t| t.viewer.editor().unwrap().is_ready());
        t.rest();
        let at = t.center(EDIT_TABS + 2);
        t.tap(Mouse, at);
    };
    edit(&mut test, strange);
    test.wait();
    assert!(!test.there(EDIT_KNOWN), "nobody has measured it");
    test.input(Input::Key(Key::Escape));
    test.rest();

    edit(&mut test, known);
    test.until("the lens", |t| t.there(EDIT_KNOWN));
    let rect = test.viewer.editor().unwrap().crop_rect();
    let plain = look(&test.bytes(), rect);
    let at = test.center(EDIT_KNOWN);
    test.tap(Touch, at);
    test.rest();
    let lens = test.viewer.editor().unwrap().edit.lens;
    assert!(!lens.known.is_none());
    let in_editor = look(&test.bytes(), rect);
    let at = test.center(EDIT_DONE);
    test.tap(Mouse, at);
    test.until("the end", |t| t.viewer.editor().is_none());
    assert_eq!(test.edit_of(known).lens, lens);
    test.input(Input::Key(Key::Enter));
    test.until_shown(known);
    // The photo looks as it did in the editor.
    let photo = test.viewer.scene().base[known];
    let zoom = test.viewer.view().zoom as f32;
    let (w, h) = (photo.width * zoom, photo.height * zoom);
    let [x, y] = test.viewer.photo_position(known);
    let outside = look(&test.bytes(), Rect::new(x - w / 2.0, y - h / 2.0, w, h));
    // The one in the middle, because the pattern has hard edges, which some of the places hit.
    let mut far: Vec<f32> = in_editor
        .iter()
        .zip(&outside)
        .map(|(a, b)| (a - b).abs())
        .collect();
    far.sort_by(f32::total_cmp);
    assert!(far[24] < 6.0, "{far:?}");
    let mean = |all: &[f32]| all.iter().sum::<f32>() / all.len() as f32;
    let brighter = mean(&in_editor) - mean(&plain);
    assert!(brighter > 3.0, "the corners are not: {brighter}");

    // The same for many from the menu, and undone.
    test.input(Input::Key(Key::Undo));
    test.until("the original", |t| t.edit_of(known).is_none());
    test.input(Input::Key(Key::Home));
    test.rest();
    test.input(Input::Wheel([400.0, 330.0], -3.0));
    test.rest();
    test.input(Input::Key(Key::Select));
    let corners = [[2.0, 70.0], [798.0, 70.0], [798.0, 598.0], [2.0, 598.0]];
    test.input(Input::Down(Mouse, 7, corners[0]));
    for corner in corners {
        test.input(Input::Move(Mouse, 7, corner));
    }
    test.input(Input::Up(Mouse, 7, corners[3]));
    test.rest();
    // One of the others can be behind the buttons.
    let photo = test.viewer.scene().photo_id(known);
    let chosen = test.viewer.chosen();
    assert!(chosen.len() > 1 && chosen.contains(&photo), "{chosen:?}");
    test.input(Input::Secondary(test.viewer.photo_position(known)));
    test.rest();
    let entry = test.center(CORRECT_LENS);
    test.input(Input::Down(Mouse, 7, entry));
    test.input(Input::Up(Mouse, 7, entry));
    test.until("it is corrected", |t| t.edit_of(known).lens == lens);
    // An older one can stay while the mouse is on it.
    test.until("the news", |t| {
        t.titles().contains(&"Lens corrected in 1 photo")
    });
}

/// The shader of the editor puts the colors together as everything else does.
#[test]
fn colored_edges_are_the_same_in_the_editor() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let (width, height) = (900u32, 600u32);
    // Rings, which are wide enough for places that are not exactly the same.
    let light = |i: u32| {
        let (x, y) = ((i % width) as f32 - 450.0, (i / width) as f32 - 300.0);
        (127.0 + 90.0 * (x.hypot(y) / 22.0).sin()) as u8
    };
    let rings: Vec<u8> = (0..width * height).flat_map(|i| [light(i); 3]).collect();
    let file = std::fs::File::create(test.photos.join("rings.png")).unwrap();
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&rings).unwrap();
    writer.finish().unwrap();
    test.input(Input::Key(Key::Rescan));
    // Its notice comes last, and would cover the photo.
    test.until("one more", |t| {
        t.viewer.scene().base.len() == 10
            && t.shared.progress().is_idle()
            && t.titles().contains(&"1 photo added")
    });
    test.quiet();
    let scene = test.viewer.scene();
    let newest = scene.snapshot.photos.id.iter().max().copied().unwrap();
    // Much more than any lens does.
    let known =
        memories_engine::KnownLens::new([0.0; 3], [0.0; 3], [0.03, 0.0, 0.01, 0.0, -0.04, 0.0]);
    let edit = memories_engine::Edit {
        lens: memories_engine::Lens {
            known,
            ..Default::default()
        },
        ..Default::default()
    };
    test.shared.edit(vec![newest], edit);
    let place = |t: &Test| {
        let scene = t.viewer.scene();
        (0..10).find(|i| scene.photo_id(*i) == newest).unwrap()
    };
    test.until("the change", |t| !t.edit_of(place(t)).is_none());
    let index = place(&test);
    test.open(index);
    test.input(Input::Key(Key::Enter));
    test.until_shown(index);
    test.rest();
    let colors = |bytes: &[u8], rect: Rect| -> Vec<[f32; 3]> {
        let at = |i: usize, sides: usize| 0.1 + 0.8 * i as f32 / (sides - 1) as f32;
        let places = (0..77).map(|i| (at(i % 11, 11), at(i / 11, 7)));
        let row = SIZE[0] as usize * 4;
        places
            .map(|(u, v)| {
                let (x, y) = (rect.x + u * rect.w, rect.y + v * rect.h);
                let pixel = y as usize * row + x as usize * 4;
                std::array::from_fn(|c| bytes[pixel + c] as f32)
            })
            .collect()
    };
    let photo = test.viewer.scene().base[index];
    let zoom = (test.viewer.view().zoom * test.viewer.photo_swell(index)) as f32;
    let (w, h) = (photo.width * zoom, photo.height * zoom);
    let [x, y] = test.viewer.photo_position(index);
    let outside = colors(&test.bytes(), Rect::new(x - w / 2.0, y - h / 2.0, w, h));
    test.input(Input::Key(Key::Edit));
    test.until("the photo", |t| t.viewer.editor().unwrap().is_ready());
    test.rest();
    let rect = test.viewer.editor().unwrap().crop_rect();
    let inside = colors(&test.bytes(), rect);
    for color in 0..3 {
        let apart = |a: &[[f32; 3]], b: &[[f32; 3]], other: usize| -> f32 {
            let mut all: Vec<f32> = (a.iter().zip(b))
                .map(|(a, b)| (a[color] - b[other]).abs())
                .collect();
            all.sort_by(f32::total_cmp);
            all[all.len() / 2]
        };
        let same = apart(&inside, &outside, color);
        assert!(same < 9.0, "{color}: {same}");
        // Without it, all three would be gray.
        let gray = apart(&outside, &outside, 1);
        assert!(color == 1 || gray > 12.0, "{color}: {gray}");
    }
}

#[test]
fn a_changed_photo_can_be_seen_as_it_is_in_its_file() {
    let Some(mut test) = Test::new() else { return };
    test.open(4);
    // Nothing to show of a photo that was not changed.
    test.input(Input::Key(Key::Original));
    test.rest();
    assert!(test.viewer.editor().is_none() && !test.there(SHOW_ORIGINAL));

    test.input(Input::Key(Key::Turn(true)));
    test.until("the button", |t| t.there(SHOW_ORIGINAL));
    test.tap_control(Touch, SHOW_ORIGINAL);
    test.until("the file", |t| {
        t.viewer.editor().is_some_and(|editor| editor.is_ready())
    });
    test.rest();
    // It only looks: keys that change do nothing.
    test.input(Input::Key(Key::Turn(true)));
    let editor = test.viewer.editor().unwrap();
    assert!(editor.only_original && !editor.is_changed());
    test.tap_control(Mouse, SHOW_EDITED);
    test.until("back", |t| t.viewer.editor().is_none());
    test.until("the button again", |t| t.there(SHOW_ORIGINAL));
    test.input(Input::Key(Key::Original));
    assert!(test.viewer.editor().is_some());
    test.input(Input::Key(Key::Original));
    test.until("back", |t| t.viewer.editor().is_none());
}

#[test]
fn the_editor_asks_before_changes_are_lost() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(4);
    test.tap(Mouse, at);
    // Without changes, it only closes.
    for key in [Key::Escape, Key::Enter] {
        test.input(Input::Key(Key::Edit));
        test.rest();
        assert!(test.viewer.editor().is_some());
        test.input(Input::Key(key));
        test.rest();
        assert!(test.viewer.editor().is_none() && !test.viewer.has_question());
    }
    test.input(Input::Key(Key::Edit));
    test.until("the photo", |t| t.viewer.editor().unwrap().is_ready());
    test.input(Input::Key(Key::Turn(true)));
    // Nothing behind it is reached.
    test.input(Input::Key(Key::Digit(5)));
    test.input(Input::Wheel([300.0, 200.0], 5.0));
    let view = test.viewer.view();
    let at = test.center(EDIT_CANCEL);
    test.tap(Touch, at);
    assert!(test.viewer.has_question());
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(test.viewer.editor().is_some(), "still there");
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(test.viewer.has_question());
    let discard = test.viewer.targets().into_iter().map(|(id, _)| id);
    let discard = discard
        .filter(|id| (3010..3020).contains(id))
        .max()
        .unwrap();
    test.tap_control(Touch, discard);
    assert!(test.viewer.editor().is_none());
    assert_eq!(test.viewer.view(), view);
    assert!(test.edit_of(4).is_none() && test.viewer.scene().marks.is_empty());
}

#[test]
fn photos_are_turned_at_once_and_changes_are_copied() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let at = test.viewer.photo_position(4);
    test.tap(Mouse, at);
    test.input(Input::Key(Key::Enter));
    test.until_shown(4);
    // Right of the middle before, and below it after a turn to the right.
    let wide = test.longest(4) as f32;
    let before = test.green()(500, 300);
    test.input(Input::Key(Key::Turn(true)));
    test.until("the turn", |t| t.edit_of(4).turns == 1);
    // In the very next picture, although nothing of it was loaded yet.
    let [x, y] = test.viewer.photo_position(4);
    let at = y + 100.0 / wide * test.longest(4) as f32;
    let near = test.green()(x as i32, at as i32);
    assert!((near - before).abs() < 40, "{near} and {before}");
    test.input(Input::Key(Key::Enter));
    test.until_shown(4);

    // To two others, by the menu.
    test.input(Input::Secondary([400.0, 300.0]));
    test.rest();
    assert!(!test.there(MENU_PASTE_EDIT));
    test.tap_control(Touch, MENU_COPY_EDIT);
    test.input(Input::Key(Key::Home));
    test.rest();
    for index in [1, 7] {
        let at = test.viewer.photo_position(index);
        test.input(Input::Secondary(at));
        test.rest();
        assert!(!test.there(MENU_RESET_EDIT));
        test.tap_control(Mouse, MENU_PASTE_EDIT);
        test.until("the same", |t| t.edit_of(index) == t.edit_of(4));
    }
    let at = test.viewer.photo_position(7);
    test.input(Input::Secondary(at));
    test.rest();
    test.tap_control(Touch, MENU_TURNS);
    test.until("turned back", |t| t.edit_of(7).is_none());
    let at = test.viewer.photo_position(1);
    test.input(Input::Secondary(at));
    test.rest();
    test.tap_control(Touch, MENU_RESET_EDIT);
    test.until("the original", |t| t.edit_of(1).is_none());
}

#[test]
fn the_editor_fits_into_small_windows() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(4);
    test.tap(Mouse, at);
    test.input(Input::Key(Key::Edit));
    test.until("the photo", |t| t.viewer.editor().unwrap().is_ready());
    for size in [
        [360.0, 740.0],
        [740.0, 360.0],
        [320.0, 480.0],
        [320.0, 320.0],
    ] {
        test.viewer.resize(size, 1.0);
        test.rest();
        for tab in 0..2 {
            let at = test.center(EDIT_TABS + tab);
            test.tap(Touch, at);
            // Page by page, if not everything fits.
            let mut found = std::collections::HashSet::new();
            for _ in 0..8 {
                for (id, rect) in test.viewer.targets() {
                    found.insert(id);
                    assert!(rect.w >= 47.4 && rect.h >= 47.4, "{size:?} {id}: {rect:?}");
                    let handle = (EDIT_CORNER..EDIT_CORNER + 9).contains(&id);
                    let inside = rect.x >= -3.0 && rect.x + rect.w <= size[0] + 3.0;
                    let inside = inside && rect.y >= -3.0 && rect.y + rect.h <= size[1] + 3.0;
                    assert!(inside || handle, "{size:?} {id}: {rect:?}");
                }
                if test.there(EDIT_MORE) {
                    let at = test.center(EDIT_MORE);
                    test.tap(Touch, at);
                }
            }
            let expected = match tab {
                0 => (EDIT_TURNS..EDIT_TURNS + 4).chain([EDIT_ANGLE]).collect(),
                _ => (EDIT_COLORS..EDIT_COLORS + 6)
                    .chain([EDIT_GRAY])
                    .collect::<Vec<_>>(),
            };
            assert!(
                expected.iter().all(|id| found.contains(id)),
                "{size:?} {tab}"
            );
            assert!(found.contains(&EDIT_DONE) && found.contains(&EDIT_CANCEL));
            let photo = test.viewer.editor().unwrap().crop_rect();
            assert!(photo.w > 40.0 && photo.h > 40.0, "{size:?}: {photo:?}");
        }
    }
}
