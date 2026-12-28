use super::*;

pub(crate) const ASSIGN_PHOTO: u64 = 916;
pub(crate) const ASSIGN_GROUP: u64 = 917;
pub(crate) const RENAME: u64 = 918;
pub(crate) const DELETE: u64 = 919;
pub(crate) const UNASSIGN: u64 = 920;
pub(crate) const STARS: u64 = 930;
pub(crate) const COLORS: u64 = 940;
pub(crate) const PICKER_ROWS: u64 = 3010;
pub(crate) const PICKER_FIELD: u64 = 3001;
pub(crate) const PICKER_KEYS: u64 = 3100;
/// Groups made by the user, in "Group photos by".
pub(crate) const GROUP_BY_GROUP: u64 = 100 + fields::GROUP as u64;

impl Test {
    /// Until no card can cover a photo any more.
    pub(crate) fn quiet(&mut self) {
        let step = std::mem::replace(&mut self.step, 0.2);
        self.shared.dismiss_notices();
        self.rest();
        self.step = step;
    }

    /// How a menu is opened with a finger or a mouse.
    pub(crate) fn menu(&mut self, kind: PointerKind, at: Point) {
        match kind {
            Mouse => self.input(Input::Secondary(at)),
            Touch => {
                self.input(Input::Down(Touch, 7, at));
                self.now += 0.6;
                self.frame();
                self.input(Input::Up(Touch, 7, at));
            }
        }
        self.rest();
    }

    /// Names and sizes of the groups directly inside everything.
    pub(crate) fn groups(&self) -> Vec<(String, u32)> {
        let scene = self.viewer.scene();
        let groups = scene.layout.groups.iter().zip(&scene.labels);
        let groups = groups.filter(|(group, _)| group.depth == 1);
        groups.map(|(g, label)| (label.clone(), g.count)).collect()
    }

    pub(crate) fn values(&self, photo: memories_engine::PhotoId) -> Vec<String> {
        let scene = self.viewer.scene();
        let index = (0..scene.base.len()).find(|&i| scene.photo_id(i) == photo);
        let values = scene.values(index.unwrap());
        values.iter().map(|value| value.name.clone()).collect()
    }
}

