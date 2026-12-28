use super::*;

/// From sorting.rs, toolbar.rs, menu.rs and panel.rs in `ui`.
pub(crate) const SORT_CLOSE: u64 = 4500;
pub(crate) const SORT_BACK: u64 = 4501;
pub(crate) const SORT_NEXT: u64 = 4502;
pub(crate) const SORT_PICK: u64 = 4503;
pub(crate) const SORT_REJECT: u64 = 4504;
pub(crate) const SORT_NUMBERS: u64 = 4505;
pub(crate) const SORT_NEW_GROUP: u64 = 4506;
pub(crate) const SORT_OTHERS: u64 = 4507;
pub(crate) const SORT_SHOW_PICKED: u64 = 4508;
pub(crate) const SORT_AGAIN: u64 = 4510;
pub(crate) const SORT_TARGETS: u64 = 4520;
pub(crate) const SORT_BUTTON: u64 = 4312;
pub(crate) const MENU_SORT: u64 = 1732;

impl Test {
    pub(crate) fn mark(&self, photo: memories_engine::PhotoId) -> memories_engine::Mark {
        let marks = &self.viewer.scene().marks;
        marks.get(&photo).copied().unwrap_or_default()
    }

    /// The photo that is sorted now.
    pub(crate) fn now(&self) -> memories_engine::PhotoId {
        self.viewer.sorting().expect("a photo to sort")
    }
}

#[test]
fn photos_are_sorted_quickly_with_keys_fingers_and_mouse() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Sort));
    test.rest();
    assert!(!test.there(SETTINGS), "nothing behind it can be reached");
    // Keys: each decision goes on at once.
    let first = test.now();
    test.input(Input::Key(Key::Flag(true)));
    let second = test.now();
    assert_ne!(first, second);
    test.input(Input::Key(Key::Down));
    let third = test.now();
    test.input(Input::Key(Key::Digit(4)));
    test.until("the marks", |t| {
        let (a, b, c) = (t.mark(first), t.mark(second), t.mark(third));
        a.picked == Some(true) && b.picked == Some(false) && c.stars == 4
    });
    test.rest();
    // Undo goes back to that photo.
    let fourth = test.now();
    test.input(Input::Key(Key::Undo));
    assert_eq!(test.now(), third);
    test.until("without stars", |t| t.mark(third).stars == 0);
    test.input(Input::Key(Key::Right));
    assert_eq!(test.now(), fourth);
    test.input(Input::Key(Key::Left));
    test.input(Input::Key(Key::Right));
    assert_eq!(test.now(), fourth);

    // Buttons, all large enough.
    for (kind, target, picked) in [(Touch, SORT_PICK, true), (Mouse, SORT_REJECT, false)] {
        for id in [
            SORT_CLOSE,
            SORT_BACK,
            SORT_NEXT,
            SORT_PICK,
            SORT_REJECT,
            SORT_NUMBERS,
        ] {
            let rect = test.viewer.target_rect(id).unwrap();
            assert!(rect.w >= 47.9 && rect.h >= 47.9, "{id}: {rect:?}");
        }
        let photo = test.now();
        test.tap_control(kind, target);
        assert_ne!(test.now(), photo);
        test.until("the mark", |t| t.mark(photo).picked == Some(picked));
        let photo = test.now();
        test.tap_control(kind, SORT_NEXT);
        assert_ne!(test.now(), photo);
        test.tap_control(kind, SORT_BACK);
        assert_eq!(test.now(), photo);
    }
    // Swipes: up picks, and sideways only goes on.
    let photo = test.now();
    let swipe = |test: &mut Test, to: Point| {
        test.input(Input::Down(Touch, 7, [400.0, 300.0]));
        test.frame();
        for i in 1..=4 {
            let at = [0, 1].map(|n| 400.0 - 100.0 * n as f32 + to[n] * i as f32 / 4.0);
            test.input(Input::Move(Touch, 7, at));
            test.frame();
        }
        let end = [400.0 + to[0], 300.0 + to[1]];
        test.input(Input::Up(Touch, 7, end));
        test.frame();
        test.now += 0.5;
        test.rest();
    };
    swipe(&mut test, [-200.0, 0.0]);
    assert_ne!(test.now(), photo);
    swipe(&mut test, [200.0, 0.0]);
    assert_eq!(test.now(), photo);
    swipe(&mut test, [0.0, -150.0]);
    assert_ne!(test.now(), photo);
    test.until("the mark", |t| t.mark(photo).picked == Some(true));

    // Closer, where dragging moves the photo and decides nothing.
    let photo = test.now();
    test.double_tap(Mouse, [400.0, 300.0]);
    swipe(&mut test, [0.0, -150.0]);
    assert_eq!(test.now(), photo);
    test.input(Input::Key(Key::Escape));
    assert_eq!(test.now(), photo, "only back to all of it");

    // To the end, where it says what there is, and through the rest.
    while test.viewer.sorting().is_some() {
        test.input(Input::Key(Key::Right));
    }
    test.rest();
    test.tap_control(Touch, SORT_SHOW_PICKED);
    let actions = test.viewer.take_actions();
    let [Action::OpenTab(_, title)] = &actions[..] else {
        panic!("expected a tab, not {actions:?}");
    };
    assert_eq!(title, "Picked");
    test.tap_control(Mouse, SORT_OTHERS);
    let mut open = 0;
    while let Some(photo) = test.viewer.sorting() {
        assert_eq!(test.mark(photo).picked, None);
        test.input(Input::Key(Key::Flag(false)));
        open += 1;
    }
    assert_eq!(open, 9 - 5);
    test.until("all decided", |t| {
        let marks = t.viewer.scene().marks.values();
        marks.filter(|mark| mark.picked.is_some()).count() == 9
    });
    test.rest();
    test.tap_control(Touch, SORT_AGAIN);
    assert_eq!(test.now(), first);
    test.tap_control(Touch, SORT_CLOSE);
    assert!(test.viewer.sorting().is_none() && test.there(SETTINGS));
}

