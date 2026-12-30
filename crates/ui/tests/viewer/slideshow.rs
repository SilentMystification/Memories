use super::*;

pub(crate) const ARRIVALS: u64 = 4101;
pub(crate) const ARRIVALS_CLOSE: u64 = 4200;
pub(crate) const ARRIVALS_ALONE: u64 = 4203;
pub(crate) const ARRIVALS_CARDS: u64 = 4210;

#[test]
fn an_import_is_shown_and_completed() {
    let Some(mut test) = Test::for_pictures() else {
        return;
    };
    // It does not open by itself in a small window, or for what was there before.
    assert!(test.viewer.arrivals().is_none());
    test.tap_control(Touch, SETTINGS);
    test.tap_control(Touch, ARRIVALS);
    let groups = |t: &Test| t.viewer.arrivals().map_or(0, |groups| groups.len());
    assert_eq!(groups(&test), 1);
    for (id, rect) in test.viewer.targets() {
        assert!(rect.w >= 47.4 && rect.h >= 47.4, "{id}: {rect:?}");
    }
    // None of the photos says anything, so they get a camera and a date.
    test.tap_control(Touch, ARRIVALS_CARDS + 1);
    test.input(Input::Text("Old Kodak".into()));
    test.rest();
    test.input(Input::Key(Key::Enter));
    test.until("the camera", |t| {
        let camera = t
            .viewer
            .arrivals()
            .and_then(|all| all.first()?.camera.clone());
        camera.is_some_and(|(_, name)| name == "Old Kodak")
    });
    test.rest();
    test.tap_control(Mouse, ARRIVALS_CARDS + 2);
    test.input(Input::Text("1998-07-04".into()));
    test.rest();
    test.input(Input::Key(Key::Enter));
    test.until("the date", |t| {
        t.viewer
            .arrivals()
            .is_some_and(|all| all[0].undated == 0 && all[0].told == 9)
    });
    test.rest();
    test.input(Input::Key(Key::Undo));
    test.until("without it", |t| {
        t.viewer.arrivals().is_some_and(|all| all[0].undated == 9)
    });
    test.tap_control(Touch, ARRIVALS_CARDS);
    assert!(matches!(
        test.viewer.take_actions()[..],
        [Action::OpenTab(..)]
    ));
    test.tap_control(Touch, ARRIVALS_CLOSE);
    assert!(test.viewer.arrivals().is_none());

    // In a large one it comes with the next import, unless the user does not want that.
    test.viewer.resize([1200.0, 700.0], 1.0);
    for (n, open) in [(0, true), (1, false)] {
        let folder = test.photos.parent().unwrap().join(format!("more {n}"));
        std::fs::create_dir(&folder).unwrap();
        let file = jpeg(&JpegSpec {
            width: 500,
            height: 500 + 40 * n,
            seed: 50 + n as u64,
            ..Default::default()
        });
        std::fs::write(folder.join("new.jpg"), file).unwrap();
        test.shared.folder_picked(None, folder);
        let count = 10 + n as usize;
        test.until("the photo", |t| {
            t.viewer.scene().snapshot.photos.len() == count && t.shared.progress().is_idle()
        });
        test.rest();
        assert_eq!(test.viewer.arrivals().is_some(), open);
        if open {
            test.tap_control(Mouse, ARRIVALS_ALONE);
            test.input(Input::Key(Key::Escape));
            test.rest();
            assert!(test.viewer.arrivals().is_none());
        }
    }
}