#[test]
fn photos_are_put_into_groups_and_grouped_by_them() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(2);
    let at = test.viewer.photo_position(2);

    // With mouse and keyboard.
    test.menu(Mouse, at);
    test.tap_control(Mouse, ASSIGN_PHOTO);
    assert!(test.viewer.wants_text());
    test.input(Input::Text("Romf".into()));
    test.input(Input::Key(Key::Backspace));
    test.input(Input::Text("e".into()));
    test.input(Input::Key(Key::Enter));
    test.until("the group", |t| t.values(photo) == ["Rome"]);
    assert!(!test.viewer.wants_text());
    assert_eq!(test.titles(), ["Photo added to Rome"]);

    // With fingers only, on the keys of the window.
    let other = test.viewer.scene().photo_id(5);
    test.menu(Touch, test.viewer.photo_position(5));
    test.tap_control(Touch, ASSIGN_PHOTO);
    // Letters have come from a keyboard, so the keys wait to be asked for.
    assert!(!test.there(PICKER_KEYS));
    test.tap_control(Touch, PICKER_FIELD);
    for key in ["o", "s", "l", "o"] {
        let n = key.as_bytes()[0] - b'a';
        test.tap_control(Touch, PICKER_KEYS + n as u64);
    }
    test.tap_control(Touch, PICKER_ROWS);
    test.until("the group", |t| t.values(other) == ["Oslo"]);
    // The first letters are enough for one that exists.
    test.menu(Touch, test.viewer.photo_position(5));
    test.tap_control(Touch, ASSIGN_PHOTO);
    test.tap_control(Touch, PICKER_FIELD);
    test.tap_control(Touch, PICKER_KEYS + 17);
    test.tap_control(Touch, PICKER_ROWS);
    test.until("both", |t| t.values(other) == ["Rome", "Oslo"]);

    // Grouped by them, one photo is in both.
    test.step = 0.2;
    test.shared.dismiss_notices();
    test.rest();
    test.step = 1.0 / 60.0;
    test.tap_control(Touch, SEARCH);
    for criterion in [10 + 2, 10 + 4, GROUP_BY_GROUP] {
        // Year and day are on at first.
        test.tap_control(Touch, criterion);
    }
    test.tap_control(Touch, CLOSE_FINDER);
    let expected = |list: &[(&str, u32)]| -> Vec<(String, u32)> {
        list.iter()
            .map(|(name, n)| (name.to_string(), *n))
            .collect()
    };
    let groups = expected(&[("Oslo", 1), ("Rome", 2), ("No group", 7)]);
    test.until("the groups", |t| t.groups() == groups);
    assert_eq!(test.viewer.scene().base.len(), 10);
    test.rest();

    // A group can be put into another one, like any other group.
    let rome = |t: &Test, inside: memories_engine::PhotoId| {
        let scene = t.viewer.scene();
        let place = (0..scene.base.len()).find(|&i| {
            let group = scene.base[i].group as usize;
            scene.photo_id(i) == inside && scene.labels[group] == "Rome"
        });
        t.viewer.photo_position(place.unwrap())
    };
    test.menu(Mouse, rome(&test, photo));
    test.tap_control(Mouse, ASSIGN_GROUP);
    test.input(Input::Text("Trips".into()));
    test.input(Input::Key(Key::Enter));
    let groups = expected(&[("Oslo", 1), ("Rome", 2), ("Trips", 2), ("No group", 7)]);
    test.until("the groups", |t| t.groups() == groups);
    test.rest();

    // Renaming, removing one photo, and deleting after a question.
    test.menu(Mouse, rome(&test, photo));
    test.tap_control(Mouse, RENAME);
    test.input(Input::Text(" 2024".into()));
    test.input(Input::Key(Key::Enter));
    test.until("the name", |t| t.values(photo) == ["Rome 2024", "Trips"]);
    test.rest();
    let place = |t: &Test, label: &str| {
        let scene = t.viewer.scene();
        let index = (0..scene.base.len())
            .find(|&i| scene.labels[scene.base[i].group as usize] == label)
            .unwrap();
        t.viewer.photo_position(index)
    };
    test.quiet();
    test.rest();
    test.menu(Touch, place(&test, "Oslo"));
    test.tap_control(Touch, UNASSIGN);
    test.until("without Oslo", |t| {
        t.groups().iter().all(|(name, _)| name != "Oslo")
    });
    test.rest();
    test.quiet();
    test.rest();
    test.menu(Touch, place(&test, "Trips"));
    test.tap_control(Touch, DELETE);
    assert_eq!(test.groups().len(), 3, "only asked so far");
    test.tap_control(Touch, ROWS + 1);
    let groups = expected(&[("Rome 2024", 2), ("No group", 7)]);
    test.until("the groups", |t| t.groups() == groups);
}

#[test]
fn photos_get_stars_and_colors() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(2);
    let mark = move |t: &Test| {
        let mark = t.viewer.scene().marks.get(&photo).copied();
        mark.map(|mark| (mark.stars, mark.color))
    };
    // It drifts, so where it is has to be asked each time.
    let menu = |t: &mut Test, kind| t.menu(kind, t.viewer.photo_position(2));
    for kind in [Touch, Mouse] {
        menu(&mut test, kind);
        test.tap_control(kind, STARS + 3);
        test.until("stars", |t| mark(t) == Some((4, None)));
        menu(&mut test, kind);
        test.tap_control(kind, COLORS + 2);
        test.until("a color", |t| mark(t) == Some((4, Some(2))));
        // The same again takes it away.
        menu(&mut test, kind);
        test.tap_control(kind, STARS + 3);
        test.until("no stars", |t| mark(t) == Some((0, Some(2))));
        menu(&mut test, kind);
        test.tap_control(kind, COLORS + 2);
        test.until("nothing", |t| mark(t).is_none());
    }
    // The keys of Lightroom, for the open photo.
    test.input(Input::Key(Key::Digit(3)));
    test.input(Input::Key(Key::Enter));
    let open = test.viewer.focused().unwrap();
    let photo = test.viewer.scene().photo_id(open);
    let mark = move |t: &Test| {
        let mark = t.viewer.scene().marks.get(&photo).copied();
        mark.map(|mark| (mark.stars, mark.color))
    };
    assert!(test.viewer.scene().marks.is_empty(), "no photo was open");
    test.input(Input::Key(Key::Digit(5)));
    test.input(Input::Key(Key::Digit(7)));
    test.until("both", |t| mark(t) == Some((5, Some(1))));
    test.input(Input::Key(Key::Digit(0)));
    test.until("only the color", |t| mark(t) == Some((0, Some(1))));
    assert_eq!(test.viewer.focused(), Some(open));
}

