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
        // Its result is told a moment after it, and would lie over the photos.
        self.until("the news of the import", |t| !t.shared.is_importing());
        self.shared.dismiss_notices();
        self.rest();
        // What goes on is told in a card as well, which stays a little longer.
        for _ in 0..100 {
            if !self.there(1520) {
                break;
            }
            self.frame();
        }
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
    // It names the file, and leads to it wherever it is pressed.
    test.until("its name", |t| {
        let note = t.shared.notices().next().map(|notice| notice.note.clone());
        note.is_some_and(|note| memories_engine::is_photo(&note))
    });
    test.rest();
    let card = test.shared.notice_rect().unwrap();
    test.tap(Mouse, [card.x + 60.0, card.center()[1]]);
    test.until("the photo", |t| {
        let open = t.viewer.focused();
        open.is_some_and(|index| t.viewer.scene().photo_id(index) == photo)
    });
    test.input(Input::Key(Key::Home));
    test.rest();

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

/// From the menu of one photo, of chosen ones and of a group: new people and known ones.
/// With the Control key, or the button beside each group, the question stays for another one.
#[test]
fn a_photo_goes_into_several_groups_at_once() {
    const ADD_TO_GROUP: Key = Key::AddToGroup;
    const MORE: u64 = 1 << 37;
    const PHOTO_AGAIN: u64 = 1796;
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(2);
    let groups = |t: &Test| {
        let mut all = t.values(photo);
        all.sort();
        all
    };
    let control = |test: &mut Test, control| {
        let shift = false;
        test.input(Input::Modifiers { shift, control });
    };
    test.tap(Mouse, test.viewer.photo_position(2));
    test.input(Input::Key(ADD_TO_GROUP));
    control(&mut test, true);
    for name in ["Alps", "Best", "City"] {
        test.write(name);
        test.input(Input::Key(Key::Enter));
        test.until(name, |t| groups(t).contains(&name.into()));
        assert!(test.viewer.wants_text());
    }
    // All of them are there now. One is taken away, and comes back by a finger.
    test.rest();
    test.tap_control(Mouse, ROWS + 1);
    test.until("two", |t| groups(t) == ["Alps", "City"]);
    control(&mut test, false);
    test.rest();
    test.tap_control(Touch, MORE + 1);
    test.until("three", |t| groups(t) == ["Alps", "Best", "City"]);
    test.rest();
    test.tap_control(Touch, MORE);
    test.until("without the first", |t| groups(t) == ["Best", "City"]);
    assert!(test.viewer.wants_text());
    // Without the key it is the last one.
    test.rest();
    test.tap_control(Mouse, ROWS);
    test.until("all", |t| groups(t).len() == 3);
    test.rest();
    assert!(!test.viewer.wants_text());

    // The menu offers those of the last time, also at once for the same photo.
    let again = |test: &mut Test, kind, i| {
        test.menu(kind, test.viewer.photo_position(i));
        assert!(test.there(ASSIGN_PHOTO), "another one can be chosen");
        test.tap_control(kind, PHOTO_AGAIN);
        test.rest();
    };
    for (kind, i) in [(Mouse, 5), (Touch, 6)] {
        let other = test.viewer.scene().photo_id(i);
        again(&mut test, kind, i);
        test.until("the same groups", |t| {
            let mut all = t.values(other);
            all.sort();
            all == ["Alps", "Best", "City"]
        });
    }
    // Where it is in them already, the same button takes it out, and puts it back.
    for (kind, count) in [(Mouse, 0), (Touch, 3)] {
        again(&mut test, kind, 2);
        test.until("out or in", |t| groups(t).len() == count);
    }
    // The list begins with the one of the last time, and then those before it.
    let other = test.viewer.scene().photo_id(7);
    for (row, all) in [(0, vec!["Alps"]), (2, vec!["Alps", "City"])] {
        test.menu(Mouse, test.viewer.photo_position(7));
        test.tap_control(Mouse, ASSIGN_PHOTO);
        test.rest();
        test.tap_control(Mouse, ROWS + row);
        test.until("by its place in the list", |t| {
            let mut now = t.values(other);
            now.sort();
            now == all
        });
        test.rest();
    }
    // "Add to group…" is the one on the left.
    test.menu(Mouse, test.viewer.photo_position(2));
    assert!(test.center(ASSIGN_PHOTO)[0] < test.center(PHOTO_AGAIN)[0]);
}

