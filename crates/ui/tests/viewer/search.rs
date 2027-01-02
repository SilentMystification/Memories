use super::*;

/// As many names as fit are shown, the others are scrolled to. What is typed can be selected.
#[test]
fn suggestions_fill_the_search_and_are_scrolled() {
    const CLOSE: u64 = 1155;
    const COPY: u64 = 1157;
    const PASTE: u64 = 1158;
    const COUNT: usize = 30;
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(0);
    test.tap(Mouse, test.viewer.photo_position(0));
    test.input(Input::Key(Key::Keywords));
    for i in 0..COUNT {
        test.write(&format!("Word {i:02}"));
        test.input(Input::Key(Key::Enter));
    }
    test.input(Input::Key(Key::Escape));
    test.until("the words", |t| t.values(photo).len() == COUNT);
    for kind in [Mouse, Touch] {
        test.input(Input::Key(Key::Search));
        test.write("keyword:");
        test.until("the search", |t| t.viewer.scene().search == "keyword:");
        test.rest();
        let rows = |t: &Test| -> Vec<u64> {
            let all = ROWS + 1..ROWS + 1 + COUNT as u64;
            all.filter(|id| t.there(*id)).collect()
        };
        let before = rows(&test);
        assert!(before.len() > 3 && before.len() < COUNT, "{before:?}");
        // Down to the end, but for the row that stays below them.
        let last = test.viewer.target_rect(before[before.len() - 1]).unwrap();
        let end = test.viewer.target_rect(CLOSE).unwrap().y;
        assert!(end - last.y - last.h < 80.0, "{last:?} {end}");
        let at = test.center(before[1]);
        for _ in 0..24 {
            match kind {
                Mouse => test.input(Input::Wheel(at, -4.0)),
                Touch => {
                    test.input(Input::Down(kind, 7, at));
                    test.input(Input::Move(kind, 7, [at[0], at[1] - 90.0]));
                    test.input(Input::Up(kind, 7, [at[0], at[1] - 90.0]));
                }
            }
            test.rest();
        }
        let after = rows(&test);
        assert!(after[after.len() - 1] >= ROWS + COUNT as u64, "{after:?}");
        assert!(!after.contains(&before[0]));
        // All of the text is replaced.
        test.input(Input::Key(Key::SelectAll));
        test.write("mp<1");
        test.until("the other one", |t| t.viewer.scene().search == "mp<1");
        // Out with the keys or a button, and in again.
        let copied = [Action::Copy("mp<1".into())];
        match kind {
            Mouse => test.input(Input::Key(Key::Cut)),
            Touch => {
                test.tap_control(kind, COPY);
                assert_eq!(test.viewer.take_actions(), copied);
                test.input(Input::Key(Key::SelectAll));
                test.input(Input::Key(Key::Backspace));
                test.tap_control(kind, PASTE);
            }
        }
        test.until("everything", |t| t.viewer.scene().search.is_empty());
        let asked = test.viewer.take_actions();
        assert_eq!(
            asked,
            if kind == Mouse {
                copied
            } else {
                [Action::Paste]
            }
        );
        test.input(Input::Paste("mp<1\r\n".into()));
        test.until("it again", |t| t.viewer.scene().search == "mp<1");
        test.input(Input::Key(Key::Cut));
        test.viewer.take_actions();
        test.until("nothing", |t| t.viewer.scene().search.is_empty());
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
}

/// The filter steps back in front of a photo, as the running work does. So does the text about
/// the photo, which is not there far away either.
#[test]
fn the_filter_makes_room_for_a_photo() {
    let Some(mut test) = Test::new() else { return };
    test.shared.search("mp<1");
    test.until("the filter", |t| t.there(LEAVE_SEARCH));
    test.rest();
    assert_eq!(test.viewer.sight_of_filter(), 1.0);
    test.open(0);
    test.rest();
    let faint = test.viewer.sight_of_filter();
    assert!(faint < 0.5, "{faint}");
    let text = test.viewer.sight_of_photo_text();
    assert!(text < 0.5, "{text}");
    // The mouse brings it back.
    let at = test.center(LEAVE_SEARCH);
    test.input(Input::Move(Mouse, 7, at));
    test.rest();
    assert_eq!(test.viewer.sight_of_filter(), 1.0);

    let mut seen = Vec::new();
    for _ in 0..30 {
        test.input(Input::Wheel([400.0, 300.0], -2.0));
        test.rest();
        seen.push(test.viewer.sight_of_photo_text());
    }
    assert!(seen.iter().any(|sight| *sight > 0.9), "{seen:?}");
    assert_eq!(seen.last(), Some(&0.0), "{seen:?}");
}

#[test]
fn a_search_shows_what_fits_while_it_is_typed() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let keyword = |test: &mut Test, i: usize, name: &str| {
        let at = test.viewer.photo_position(i);
        test.tap(Mouse, at);
        test.input(Input::Key(Key::Keywords));
        test.write(name);
        test.input(Input::Key(Key::Enter));
        let known = name.to_owned();
        test.until("the keyword", |t| {
            let words = t.viewer.scene().keywords(i);
            words.iter().any(|value| value.name == known)
        });
        test.input(Input::Key(Key::Escape));
        test.rest();
    };
    keyword(&mut test, 2, "Holiday");
    keyword(&mut test, 5, "Holiday");
    keyword(&mut test, 7, "Winter");
    test.input(Input::Key(Key::Home));
    test.rest();

    // Everything behind it gets darker, and there are examples.
    let before = test.pixels();
    test.input(Input::Key(Key::Search));
    test.rest();
    assert!(test.viewer.wants_text());
    let light = |pixels: &[u32]| -> u64 {
        let bytes = pixels.iter().flat_map(|p| p.to_le_bytes());
        bytes.map(u64::from).sum()
    };
    let corner = |pixels: &[u32]| pixels[5].to_le_bytes()[2];
    let dark = test.pixels();
    assert!(corner(&dark) < corner(&before) && light(&dark) != light(&before));
    // All of them find something in this library.
    test.until("examples", |t| t.there(ROWS));
    assert_eq!(test.shown(), 9);

    // With a letter too many, and not finished. What fits is shown at once.
    // It is searched for once nothing more is typed, and each letter begins the wait again.
    for (text, pause, waits) in [("hol", 0.15, true), ("lid", 0.2, true), ("", 0.15, false)] {
        if !text.is_empty() {
            test.write(text);
        }
        test.now += pause;
        test.frame();
        assert_eq!(test.viewer.is_typing(), waits, "{text}");
    }
    test.until("two", |t| t.shown() == 2);
    // A space completes a word, which does not wait. In quotes, behind "or", and behind what
    // was searched for already, it says nothing new.
    for (text, waits) in [
        ("ay", true),
        (" ", false),
        (" ", false),
        ("or ", true),
        ("\"w ", true),
    ] {
        test.write(text);
        test.frame();
        assert_eq!(test.viewer.is_typing(), waits, "{text}");
    }
    for _ in 0.."  or \"w ".len() {
        test.input(Input::Key(Key::Backspace));
    }
    // Whoever types slowly is given more time.
    for letter in " or winter".chars() {
        test.write(&letter.to_string());
        test.now += 0.5;
        test.frame();
    }
    test.write(" ");
    for _ in 0..40 {
        test.now += 0.5;
        test.frame();
        test.write("x");
    }
    test.now += 0.4;
    test.frame();
    assert!(test.viewer.is_typing());
    for _ in 0..41 {
        test.input(Input::Key(Key::Backspace));
    }
    // Enter does not wait.
    test.input(Input::Key(Key::Enter));
    assert!(!test.viewer.is_typing());
    test.until("three", |t| t.shown() == 3);
    test.rest();
    assert!(!test.viewer.wants_text());
    assert_eq!(test.shown(), 3, "it stays");
    // Opened and closed without a change, it is still the same search.
    for _ in 0..2 {
        test.input(Input::Key(Key::Search));
        test.rest();
        test.input(Input::Key(Key::Enter));
        test.rest();
    }
    // The button brings all back.
    test.tap_control(Touch, LEAVE_SEARCH);
    test.until("all", |t| t.shown() == 9);
    test.rest();
    assert!(test.viewer.target_rect(LEAVE_SEARCH).is_none());

    test.until("it is remembered", |t| {
        let first = t.viewer.examples().first();
        first.is_some_and(|first| first.text == "holliday or winter" && first.times == 1)
    });
    // What was searched for comes first. Escape closes the search and keeps what it found,
    // and only then brings back everything.
    test.tap_control(Touch, SEARCH);
    test.tap_control(Touch, ROWS);
    test.until("the same three", |t| t.shown() == 3);
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.finish();
    assert!(!test.viewer.wants_text());
    assert_eq!(test.shown(), 3, "it stays");
    assert!(test.there(LEAVE_SEARCH));
    test.input(Input::Key(Key::Escape));
    test.until("all again", |t| t.shown() == 9);
    test.rest();

    // Tab takes over a suggestion.
    test.tap_control(Mouse, SEARCH);
    test.write("win");
    test.until("one", |t| t.shown() == 1);
    test.input(Input::Key(Key::Tab(false)));
    test.input(Input::Key(Key::Enter));
    test.rest();
    test.until("the filter and the whole word", |t| {
        t.viewer.scene().search == "tag:Winter "
    });
    assert_eq!(test.shown(), 1);

    // One term is taken away, and what is left stays.
    const TERMS: u64 = 1900;
    test.input(Input::Key(Key::Search));
    test.write("keyword:hol");
    test.until("both words", |t| t.shown() == 0);
    test.input(Input::Key(Key::Escape));
    test.rest();
    for (kind, text, count) in [(Touch, "keyword:hol", 2), (Mouse, "", 9)] {
        assert_eq!(test.there(TERMS + 1), count == 2);
        test.tap_control(kind, TERMS);
        test.until("without it", |t| {
            t.viewer.scene().search == text && t.shown() == count
        });
        test.rest();
    }
    assert!(!test.there(LEAVE_SEARCH) && !test.there(TERMS));

    // A mistake in a filter, and what there is for one.
    test.input(Input::Key(Key::Search));
    test.write("keywrd:");
    test.until("the news", |t| t.viewer.scene().search == "keywrd:");
    for _ in 0..20 {
        test.frame();
    }
    test.input(Input::Key(Key::Tab(false)));
    test.until("the right one", |t| t.viewer.scene().search == "keyword:");
    for _ in 0..20 {
        test.frame();
    }
    test.input(Input::Key(Key::Tab(false)));
    // The one that was searched for before, although others have more photos.
    test.until("a keyword", |t| {
        t.viewer.scene().search.trim_end() == "keyword:Winter"
    });
    test.until("one", |t| t.shown() == 1);
    test.write(" not camera:x near:rome");
    for _ in 0..40 {
        test.frame();
    }
    test.input(Input::Key(Key::Escape));
    test.rest();
}