#[test]
fn photos_are_sorted_into_groups_by_number() {
    let Some(mut test) = Test::new() else { return };
    test.viewer.resize([1000.0, 600.0], 1.0);
    test.rest();
    test.tap_control(Mouse, SORT_BUTTON);
    test.tap_control(Touch, SORT_NUMBERS);
    // The first group has no number yet, so it is asked for.
    let first = test.now();
    test.tap_control(Touch, SORT_NEW_GROUP);
    assert!(test.viewer.wants_text());
    test.input(Input::Text("Magfest".into()));
    test.input(Input::Key(Key::Enter));
    let second = test.now();
    assert_ne!(first, second);
    test.input(Input::Key(Key::AddToGroup));
    test.input(Input::Text("Anime Boston".into()));
    test.input(Input::Key(Key::Enter));
    let third = test.now();
    test.rest();
    // From then on, a number is enough.
    test.input(Input::Key(Key::Digit(2)));
    let fourth = test.now();
    test.tap_control(Mouse, SORT_TARGETS);
    assert_ne!(test.now(), fourth);
    test.input(Input::Key(Key::Digit(7)));
    test.until("the groups", |t| {
        let all = [first, second, third, fourth].map(|photo| t.values(photo).join(" "));
        all == ["Magfest", "Anime Boston", "Anime Boston", "Magfest"]
    });
    let scene = test.viewer.scene();
    assert!(
        scene.marks.is_empty(),
        "no stars, and no number without a group"
    );
    test.input(Input::Key(Key::Sort));
    test.rest();

    // A group has it in its menu, and shows only its own photos.
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    test.shared.change_preferences(new);
    let group = |t: &Test| {
        let mut labels = t.viewer.scene().labels.iter();
        labels.position(|label| label == "Magfest")
    };
    test.until("the group", |t| group(t).is_some());
    test.input(Input::Key(Key::Home));
    test.rest();
    let at = test.viewer.group_edge(group(&test).unwrap());
    test.menu(Touch, at);
    test.tap_control(Touch, MENU_SORT);
    let mut seen = Vec::new();
    while let Some(photo) = test.viewer.sorting() {
        seen.push(photo);
        test.input(Input::Key(Key::Right));
    }
    seen.sort();
    let mut expected = [first, fourth];
    expected.sort();
    assert_eq!(seen, expected);
}

#[test]
fn names_can_have_any_characters() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let name = "Magfest 🎉 マグ שלום";
    test.tap(Mouse, test.viewer.photo_position(0));
    test.input(Input::Key(Key::AddToGroup));
    test.input(Input::Text(name.into()));
    // A picture of several characters goes with one press.
    test.input(Input::Text("👩‍🚀".into()));
    test.input(Input::Key(Key::Backspace));
    test.rest();
    // The emoji has colors, and the letters around it do not.
    let pixels = test.bytes();
    let vivid = |p: &&[u8]| p[0] > 200 && p[1] > 120 && p[2] < 90;
    let colored = pixels.chunks(4).filter(vivid).count();
    if test.has_emoji() {
        assert!(colored > 15, "{colored}");
    }
    test.input(Input::Key(Key::Enter));
    let photo = test.viewer.scene().photo_id(0);
    test.until("the group", |t| t.values(photo) == [name]);
}

