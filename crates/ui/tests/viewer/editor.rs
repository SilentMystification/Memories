use super::*;

pub(crate) const EDIT_TABS: u64 = 4000;
pub(crate) const EDIT_TURNS: u64 = 4010;
pub(crate) const EDIT_ANGLE: u64 = 4020;
pub(crate) const EDIT_SHAPES: u64 = 4030;
pub(crate) const EDIT_COLORS: u64 = 4040;
pub(crate) const EDIT_LENS: u64 = 4052;
pub(crate) const EDIT_GRAY: u64 = 4050;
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
        let pixels = self.pixels().into_iter();
        pixels.flat_map(u32::to_le_bytes).collect()
    }

    /// Everything that is loaded shows the photo as it is now.
    pub(crate) fn until_shown(&mut self, index: usize) {
        self.until("the changed photo", |t| {
            let scene = t.viewer.scene();
            let photo = scene.photo_id(index);
            t.shared.progress().is_idle() && t.shared.is_original_current(photo, t.now)
        });
        // They lie over the photo, and one more or less depends on how busy the computer is.
        self.quiet();
    }
}

#[test]
fn a_photo_is_changed_in_the_editor() {
    let Some(mut test) = Test::with_files_and_pixels() else {
        return;
    };
    let before = std::fs::read(test.photos.join("4.jpg")).unwrap();
    for kind in BY_TOUCH {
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
                    // The same part of the picture, however large it is shown. So many pixels in
                    // one place would be another part of it.
                    let near = (-4..=4).flat_map(|a| (-4..=4).map(move |b| (a, b)));
                    let step = [rect.w * 0.01, rect.h * 0.01];
                    let at = |(a, b): (i32, i32)| {
                        place([x + a as f32 * step[0], y + b as f32 * step[1]])
                    };
                    let sum: f32 = near.map(|near| pixels[at(near)] as f32).sum();
                    out.push(sum / 81.0);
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