#[test]
fn a_search_becomes_a_group_that_fills_itself() {
    let Some(mut test) = Test::new() else { return };
    test.tap_control(Touch, SEARCH);
    test.write("stars>=4");
    test.until("nothing yet", |t| t.shown() == 0);
    test.rest();
    // "Nothing found", then the button to save it.
    test.tap_control(Touch, ROWS + 1);
    test.write("Best");
    test.input(Input::Key(Key::Enter));
    test.rest();
    test.input(Input::Key(Key::Escape));
    test.until("all", |t| t.shown() == 9);
    test.quiet();
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    test.shared.change_preferences(new);
    test.until("the grouping", |t| t.viewer.scene().criteria.len() == 1);
    assert_eq!(test.groups(), [("No group".to_owned(), 9)]);
    test.input(Input::Key(Key::Home));
    test.rest();
    let at = test.viewer.photo_position(3);
    test.tap(Mouse, at);
    test.input(Input::Key(Key::Digit(5)));
    test.until("the group", |t| t.groups().len() == 2);
    assert_eq!(test.groups()[0], ("Best".to_owned(), 1));
}

#[test]
fn photos_are_picked_and_rejected() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(2);
    let flag = move |t: &Test| {
        let mark = t.viewer.scene().marks.get(&photo);
        mark.and_then(|mark| mark.picked)
    };
    for kind in [Touch, Mouse] {
        for (button, expected) in [(PICK, Some(true)), (REJECT, Some(false)), (REJECT, None)] {
            test.menu(kind, test.viewer.photo_position(2));
            test.tap_control(kind, button);
            test.until("the flag", |t| flag(t) == expected);
        }
    }
    // One key each, and on to the next photo.
    test.double_tap(Mouse, test.viewer.photo_position(2));
    let open = test.viewer.focused().unwrap();
    test.input(Input::Key(Key::Flag(false)));
    assert_eq!(test.viewer.focused(), Some(open + 1));
    test.input(Input::Key(Key::Flag(true)));
    assert_eq!(test.viewer.focused(), Some(open + 2));
    test.until("both", |t| t.viewer.scene().marks.len() == 2);
    // Those that were rejected, together.
    test.input(Input::Key(Key::Home));
    test.rest();
    test.input(Input::Key(Key::Search));
    test.write("is:rejected");
    test.until("one", |t| t.shown() == 1);
    assert_eq!(test.viewer.scene().photo_id(0), photo);
}