#[test]
fn a_camera_is_offered_and_the_answer_is_remembered() {
    // From notices.rs and panel.rs in `ui`.
    const ONCE: u64 = 1 << 33;
    const ALWAYS: u64 = 1 << 34;
    const IGNORE: u64 = 1 << 35;
    const ASK: u64 = 4106;
    const KNOWN: u64 = 1 << 25;
    let Some(mut test) = Test::new() else { return };
    let library = test.photos.parent().unwrap().join("library");
    let mut new = test.shared.preferences().clone();
    new.library = Some(library.clone());
    test.shared.change_preferences(new);
    // The last of the choices leaves the folders as they are.
    const SAME: u64 = 4113;
    test.tap_control(Touch, SETTINGS);
    test.rest();
    test.tap_control(Mouse, 82);
    test.tap_control(Touch, SAME - 1);
    test.tap_control(Mouse, SAME);
    test.input(Input::Key(Key::Escape));
    test.rest();
    let same = memories_engine::ImportFolders::Same;
    assert_eq!(test.shared.preferences().folders, same);
    let card = test.photos.parent().unwrap().join("card/DCIM");
    let camera = |id: &str| memories_engine::Camera {
        id: id.into(),
        name: format!("Card {id}"),
        folders: vec![card.clone()],
    };
    std::fs::create_dir_all(&card).unwrap();
    let file = jpeg(&JpegSpec {
        width: 900,
        height: 600,
        seed: 77,
        ..Default::default()
    });
    std::fs::write(card.join("DSC1.jpg"), file).unwrap();
    let rules = |t: &Test| -> Vec<(String, bool)> {
        let rules = t.shared.preferences().cameras.iter();
        rules.map(|rule| (rule.id.clone(), rule.always)).collect()
    };
    for (kind, id, answer) in [
        (Touch, "a", IGNORE),
        (Mouse, "b", ALWAYS),
        (Touch, "c", ONCE),
    ] {
        test.shared.offer_camera(camera(id), 1);
        for _ in 0..600 {
            test.frame();
        }
        let title = format!("1 new photo on “Card {id}”");
        assert!(
            test.titles().contains(&title.as_str()),
            "it waits for an answer"
        );
        for button in [ONCE, ALWAYS, IGNORE] {
            let card = test.card();
            let rect = test.viewer.target_rect(card + button).unwrap_or_else(|| {
                let all: Vec<u64> = test.viewer.targets().iter().map(|t| t.0).collect();
                panic!(
                    "{card} + {button} in {all:?}, {:?}",
                    test.shared.notices().collect::<Vec<_>>()
                )
            });
            assert!(rect.w >= 47.9 && rect.h >= 47.9, "{rect:?}");
        }
        let at = test.center(test.card() + answer);
        test.input(Input::Down(kind, 7, at));
        test.frame();
        test.input(Input::Up(kind, 7, at));
        test.frame();
        if answer != IGNORE {
            // The second time, everything is there already.
            test.until("the copy", |t| t.viewer.scene().base.len() == 10);
        }
        test.until("the answer", |t| {
            t.shared.progress().is_idle() && !t.titles().contains(&title.as_str())
        });
        // A notice stays while the mouse is on it.
        test.input(Input::Move(Mouse, 7, [300.0, 500.0]));
        test.quiet();
    }
    assert!(library.join("DCIM/DSC1.jpg").exists() && card.join("DSC1.jpg").exists());
    assert_eq!(rules(&test), [("a".into(), false), ("b".into(), true)]);
    // One that is taken away needs no answer.
    test.shared.offer_camera(camera("d"), 5);
    test.rest();
    test.shared.camera_gone("d");
    test.shared.dismiss_notices();
    test.rest();

    // In the settings, a device can be forgotten, and the question switched off.
    test.tap_control(Touch, SETTINGS);
    test.tap_control(Mouse, KNOWN);
    assert_eq!(rules(&test), [("b".into(), true)]);
    test.tap_control(Touch, ASK);
    assert!(!test.shared.preferences().ask_cameras);
}