pub(crate) const LOCATION: u64 = 15;
pub(crate) const TAG_GROUP: u64 = 951;
pub(crate) const KEYWORDS: u64 = 960;
pub(crate) const GROUP_KEYWORDS: u64 = 970;

#[test]
fn a_slider_sets_how_fine_locations_are() {
    let Some(mut test) = Test::new() else { return };
    let slider = LOCATION + 1;
    let level = |t: &Test| {
        let criteria = &t.shared.preferences().criteria;
        criteria.iter().find_map(|criterion| match criterion {
            Criterion::Location(level) => Some(*level),
            _ => None,
        })
    };
    for kind in [Touch, Mouse] {
        test.tap_control(kind, SEARCH);
        assert!(test.viewer.target_rect(slider).is_none());
        test.tap_control(kind, LOCATION);
        assert_eq!(level(&test), Some(Level::Town));
        test.until("one group", |t| t.viewer.scene().criteria.len() == 3);
        let unknown = "Unknown place".to_owned();
        assert!(test.viewer.scene().labels.contains(&unknown));
        for (share, expected) in [(0.99, Level::Continent), (0.01, Level::Neighborhood)] {
            test.reveal(slider);
            let rect = test.viewer.target_rect(slider).unwrap();
            assert!(rect.h >= 48.0 && rect.w >= 100.0);
            test.tap(kind, [rect.x + rect.w * share, rect.y + rect.h / 2.0]);
            assert_eq!(level(&test), Some(expected), "{kind:?}");
        }
        // The other criteria are still there, and the same button turns it off.
        assert_eq!(test.shared.preferences().criteria.len(), 3);
        test.tap_control(kind, LOCATION);
        assert_eq!(level(&test), None);
        test.tap_control(kind, CLOSE_FINDER);
    }
}

#[test]
fn photos_and_groups_get_keywords() {
    let Some(mut test) = Test::new() else { return };
    let names = |values: Vec<&memories_engine::Value>| -> Vec<String> {
        values.iter().map(|value| value.name.clone()).collect()
    };
    let words = move |t: &Test, i: usize| names(t.viewer.scene().keywords(i));
    let write = |t: &mut Test, text: &str| {
        t.input(Input::Text(text.into()));
        t.input(Input::Key(Key::Enter));
    };
    // Several, one after the other. The same one again is taken away.
    let at = test.viewer.photo_position(2);
    test.menu(Touch, at);
    test.edit_line(Touch, KEYWORDS_LINE);
    write(&mut test, "Beach: north");
    test.until("the first", |t| words(t, 2) == ["Beach: north"]);
    write(&mut test, "Sun");
    test.until("the second", |t| words(t, 2).len() == 2);
    write(&mut test, "sun");
    test.until("one less", |t| words(t, 2) == ["Beach: north"]);
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert_eq!(test.viewer.metadata_lines()[5], "Beach: north");
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(!test.viewer.wants_text());

    // The group around the photos, so that all of them have it.
    let at = test.viewer.photo_position(2);
    test.menu(Mouse, at);
    test.tap_control(Mouse, TAG_GROUP);
    write(&mut test, "Holiday");
    test.until("all", |t| {
        (0..9).all(|i| words(t, i).contains(&"Holiday".into()))
    });
    test.input(Input::Key(Key::Escape));
    test.rest();

    // Tapping one shows all that have it, in a tab.
    for (kind, id, count) in [(Touch, KEYWORDS, 1), (Mouse, GROUP_KEYWORDS, 9)] {
        let at = test.viewer.photo_position(2);
        test.menu(kind, at);
        // The tab has to be there before the engine answers.
        let button = test.center(id);
        test.input(Input::Down(kind, 7, button));
        test.input(Input::Up(kind, 7, button));
        test.frame();
        let actions = test.viewer.take_actions();
        let [Action::OpenTab(view, title)] = &actions[..] else {
            panic!("{actions:?}");
        };
        assert_eq!(title, ["Beach: north", "Holiday"][(count == 9) as usize]);
        let tab = Viewer::with_id(&test.shared, *view, SIZE.map(|v| v as f32), 1.0);
        test.windows.push(tab);
        test.until("the tab", |t| {
            t.windows.last().unwrap().scene().base.len() == count
        });
    }
    // The key for the selected photo.
    let at = test.viewer.photo_position(4);
    test.tap(Mouse, at);
    test.input(Input::Key(Key::Keywords));
    assert!(test.viewer.wants_text());
}