#[test]
fn many_photos_are_chosen_by_drawing_around_them() {
    const LASSO: u64 = 4320;
    let Some(mut test) = Test::new() else { return };
    for kind in [Touch, Mouse] {
        // The key takes what was used the last time.
        if kind == Touch {
            test.tap_control(kind, SELECT);
            test.tap_control(kind, LASSO);
        } else {
            test.input(Input::Key(Key::Select));
        }
        let view = test.viewer.view();
        // Around those at the left, with the line where most room is between photos.
        let places: Vec<Point> = (0..9).map(|i| test.viewer.photo_position(i)).collect();
        let mut across: Vec<f32> = places.iter().map(|[x, _]| *x).collect();
        across.sort_by(f32::total_cmp);
        let gaps = across.windows(2).map(|two| [two[1] - two[0], two[0]]);
        let [gap, left] = gaps.max_by(|a, b| a[0].total_cmp(&b[0])).unwrap();
        let edge = left + gap / 2.0;
        let high = |pick: fn(f32, f32) -> f32| places.iter().map(|[_, y]| *y).reduce(pick).unwrap();
        assert!(
            gap > 20.0 && high(f32::min) > 140.0 && high(f32::max) < 570.0,
            "{places:?}"
        );
        let line = [[20.0, 130.0], [edge, 130.0], [edge, 580.0], [20.0, 580.0]];
        let inside: Vec<usize> = (0..9).filter(|&i| places[i][0] < edge).collect();
        test.input(Input::Down(kind, 7, line[0]));
        for pair in line.windows(2) {
            for step in 1..=20 {
                let share = step as f32 / 20.0;
                let at = |i: usize| pair[0][i] + (pair[1][i] - pair[0][i]) * share;
                test.input(Input::Move(kind, 7, [at(0), at(1)]));
            }
        }
        test.input(Input::Up(kind, 7, line[3]));
        test.rest();
        assert_eq!(test.viewer.view(), view, "nothing moves");
        let chosen = test.viewer.chosen();
        let ids = |t: &Test, some: &[usize]| -> Vec<_> {
            let mut ids: Vec<_> = some.iter().map(|i| t.viewer.scene().photo_id(*i)).collect();
            ids.sort_unstable();
            ids
        };
        assert_eq!(chosen, ids(&test, &inside), "{kind:?}");
        // A tap adds one more, and another takes it away. With the mouse Ctrl is held for
        // that, or the photo would be chosen alone.
        let other = (0..9).find(|i| !inside.contains(i)).unwrap();
        let control = |t: &mut Test, held| {
            let modifiers = Input::Modifiers {
                shift: false,
                control: held,
            };
            t.input(modifiers);
        };
        control(&mut test, kind == Mouse);
        test.tap(kind, test.viewer.photo_position(other));
        assert_eq!(test.viewer.chosen().len(), inside.len() + 1);
        test.tap(kind, test.viewer.photo_position(other));
        control(&mut test, false);

        // Everything acts on all of them.
        test.tap_control(kind, CHOSEN);
        test.tap_control(kind, STARS + 2);
        let count = inside.len();
        test.until("stars", |t| t.viewer.scene().marks.len() == count);
        test.input(Input::Key(Key::Digit(0)));
        test.until("no stars", |t| {
            let marks = &t.viewer.scene().marks;
            marks.values().all(|mark| mark.stars == 0)
        });
        // And Escape ends it.
        test.input(Input::Key(Key::Escape));
        test.rest();
        assert!(test.viewer.chosen().is_empty());
        assert!(test.viewer.target_rect(CHOSEN).is_none());
    }
}