#[test]
fn people_are_assigned_from_the_menu() {
    const PEOPLE_IN_PHOTO: u64 = 1794;
    const PEOPLE_IN_GROUP: u64 = 1795;
    let Some(mut test) = Test::new() else { return };
    let photo = |t: &Test, i: usize| t.viewer.scene().photo_id(i);
    let photos: Vec<_> = (0..9).map(|i| photo(&test, i)).collect();
    let open = |test: &mut Test, kind, id| {
        test.menu(kind, test.viewer.photo_position(2));
        test.tap_control(kind, id);
        assert!(test.viewer.wants_text());
    };
    let close = |test: &mut Test| {
        test.input(Input::Key(Key::Escape));
        test.rest();
    };
    // Two new ones, one after the other.
    open(&mut test, Touch, PEOPLE_IN_PHOTO);
    for (name, count) in [("Anna", 1), ("Bert", 2)] {
        test.write(name);
        test.rest();
        test.tap_control(Touch, ROWS);
        test.until(name, |t| t.values(photos[2]).len() == count);
    }
    close(&mut test);
    // A known one for all of the group. That one of them has her already takes her from nobody.
    open(&mut test, Mouse, PEOPLE_IN_GROUP);
    test.write("ann");
    test.input(Input::Key(Key::Enter));
    let with = |t: &Test, name: &str| {
        let all = photos
            .iter()
            .filter(|p| t.values(**p).contains(&name.into()));
        all.count()
    };
    test.until("all of them", |t| with(t, "Anna") == 9);
    assert_eq!(with(&test, "Bert"), 1);
    close(&mut test);
    // Those that all chosen photos have are taken away from them.
    test.input(Input::Key(Key::SelectAll));
    test.rest();
    open(&mut test, Mouse, PEOPLE_IN_PHOTO);
    test.write("anna");
    test.input(Input::Key(Key::Enter));
    test.until("nobody", |t| with(t, "Anna") == 0);
    assert_eq!(with(&test, "Bert"), 1);
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.input(Input::Key(Key::Undo));
    test.until("she is back", |t| with(t, "Anna") == 9);
}

/// A category is made in the search or for a photo, and then the search knows it.
#[test]
fn categories_are_made_and_searched_for() {
    const CATEGORY_OF_PHOTO: u64 = 1798;
    let Some(mut test) = Test::new() else { return };
    let there = |t: &Test, name: &str| {
        let fields = &t.viewer.scene().snapshot.fields.fields;
        fields.iter().any(|field| field.name == name)
    };
    // What the search does not know can become one, and nothing is searched for then.
    test.input(Input::Key(Key::Search));
    test.write("cosplayer:");
    test.rest();
    test.tap_control(Touch, ROWS + 1);
    test.until("the category", |t| there(t, "Cosplayer"));
    test.rest();
    assert!(!test.viewer.wants_text());
    assert_eq!(test.viewer.scene().base.len(), 9);

    // A photo goes into it, under a new name.
    let photo = test.viewer.scene().photo_id(2);
    test.menu(Touch, test.viewer.photo_position(2));
    test.tap_control(Touch, CATEGORY_OF_PHOTO);
    test.write("cosp");
    test.input(Input::Key(Key::Enter));
    test.rest();
    test.write("Anna");
    test.input(Input::Key(Key::Enter));
    test.until("the name", |t| t.values(photo) == ["Anna"]);
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.input(Input::Key(Key::Search));
    test.write("cosplayer:anna");
    test.until("the photo", |t| t.viewer.scene().base.len() == 1);
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.shared.search("");
    test.until("all photos", |t| t.viewer.scene().base.len() == 9);

    // Both can be undone.
    for (what, left) in [("the name", true), ("the category", false)] {
        test.input(Input::Key(Key::Undo));
        test.until(what, |t| {
            t.values(photo).is_empty() && there(t, "Cosplayer") == left
        });
    }
}