pub(crate) const SEARCH: u64 = 1100;
pub(crate) const SELECT: u64 = 1101;
pub(crate) const CHOSEN: u64 = 1102;
pub(crate) const LEAVE_SEARCH: u64 = 1103;
pub(crate) const CLOSE_FINDER: u64 = 1155;
pub(crate) const PICK: u64 = 952;
pub(crate) const REJECT: u64 = 953;
pub(crate) const ROWS: u64 = 3010;

impl Test {
    pub(crate) fn shown(&self) -> usize {
        self.viewer.scene().base.len()
    }

    /// Moves the keyboard focus on until a control has it.
    pub(crate) fn tab_to(&mut self, id: u64) {
        for _ in 0..30 {
            self.input(Input::Key(Key::Tab(false)));
            self.frame();
            if self.viewer.focused_control() == Some(id) {
                return;
            }
        }
        panic!("Tab does not reach {id}");
    }

    pub(crate) fn write(&mut self, text: &str) {
        self.input(Input::Text(text.into()));
    }
}

#[test]
fn own_groups_are_renamed_with_a_key() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(2);
    test.input(Input::Move(Mouse, 7, at));
    test.input(Input::Key(Key::Rename));
    assert!(!test.viewer.wants_text(), "a day keeps its name");
    assert!(test.viewer.message().unwrap().contains("Only groups"));

    let photo = test.viewer.scene().photo_id(2);
    test.tap(Mouse, at);
    test.input(Input::Key(Key::AddToGroup));
    test.write("Rome");
    test.input(Input::Key(Key::Enter));
    test.quiet();
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP), Criterion::Year];
    test.shared.change_preferences(new);
    test.until("the group", |t| t.groups().len() == 2);
    test.input(Input::Key(Key::Home));
    test.rest();
    // The year is under the mouse, and the group is the one around it.
    let place = |t: &Test| {
        let scene = t.viewer.scene();
        let index = (0..9).find(|&i| scene.photo_id(i) == photo).unwrap();
        t.viewer.photo_position(index)
    };
    let rename = |test: &mut Test, name: &str| {
        for _ in 0..80 {
            test.input(Input::Key(Key::Backspace));
        }
        test.write(name);
        test.input(Input::Key(Key::Enter));
        let name = name.to_owned();
        test.until("the name", |t| {
            t.groups().iter().any(|group| group.0 == name)
        });
        test.rest();
    };
    test.input(Input::Move(Mouse, 7, place(&test)));
    test.input(Input::Key(Key::Rename));
    assert!(test.viewer.wants_text());
    rename(&mut test, "Roma");
    // Without a mouse, by the photo that is selected.
    let at = place(&test);
    test.tap(Touch, at);
    test.input(Input::Key(Key::Rename));
    assert!(test.viewer.wants_text());
    rename(&mut test, "Italy");
}

