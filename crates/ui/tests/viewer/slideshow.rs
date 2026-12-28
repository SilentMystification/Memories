use super::*;

pub(crate) const ARRIVALS: u64 = 4101;
pub(crate) const ARRIVALS_CLOSE: u64 = 4200;
pub(crate) const ARRIVALS_ALONE: u64 = 4203;
pub(crate) const ARRIVALS_CARDS: u64 = 4210;

#[test]
fn an_import_is_shown_and_completed() {
    let Some(mut test) = Test::with_pixels() else {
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
    let Some(mut test) = Test::with_pixels() else {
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
pub(crate) const MENU_SLIDES: u64 = 1730;
pub(crate) const KEEP_SLIDES: u64 = 4102;
pub(crate) const START_SLIDES: u64 = 4103;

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
fn photos_show_one_after_the_other_by_themselves() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    assert!(test.viewer.slide().is_none() && !test.viewer.keeps_awake());
    test.input(Input::Key(Key::Slides));
    test.rest();
    let first = test.viewer.slide().unwrap();
    assert!(test.viewer.keeps_awake() && test.viewer.hides_cursor());
    // The whole photo on black, with nothing else.
    let green = test.green();
    assert_eq!([green(400, 5), green(5, 5), green(795, 595)], [0; 3]);
    assert!((0..8).any(|i| green(100 * i + 50, 300) > 20));
    // Its corner is not round, and there is no frame around it.
    let edge = (green(10, 36) - green(10, 40)).abs();
    assert!(edge < 40, "{edge}");
    assert!((green(1, 35) - green(4, 38)).abs() < 40);
    assert!(!test.there(SETTINGS) && !test.there(SLIDE_NEXT));

    // The next one comes by itself, and neither is dark meanwhile.
    let light = |t: &Test| {
        let green = t.green();
        let all = (0..40).flat_map(|x| (4..26).map(move |y| (x * 20, y * 20)));
        all.map(|(x, y)| green(x, y)).sum::<i32>() / 880
    };
    let before = light(&test);
    // In larger steps, or a slow computer draws for minutes until it is time.
    test.step = 0.2;
    test.until("the next one", |t| t.viewer.slide() != Some(first));
    test.step = 1.0 / 60.0;
    let mut darkest = before;
    for _ in 0..90 {
        test.frame();
        darkest = darkest.min(light(&test));
    }
    test.rest();
    let after = light(&test);
    assert!(
        darkest * 10 > before.min(after) * 6,
        "{before} {darkest} {after}"
    );
}

#[test]
fn a_slideshow_is_controlled_with_fingers_mouse_and_keys() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Slides));
    test.rest();
    let first = test.viewer.slide().unwrap();
    // All of them come, and then the first one again.
    let mut seen = vec![first];
    test.input(Input::Key(Key::Right));
    test.rest();
    while test.viewer.slide() != Some(first) {
        seen.extend(test.viewer.slide());
        test.input(Input::Key(Key::Right));
        test.rest();
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 9);

    for kind in [Mouse, Touch] {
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
        test.press_in_show(kind, SLIDE_PAUSE);
        let (seconds, shuffled) = test.pace();
        test.press_in_show(kind, SLIDE_SHUFFLE);
        test.press_in_show(kind, SLIDE_FASTER);
        assert_eq!(test.pace().1, !shuffled);
        assert_ne!(test.pace().0, seconds);
        assert_eq!(test.viewer.slide(), here, "it stays");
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

#[test]
fn a_window_shows_the_slides_of_its_group() {
    let Some(mut test) = Test::new() else { return };
    let add = |t: &mut Test, photo: memories_engine::PhotoId| {
        let scene = t.viewer.scene();
        let index = (0..scene.base.len()).find(|i| scene.photo_id(*i) == photo);
        let at = t.viewer.photo_position(index.unwrap());
        t.tap(Mouse, at);
        t.input(Input::Key(Key::AddToGroup));
        t.input(Input::Text("Magfest".into()));
        t.rest();
        t.input(Input::Key(Key::Enter));
        t.until("the group", |t| t.values(photo) == ["Magfest"]);
        t.rest();
        t.input(Input::Key(Key::Home));
        t.rest();
    };
    let photos = [0, 1, 2].map(|index| test.viewer.scene().photo_id(index));
    add(&mut test, photos[0]);
    add(&mut test, photos[1]);
    let usual = test.shared.preferences().criteria.clone();
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    test.shared.change_preferences(new.clone());
    let group = |t: &Test| {
        let mut labels = t.viewer.scene().labels.iter();
        labels.position(|label| label == "Magfest")
    };
    test.until("the group", |t| group(t).is_some());
    test.input(Input::Key(Key::Home));
    test.rest();
    let at = test.viewer.group_edge(group(&test).unwrap());
    test.menu(Touch, at);
    // The window must be there before its photos are.
    let entry = test.center(MENU_SLIDES);
    test.input(Input::Down(Touch, 7, entry));
    test.input(Input::Up(Touch, 7, entry));
    test.frame();
    let actions = test.viewer.take_actions();
    let [Action::OpenSlides(id, title)] = &actions[..] else {
        panic!("expected a slideshow, not {actions:?}");
    };
    assert_eq!(title, "Magfest");
    let size = SIZE.map(|side| side as f32);
    let mut window = Viewer::with_id(&test.shared, *id, size, 1.0);
    window.begin_slides();
    test.windows.push(window);
    test.until("the show", |t| t.windows[0].slide().is_some());
    let bound = test.windows[0].slides().unwrap();
    assert!(bound.is_some());
    // The window of the library goes on as before.
    assert!(test.viewer.slide().is_none());

    // What is added to the group is shown, too.
    new.criteria = usual;
    test.shared.change_preferences(new);
    test.until("by date", |t| group(t).is_none());
    test.rest();
    add(&mut test, photos[2]);
    test.until("three", |t| t.windows[0].scene().base.len() == 3);
    let mut seen = Vec::new();
    for _ in 0..3 {
        seen.extend(test.windows[0].slide());
        test.windows[0].input(&mut test.shared, Input::Key(Key::Right));
        test.rest();
    }
    seen.sort();
    let mut expected = photos.to_vec();
    expected.sort();
    assert_eq!(seen, expected);

    // It is remembered with its screen, and can be started again.
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Touch, KEEP_SLIDES);
    assert_eq!(test.viewer.take_actions(), [Action::KeepSlides]);
    let place = memories_engine::SlidesPlace {
        group: bound,
        screen: "HDMI 1 at 0, 0".into(),
    };
    test.shared.keep_slides(vec![place.clone()]);
    test.rest();
    assert_eq!(test.shared.slide_places(), [place]);
    test.tap_control(Mouse, START_SLIDES);
    assert_eq!(test.viewer.take_actions(), [Action::StartSlides]);
    let (view, title) = test.shared.open_group(bound.unwrap()).unwrap();
    assert_eq!(title, "Magfest");
    let mut window = Viewer::with_id(&test.shared, view, size, 1.0);
    window.begin_slides();
    test.windows.push(window);
    test.until("the show", |t| t.windows[1].slides() == Some(bound));
    assert!(test.shared.open_group(u32::MAX).is_none());

    // Without any photo left, it ends.
    let folder = test.shared.folders()[0].id;
    test.forget(folder);
    test.until("the end", |t| t.windows.iter().all(|w| w.slide().is_none()));
}

#[test]
fn a_video_in_a_slideshow_plays_to_its_end() {
    let Some(mut test) = Test::new() else { return };
    let [film, _] = test.add_videos();
    let film = test.viewer.scene().photo_id(film);
    let mut new = test.shared.preferences().clone();
    // Shorter than the video.
    new.slides.seconds = 2;
    test.shared.change_preferences(new);
    test.input(Input::Key(Key::Slides));
    test.rest();
    while test.viewer.slide() != Some(film) {
        test.input(Input::Key(Key::Right));
        test.frame();
    }
    test.until("it plays", |t| t.viewer.video().position > 300);
    test.input(Input::Key(Key::Space));
    test.until("it stands", |t| !t.viewer.video().playing);
    test.input(Input::Key(Key::Space));
    test.until("near its end", |t| t.viewer.video().position > 2500);
    assert_eq!(test.viewer.slide(), Some(film));
    test.until("the next one", |t| t.viewer.slide() != Some(film));
}