pub(crate) const PHOTO_TAB: u64 = 908;
pub(crate) const GROUP_TAB: u64 = 909;
pub(crate) const TABS: u64 = 4000;
pub(crate) const CLOSE_TAB: u64 = 3999;

#[test]
fn views_open_as_tabs_with_a_bar_to_switch() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(2);
    // A phone has no other windows.
    test.viewer.allow_windows(false);
    test.menu(Touch, at);
    assert!(test.viewer.target_rect(MENU_PHOTO_WINDOW).is_none());
    assert!(test.viewer.target_rect(GROUP_TAB).is_some());
    let entry = test.center(PHOTO_TAB);
    test.input(Input::Down(Touch, 7, entry));
    test.input(Input::Up(Touch, 7, entry));
    test.frame();
    let actions = test.viewer.take_actions();
    let [Action::OpenTab(id, title)] = &actions[..] else {
        panic!("expected a new tab, not {actions:?}");
    };
    let mut tab = Viewer::with_id(&test.shared, *id, SIZE.map(|side| side as f32), 1.0);
    let titles = ["Library", title];
    test.viewer.set_tabs(&titles, 0);
    tab.set_tabs(&titles, 1);
    test.windows.push(tab);
    test.until("the photo", |t| t.windows[0].scene().base.len() == 1);
    test.rest();

    // The library cannot be closed, and says nothing about it.
    assert!(test.viewer.target_rect(CLOSE_TAB).is_none());
    test.tap_control(Touch, TABS + 1);
    assert_eq!(test.viewer.take_actions(), [Action::SelectTab(1)]);
    test.input(Input::Key(Key::NextTab(false)));
    assert_eq!(test.viewer.take_actions(), [Action::SelectTab(1)]);
    let close = test.windows[0].target_rect(CLOSE_TAB).unwrap();
    assert!(close.w >= 48.0 && close.h >= 48.0);
    for input in [
        Input::Down(Touch, 7, close.center()),
        Input::Up(Touch, 7, close.center()),
    ] {
        test.windows[0].input(&mut test.shared, input);
    }
    test.frame();
    assert_eq!(test.windows[0].take_actions(), [Action::CloseTab(1)]);

    // With the last tab the bar goes, too.
    test.viewer.set_tabs(&["Library"], 0);
    test.rest();
    assert!(test.viewer.target_rect(TABS).is_none());
}