pub(crate) const TAG_GROUP: u64 = 951;
pub(crate) const KEYWORDS: u64 = 960;
pub(crate) const GROUP_KEYWORDS: u64 = 970;

#[test]
fn photos_and_groups_get_keywords() {
    let Some(mut test) = Test::new() else { return };
    // Any number of them, from the menu.
    let other = test.viewer.scene().photo_id(7);
    test.menu(Touch, test.viewer.photo_position(7));
    test.tap_control(Touch, 1789);
    for (tag, count) in [("beach", 1), ("sunset", 2), ("dog", 3)] {
        test.write(tag);
        test.input(Input::Key(Key::Enter));
        test.until(tag, |t| t.values(other).len() == count);
    }
    test.input(Input::Key(Key::Escape));
    test.rest();
    for count in [2, 1, 0] {
        test.input(Input::Key(Key::Undo));
        test.until("one less", |t| t.values(other).len() == count);
    }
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
    assert_eq!(test.viewer.metadata_lines()[6], "Beach: north");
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
        t.titles().contains(&"Undo: ★★★★★ for one photo")
    });
    test.input(Input::Key(Key::Redo));
    test.until("five again", |t| stars(t) == 5);
    test.until("the news", |t| {
        t.titles().contains(&"Redo: ★★★★★ for one photo")
    });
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
    let Some(mut test) = Test::with_files() else {
        return;
    };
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
    // A rectangle takes the first and the last of them.
    let corners = [[2.0, 70.0], [798.0, 70.0], [2.0, 598.0], [798.0, 598.0]];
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

#[test]
fn a_damaged_library_can_be_had_back_with_one_click() {
    use memories_engine::{Backup, Reason, WayBack};
    const MEND: u64 = 1125;
    const ANOTHER: u64 = 1126;
    const NOT_NOW: u64 = 1124;
    let Some(mut test) = Test::new() else { return };
    let way = |whole| WayBack {
        backup: Backup {
            path: "/library/backups/memories-2026-12-25-143205.db".into(),
            reason: Reason::Usual,
            date: "2026-12-25 14:32".into(),
            made: std::time::SystemTime::UNIX_EPOCH,
        },
        whole,
    };
    let other = [
        (ANOTHER, Action::PickBackup),
        (NEW_LIBRARY, Action::BeginAnew),
    ];
    for (way, visible) in [
        (Some(way(true)), true),
        (Some(way(false)), false),
        (None, false),
    ] {
        let back = way.as_ref().map(|way| way.backup.path.clone());
        let mend = back.map(|path| (MEND, Action::Restore(path)));
        let damaged = Absence::Damaged(way, visible);
        test.shared.set_absence(Some(damaged));
        let expected: Vec<_> = mend.into_iter().chain(other.clone()).collect();
        for size in [[800.0, 600.0], [360.0, 640.0], [320.0, 480.0]] {
            test.viewer.resize(size, 1.0);
            test.rest();
            let count = expected.len() + usize::from(visible);
            assert_eq!(test.viewer.targets().len(), count, "{size:?}");
            for (id, rect) in test.viewer.targets() {
                let inside = rect.x >= 0.0 && rect.y >= 0.0;
                let inside = inside && rect.x + rect.w <= size[0] && rect.y + rect.h <= size[1];
                assert!(inside && rect.h >= 48.0, "{id} at {rect:?} in {size:?}");
            }
        }
        for (id, action) in expected {
            test.tap_control(Touch, id);
            assert_eq!(test.viewer.take_actions(), [action]);
        }
    }
    // The photos can still be looked at.
    test.shared
        .set_absence(Some(Absence::Damaged(Some(way(true)), true)));
    test.rest();
    test.tap_control(Touch, NOT_NOW);
    assert_eq!(test.shared.absence(), None);
}