#[test]
fn a_group_is_put_into_another_one() {
    const NEST: u64 = 1720;
    let Some(mut test) = Test::for_pictures() else {
        return;
    };
    for (index, name) in [
        (0, "Magfest"),
        (1, "Magfest"),
        (4, "Anime Boston"),
        (5, "Anime Boston"),
    ] {
        let at = test.viewer.photo_position(index);
        test.tap(Mouse, at);
        test.input(Input::Key(Key::AddToGroup));
        test.input(Input::Text(name.into()));
        test.rest();
        test.input(Input::Key(Key::Enter));
        test.rest();
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    test.shared.change_preferences(new);
    let group = |t: &Test, name: &str| {
        let scene = t.viewer.scene();
        let mut all = scene.labels.iter().zip(&scene.layout.groups);
        all.position(|(label, group)| label == name && !group.alone)
    };
    let depth = |t: &Test, name: &str| {
        group(t, name).map(|index| t.viewer.scene().layout.groups[index].depth)
    };
    test.until("the groups", |t| depth(t, "Magfest").is_some());
    test.input(Input::Key(Key::Home));
    test.rest();
    for (kind, name) in [(Touch, "Magfest"), (Mouse, "Anime Boston")] {
        let at = test.viewer.group_edge(group(&test, name).unwrap());
        test.menu(kind, at);
        test.tap_control(kind, NEST);
        test.input(Input::Text("Conventions".into()));
        test.rest();
        test.input(Input::Key(Key::Enter));
        test.until("it is inside", |t| depth(t, name) == Some(2));
        test.input(Input::Key(Key::Home));
        test.rest();
    }
    let outer = group(&test, "Conventions").unwrap();
    assert_eq!(test.viewer.scene().layout.groups[outer].count, 4);
    test.input(Input::Key(Key::Undo));
    test.until("outside again", |t| depth(t, "Anime Boston") == Some(1));
}

/// From slideshow.rs, menu.rs, toolbar.rs and panel.rs in `ui`.
pub(crate) const SLIDE_BACK: u64 = 4300;
pub(crate) const SLIDE_PAUSE: u64 = 4301;
pub(crate) const SLIDE_NEXT: u64 = 4302;
pub(crate) const SLIDE_SHUFFLE: u64 = 4303;
pub(crate) const SLIDE_FASTER: u64 = 4304;
pub(crate) const SLIDE_CLOSE: u64 = 4306;
pub(crate) const SLIDE_FULL: u64 = 4307;
pub(crate) const SLIDES_BUTTON: u64 = 4310;

impl Test {
    /// Presses a control of the slideshow, which only comes once the user does something.
    pub(crate) fn press_in_show(&mut self, kind: PointerKind, id: u64) {
        match kind {
            Mouse => self.input(Input::Move(Mouse, 7, [300.0, 200.0])),
            Touch => self.tap(Touch, [300.0, 200.0]),
        }
        self.input(Input::Move(Mouse, 7, [301.0, 200.0]));
        for _ in 0..30 {
            self.frame();
        }
        let rect = self.viewer.target_rect(id);
        let rect = rect.unwrap_or_else(|| panic!("control {id} is not there"));
        assert!(rect.w >= 47.9 && rect.h >= 47.9, "{id}: {rect:?}");
        self.input(Input::Down(kind, 7, rect.center()));
        self.frame();
        self.input(Input::Up(kind, 7, rect.center()));
        self.frame();
    }

    pub(crate) fn pace(&self) -> (u16, bool) {
        let slides = &self.shared.preferences().slides;
        (slides.seconds, slides.shuffled)
    }
}

#[test]
fn a_slideshow_is_controlled_with_fingers_mouse_and_keys() {
    const EDIT_PHOTO: u64 = 1710;
    const ADD_TO_GROUP: u64 = ASSIGN_PHOTO;
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Slides));
    test.rest();
    let first = test.viewer.slide().unwrap();
    // All of them come, and then the first one again.
    let mut seen = vec![first];
    test.input(Input::Key(Key::Right));
    test.rest();
    for _ in 0..9 {
        if test.viewer.slide() == Some(first) {
            break;
        }
        seen.extend(test.viewer.slide());
        test.input(Input::Key(Key::Right));
        test.rest();
    }
    assert_eq!(test.viewer.slide(), Some(first));
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 9);

    for kind in BY_TOUCH {
        let here = test.viewer.slide();
        test.press_in_show(kind, SLIDE_PAUSE);
        assert!(!test.viewer.keeps_awake());
        test.step = 0.5;
        for _ in 0..40 {
            test.frame();
        }
        test.step = 1.0 / 60.0;
        assert_eq!(test.viewer.slide(), here);
        test.press_in_show(kind, SLIDE_NEXT);
        assert_ne!(test.viewer.slide(), here);
        test.press_in_show(kind, SLIDE_BACK);
        assert_eq!(test.viewer.slide(), here);
        let (seconds, shuffled) = test.pace();
        test.press_in_show(kind, SLIDE_SHUFFLE);
        test.press_in_show(kind, SLIDE_FASTER);
        assert_eq!(test.pace().1, !shuffled);
        assert_ne!(test.pace().0, seconds);
        assert_eq!(test.viewer.slide(), here, "it stays");
        test.press_in_show(kind, SLIDE_PAUSE);
        assert!(test.viewer.keeps_awake());
        // The menu of the photo comes up as in the library, and the photo waits for it.
        for closes in [true, false] {
            test.menu(kind, [300.0, 200.0]);
            assert!(test.there(EDIT_PHOTO) && test.there(ADD_TO_GROUP));
            test.step = 0.5;
            for _ in 0..40 {
                test.frame();
            }
            test.step = 1.0 / 60.0;
            assert_eq!(test.viewer.slide(), here, "it waits");
            if closes {
                test.tap(kind, [2.0, 2.0]);
                test.rest();
                assert!(!test.there(EDIT_PHOTO) && test.viewer.slide().is_some());
            }
        }
        // Questions are in front of it as well.
        test.tap_control(kind, ADD_TO_GROUP);
        test.rest();
        assert!(test.viewer.wants_text() && test.viewer.slide() == here);
        test.input(Input::Key(Key::Escape));
        test.rest();
        assert!(!test.viewer.wants_text() && test.viewer.slide() == here);
        test.press_in_show(kind, SLIDE_FULL);
        assert_eq!(test.viewer.take_actions(), [Action::ToggleFullscreen]);
        test.press_in_show(kind, SLIDE_CLOSE);
        test.rest();
        assert!(test.viewer.slide().is_none() && test.there(SETTINGS));
        test.input(Input::Key(Key::Slides));
        test.rest();
    }
    test.input(Input::Key(Key::Space));
    assert!(!test.viewer.keeps_awake());
    // What needs the whole window ends it.
    test.menu(Mouse, [300.0, 200.0]);
    test.tap_control(Mouse, EDIT_PHOTO);
    test.rest();
    assert!(test.viewer.slide().is_none() && test.viewer.editor().is_some());
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.input(Input::Key(Key::Slides));
    test.rest();
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(test.viewer.slide().is_none());

    // With a button where there is room for it.
    test.viewer.resize([1000.0, 600.0], 1.0);
    test.rest();
    test.tap_control(Touch, SLIDES_BUTTON);
    assert!(test.viewer.slide().is_some());
    // The most important controls fit into a small window.
    test.viewer.resize([360.0, 500.0], 1.0);
    test.press_in_show(Mouse, SLIDE_PAUSE);
    for id in [
        SLIDE_BACK,
        SLIDE_NEXT,
        SLIDE_SHUFFLE,
        SLIDE_FULL,
        SLIDE_CLOSE,
    ] {
        let rect = test.viewer.target_rect(id).unwrap();
        assert!(rect.x >= 0.0 && rect.x + rect.w <= 360.0, "{id}: {rect:?}");
    }
}