/// In a window as high as that of a phone there is no room for the filters beside the
/// suggestions. A finger reaches all of them.
#[test]
fn a_narrow_search_has_its_filters_behind_a_tab() {
    const SUGGESTIONS: u64 = 1163;
    const FILTERS: u64 = 1164;
    const MONTH: u64 = 11;
    const ON_THIS_DAY: u64 = 1650;
    let Some(mut test) = Test::for_pictures() else {
        return;
    };
    test.viewer.resize([420.0, 600.0], 1.0);
    test.rest();
    test.tap_control(Touch, SEARCH);
    test.rest();
    test.picture("search-narrow-0");
    assert!(test.there(ROWS) && !test.there(MONTH));
    test.tap_control(Touch, FILTERS);
    test.rest();
    assert!(!test.there(ROWS) && test.there(MONTH));
    test.picture("search-narrow-1");
    let criteria = test.shared.preferences().criteria.clone();
    test.tap_control(Touch, MONTH);
    assert_ne!(test.shared.preferences().criteria, criteria);
    // The last one is further down.
    let whole = |t: &Test| {
        let rect = t.viewer.target_rect(ON_THIS_DAY);
        rect.is_some_and(|rect| rect.h > 47.0)
    };
    for _ in 0..12 {
        if !whole(&test) {
            test.input(Input::Down(Touch, 7, [210.0, 400.0]));
            test.input(Input::Move(Touch, 7, [210.0, 310.0]));
            test.input(Input::Up(Touch, 7, [210.0, 310.0]));
            test.rest();
        }
    }
    assert!(whole(&test));
    test.picture("search-narrow-2");
    test.tap_control(Touch, ON_THIS_DAY);
    test.until("this day", |t| {
        t.viewer.scene().search.trim() == "is:onthisday"
    });
    test.tap_control(Touch, SUGGESTIONS);
    test.rest();
    assert!(test.there(ROWS) && !test.there(ON_THIS_DAY));
    // Whoever types wants to see what is suggested.
    test.tap_control(Touch, FILTERS);
    test.write("x");
    test.rest();
    assert!(!test.there(MONTH));
}