/// Two groups never become one without a question, with fingers, mouse and keys.
#[test]
fn merging_groups_asks_first() {
    let Some(mut test) = Test::new() else { return };
    let names = |t: &Test| -> Vec<(String, usize)> {
        let known = &t.viewer.scene().snapshot.fields;
        let values = known.values_of(fields::GROUP).into_iter();
        values.map(|v| (v.name.clone(), v.photos.len())).collect()
    };
    let pair = |a: usize, b: usize| [("Italy".to_owned(), a), ("Rome".to_owned(), b)];
    for (i, name) in [(2, "Rome"), (5, "Italy")] {
        test.tap(Mouse, test.viewer.photo_position(i));
        test.input(Input::Key(Key::AddToGroup));
        test.write(name);
        test.input(Input::Key(Key::Enter));
        test.until("the group", |t| {
            names(t).iter().any(|known| known.0 == name)
        });
    }
    test.quiet();
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    test.shared.change_preferences(new);
    test.until("the grouping", |t| t.groups().len() == 3);
    test.input(Input::Key(Key::Home));
    test.rest();
    let rename = |test: &mut Test| {
        let scene = test.viewer.scene();
        let index = (0..9).find(|&i| {
            let group = scene.base[i].group as usize;
            scene.labels[group] == "Rome"
        });
        test.tap(Mouse, test.viewer.photo_position(index.unwrap()));
        test.input(Input::Key(Key::Rename));
        for _ in 0..10 {
            test.input(Input::Key(Key::Backspace));
        }
        test.write(" italy");
        test.input(Input::Key(Key::Enter));
        test.rest();
        assert!(test.viewer.has_question(), "there is a question");
        assert_eq!(names(test), pair(1, 1), "nothing has happened yet");
    };
    // Enter keeps both, as do Escape and the first button.
    for no in 0..3 {
        rename(&mut test);
        match no {
            0 => test.input(Input::Key(Key::Enter)),
            1 => test.input(Input::Key(Key::Escape)),
            _ => test.tap_control(Touch, ROWS),
        }
        for _ in 0..30 {
            test.frame();
        }
        test.rest();
        assert!(!test.viewer.wants_text());
        assert_eq!(names(&test), pair(1, 1));
    }
    rename(&mut test);
    test.tap_control(Touch, ROWS + 1);
    test.until("one group", |t| names(t) == [("Italy".to_owned(), 2)]);

    // The same for a search that is saved under the name of a group.
    let things = |t: &Test| {
        let known = &t.viewer.scene().snapshot.fields;
        known
            .with_name(fields::GROUP, "Italy")
            .unwrap()
            .things
            .len()
    };
    for (row, expected) in [(0, 0), (1, 1)] {
        test.input(Input::Key(Key::Search));
        test.write("mp<1");
        test.until("the search", |t| t.viewer.scene().search == "mp<1");
        test.rest();
        test.tap_control(Mouse, ROWS + 1);
        test.write("Italy");
        test.input(Input::Key(Key::Enter));
        test.rest();
        assert_eq!(things(&test), 0);
        test.tap_control(Mouse, ROWS + row);
        test.until("the answer", |t| things(t) == expected);
        test.shared
            .change_preferences(test.shared.preferences().clone());
        test.tap_control(Mouse, LEAVE_SEARCH);
        test.until("all", |t| t.viewer.scene().search.is_empty());
        test.quiet();
    }
}

pub(crate) const UNDO: u64 = 44;
pub(crate) const REDO: u64 = 45;

#[test]
fn actions_are_undone_with_keys_fingers_and_mouse() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(2);
    let stars = move |t: &Test| {
        t.viewer
            .scene()
            .marks
            .get(&photo)
            .map_or(0, |mark| mark.stars)
    };
    test.tap(Mouse, test.viewer.photo_position(2));
    test.input(Input::Key(Key::Digit(3)));
    test.until("three", |t| stars(t) == 3);
    test.input(Input::Key(Key::Digit(5)));
    test.until("five", |t| stars(t) == 5);
    test.input(Input::Key(Key::Undo));
    test.until("three again", |t| stars(t) == 3);
    test.until("the news", |t| {
        t.titles().contains(&"Undone: ★★★★★ for one photo")
    });
    test.input(Input::Key(Key::Redo));
    test.until("five again", |t| stars(t) == 5);
    test.quiet();
    // The buttons, which also undo what is set beside them.
    for kind in [Touch, Mouse] {
        test.input(Input::Key(Key::Settings));
        test.rest();
        test.tap_control(kind, THEME_PAPER);
        assert_eq!(test.shared.preferences().theme, "Paper");
        test.until("something to undo", |t| {
            t.viewer.target_rect(UNDO).is_some()
        });
        test.rest();
        test.tap_control(kind, UNDO);
        test.until("the theme", |t| t.shared.preferences().theme != "Paper");
        test.rest();
        test.tap_control(kind, UNDO);
        test.until("the stars", |t| stars(t) == 3);
        test.rest();
        test.tap_control(kind, REDO);
        test.until("the stars again", |t| stars(t) == 5);
        test.input(Input::Key(Key::Settings));
        test.rest();
    }
    // While a name is typed, the keys belong to that.
    test.input(Input::Key(Key::Search));
    test.input(Input::Key(Key::Undo));
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert_eq!(stars(&test), 5);
}