/// The colors of groups instead of labels, the key to them, and the list of all groups.
#[test]
fn groups_have_colors_and_a_list_where_they_are_changed() {
    const SWITCH: u64 = 4383;
    const KEY: u64 = 6100;
    const KEY_ROWS: u64 = 1 << 44;
    const MANAGE: u64 = 6101;
    const ROWS: u64 = 1 << 42;
    const EYES: u64 = 1 << 43;
    let Some(mut test) = Test::new() else { return };
    let photo = |test: &Test, i| test.viewer.scene().photo_id(i);
    let (a, b, c) = (photo(&test, 0), photo(&test, 1), photo(&test, 2));
    test.shared.assign(vec![a, b], "Group", "Rome");
    test.shared.assign(vec![c], "Group", "Berlin");
    test.until("the groups", |t| t.viewer.scene().colored.len() == 2);
    let value = |test: &Test, name: &str| {
        let fields = &test.viewer.scene().snapshot.fields;
        fields.with_name(fields::GROUP, name).cloned()
    };
    let [rome, berlin] = ["Rome", "Berlin"].map(|name| value(&test, name).unwrap());
    assert_ne!(rome.number, berlin.number);
    test.quiet();

    // The figures of the library cover none of the buttons beside each other.
    let bar = test.viewer.figures();
    assert!(bar.w > 0.0);
    for id in [4382, SWITCH, 1609] {
        let button = test.viewer.target_rect(id).unwrap();
        let clear = button.x >= bar.x + bar.w || button.y + button.h <= bar.y;
        assert!(clear, "{id}: {button:?} {bar:?}");
    }

    // The key is only there while groups have colors.
    assert!(!test.there(KEY));
    test.tap_control(Touch, SWITCH);
    test.until("the colors", |t| t.shared.preferences().group_colors);
    test.rest();
    test.tap_control(Touch, KEY);
    test.rest();
    assert!(test.there(KEY_ROWS + rome.id as u64) && test.there(KEY_ROWS + berlin.id as u64));

    // One of them shows only its photos, and everything again.
    test.tap_control(Touch, KEY_ROWS + rome.id as u64);
    test.until("only that group", |t| t.viewer.scene().base.len() == 2);
    test.rest();
    assert!(!test.there(KEY_ROWS + berlin.id as u64), "it is not shown");
    test.tap_control(Touch, KEY_ROWS + rome.id as u64);
    test.until("everything", |t| t.viewer.scene().base.len() == 9);
    test.rest();

    // In the list, a group gets another color and emblem, which can be undone.
    test.tap_control(Touch, MANAGE);
    test.rest();
    let row = ROWS + rome.id as u64;
    test.tap_control(Touch, row);
    test.rest();
    test.tap_control(Touch, 6013);
    test.until("the color", |t| value(t, "Rome").unwrap().color == 3);
    test.rest();
    test.tap_control(Touch, 6032);
    test.until("the emblem", |t| value(t, "Rome").unwrap().emblem == 3);
    test.input(Input::Key(Key::Undo));
    test.until("undone", |t| value(t, "Rome").unwrap().emblem == 0);

    // It is renamed there, and found by its new name.
    test.rest();
    test.tap_control(Mouse, 6003);
    test.input(Input::Key(Key::SelectAll));
    test.input(Input::Text("Lisbon".into()));
    test.input(Input::Key(Key::Enter));
    test.until("the name", |t| value(t, "Lisbon").is_some());
    test.rest();
    assert!(test.viewer.takes_text("l"));
    test.input(Input::Text("lis".into()));
    test.rest();
    assert!(test.there(row) && !test.there(ROWS + berlin.id as u64));

    // The eye shows its photos in the library.
    test.tap_control(Mouse, EYES + rome.id as u64);
    test.until("its photos", |t| t.viewer.scene().base.len() == 2);
    test.rest();
    assert!(!test.there(row));
}