#[test]
fn changing_very_many_photos_asks_first() {
    let Some(mut test) = Test::new() else { return };
    for i in 9..200 {
        let file = jpeg(&JpegSpec {
            // Of other shapes, or they would be taken for copies of each other.
            width: 40 + (i % 14) as u16 * 12,
            height: 40 + (i / 14) as u16 * 12,
            seed: i,
            ..Default::default()
        });
        std::fs::write(test.photos.join(format!("{i}.jpg")), file).unwrap();
    }
    test.input(Input::Key(Key::Rescan));
    test.until("the photos", |t| {
        t.shown() > 150 && t.shared.progress().thumbs_left == 0
    });
    test.quiet();
    test.input(Input::Key(Key::Home));
    test.rest();
    // Around everything, in the part of the window without buttons.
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
    // Those that look alike have become one meanwhile.
    assert_eq!(test.viewer.chosen().len(), test.shown());
    assert!(test.shown() > 100, "{}", test.shown());
    let marked = |t: &Test| t.viewer.scene().marks.len();
    // Enter alone changes nothing.
    test.input(Input::Key(Key::Digit(4)));
    assert!(test.viewer.has_question());
    test.input(Input::Key(Key::Enter));
    (0..20).for_each(|_| {
        test.frame();
    });
    test.rest();
    assert_eq!(marked(&test), 0);
    test.input(Input::Key(Key::Digit(4)));
    test.rest();
    test.tap_control(Touch, ROWS + 1);
    test.until("all of them", |t| marked(t) > 100);
    test.input(Input::Key(Key::Undo));
    test.until("none", |t| marked(t) == 0);
}

pub(crate) const SKIP_SESSION: u64 = 3005;
pub(crate) const SKIP_EVER: u64 = 3006;
pub(crate) const PROMPTS: u64 = 60;

#[test]
fn questions_can_be_switched_off_and_on() {
    let Some(mut test) = Test::new() else { return };
    let count = |t: &Test| {
        let known = &t.viewer.scene().snapshot.fields;
        known.values_of(fields::GROUP).len()
    };
    let group = |test: &mut Test| {
        test.tap(Mouse, test.viewer.photo_position(2));
        test.input(Input::Key(Key::AddToGroup));
        test.write("Rome");
        test.input(Input::Key(Key::Enter));
        test.until("the group", |t| count(t) == 1);
        test.quiet();
        test.input(Input::Key(Key::Home));
        test.rest();
    };
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    test.shared.change_preferences(new);
    test.until("the grouping", |t| t.viewer.scene().criteria.len() == 1);
    let delete = |test: &mut Test| {
        let scene = test.viewer.scene();
        let index = (0..9).find(|&i| scene.labels[scene.base[i].group as usize] == "Rome");
        test.menu(Touch, test.viewer.photo_position(index.unwrap()));
        test.tap_control(Touch, DELETE);
    };
    // The fourth in the list. Not asked, then asked again after the switch was used.
    let switch = PROMPTS + 3;
    for (kind, skip) in [(Touch, SKIP_SESSION), (Mouse, SKIP_EVER)] {
        group(&mut test);
        delete(&mut test);
        assert!(test.viewer.has_question(), "a question");
        // With "Keep", what is ticked does not count.
        test.tap_control(kind, skip);
        test.tap_control(kind, ROWS);
        assert_eq!(count(&test), 1);
        delete(&mut test);
        assert!(test.viewer.has_question(), "still a question");
        // Only one of the boxes at a time, and the second tap takes it away.
        test.tap_control(kind, SKIP_EVER);
        test.tap_control(kind, SKIP_EVER);
        test.tap_control(kind, skip);
        test.tap_control(kind, ROWS + 1);
        test.until("no group", |t| count(t) == 0);
        let saved = &test.shared.preferences().skipped;
        assert_eq!(saved.len(), (skip == SKIP_EVER) as usize, "{saved:?}");

        group(&mut test);
        delete(&mut test);
        assert!(!test.viewer.has_question(), "at once");
        test.until("no group", |t| count(t) == 0);

        test.tap_control(kind, SETTINGS);
        test.tap_control(kind, switch);
        test.tap_control(kind, CLOSE);
        assert!(test.shared.preferences().skipped.is_empty());
        group(&mut test);
        delete(&mut test);
        assert!(test.viewer.has_question(), "asked again");
        test.tap_control(kind, ROWS + 1);
        test.until("no group", |t| count(t) == 0);
    }
    // Off from the list alone.
    test.tap_control(Touch, SETTINGS);
    test.tap_control(Touch, switch);
    assert_eq!(test.shared.preferences().skipped, ["delete_group"]);
}

pub(crate) const PLACE_IN_SETTINGS: u64 = 46;
pub(crate) const FIND_LIBRARY: u64 = 5001;
pub(crate) const TRY_AGAIN: u64 = 1121;
pub(crate) const NEW_LIBRARY: u64 = 1122;

#[test]
fn a_missing_library_is_asked_for() {
    let Some(mut test) = Test::new() else { return };
    // Where the user cannot change it, nothing says so.
    test.tap_control(Touch, SETTINGS);
    assert!(test.viewer.target_rect(PLACE_IN_SETTINGS).is_none());
    test.shared.set_place("/disk/Memories".into());
    test.rest();
    test.tap_control(Touch, PLACE_IN_SETTINGS);
    assert_eq!(test.viewer.take_actions(), [Action::PickPlace]);
    test.tap_control(Touch, CLOSE);

    let missing = Absence::Missing("/disk/Memories".into());
    test.shared.set_absence(Some(missing));
    for kind in [Touch, Mouse] {
        for (id, action) in [
            (FIND_LIBRARY, Action::PickPlace),
            (TRY_AGAIN, Action::FindPlace),
            (NEW_LIBRARY, Action::NewPlace),
        ] {
            test.frame();
            test.tap_control(kind, id);
            assert_eq!(test.viewer.take_actions(), [action]);
        }
    }
    // Nothing else can be reached, also with keys, in any window.
    for size in [[800.0, 600.0], [360.0, 640.0], [320.0, 320.0]] {
        test.viewer.resize(size, 1.0);
        for key in [Key::Settings, Key::Search, Key::Help, Key::Enter] {
            test.input(Input::Key(key));
        }
        test.rest();
        assert_eq!(test.viewer.targets().len(), 3, "{size:?}");
        for (id, rect) in test.viewer.targets() {
            let inside = rect.x >= 0.0 && rect.y >= 0.0;
            let inside = inside && rect.x + rect.w <= size[0] && rect.y + rect.h <= size[1];
            assert!(inside && rect.h >= 48.0, "{id} at {rect:?} in {size:?}");
        }
    }
    let copying = Absence::Copying("/other".into(), 0.5);
    test.shared.set_absence(Some(copying));
    test.rest();
    assert!(test.viewer.targets().is_empty());
    test.shared.set_absence(None);
    test.rest();
    assert!(test.viewer.target_rect(SETTINGS).is_some());
}

pub(crate) const HELP: u64 = 1110;
pub(crate) const HELP_CLOSE: u64 = 1111;

#[test]
fn a_panel_lists_all_shortcuts() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let gone = |t: &Test| t.viewer.target_rect(HELP_CLOSE).is_none();
    for kind in [None, Some(Touch), Some(Mouse)] {
        assert!(gone(&test));
        match kind {
            None => test.input(Input::Key(Key::Help)),
            Some(kind) => test.tap_control(kind, HELP),
        }
        test.rest();
        let close = test.viewer.target_rect(HELP_CLOSE).unwrap();
        assert!(close.x < 400.0, "at the left: {close:?}");
        // It scrolls, and what is behind it does not move.
        let (view, top) = (test.viewer.view(), test.pixels());
        test.input(Input::Wheel([200.0, 300.0], -3.0));
        test.rest();
        assert!(test.pixels() != top);
        assert_eq!(test.viewer.view(), view);
        match kind {
            None => test.input(Input::Key(Key::Help)),
            Some(kind) => test.tap_control(kind, HELP_CLOSE),
        }
        test.rest();
    }
    // Only one of the two panels at a time.
    test.input(Input::Key(Key::Help));
    test.rest();
    test.input(Input::Key(Key::Settings));
    test.rest();
    assert!(gone(&test) && test.viewer.target_rect(CLOSE).is_some());
    test.input(Input::Key(Key::Help));
    test.rest();
    assert!(!gone(&test) && test.viewer.target_rect(CLOSE).is_none());
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(gone(&test));
}
