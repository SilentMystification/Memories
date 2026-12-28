use super::*;

#[test]
fn a_group_gets_a_color_for_its_title() {
    const COLORS: u64 = 1740;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let photo = test.viewer.scene().photo_id(0);
    test.tap(Mouse, test.viewer.photo_position(0));
    test.input(Input::Key(Key::AddToGroup));
    test.input(Input::Text("Magfest".into()));
    test.input(Input::Key(Key::Enter));
    test.until("the group", |t| t.values(photo) == ["Magfest"]);
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    new.still = true;
    test.shared.change_preferences(new);
    let group = |t: &Test| {
        let mut labels = t.viewer.scene().labels.iter();
        labels.position(|label| label == "Magfest")
    };
    test.until("grouped", |t| group(t).is_some());
    test.quiet();
    test.input(Input::Key(Key::Home));
    test.input(Input::Move(Mouse, 7, [5.0, 300.0]));
    test.rest();
    let color = |t: &Test| -> u8 {
        let values = &t.viewer.scene().snapshot.fields.values;
        values.iter().find(|v| v.name == "Magfest").unwrap().color
    };
    // Clear green, which nothing else on the canvas above the circle has.
    let green = |t: &mut Test| {
        // The lower edge. The title is above the circle.
        let [x, y] = t.viewer.group_edge(group(t).unwrap());
        let pixels = t.bytes();
        let near = |i: usize| {
            let at = [(i % 800) as f32, (i / 800) as f32];
            (at[0] - x).abs() < 60.0 && at[1] < y - 105.0 && at[1] > y - 150.0
        };
        let clear = |p: &[u8]| p[1] as i32 > p[0] as i32 + 50 && p[1] as i32 > p[2] as i32 + 40;
        let all = pixels.chunks(4).enumerate();
        all.filter(|(i, p)| near(*i) && clear(p)).count()
    };
    let before = green(&mut test);
    for kind in [Touch, Mouse] {
        let at = test.viewer.group_edge(group(&test).unwrap());
        test.menu(kind, at);
        for n in 0..10 {
            let rect = test.viewer.target_rect(COLORS + n).unwrap();
            assert!(rect.w >= 47.9 && rect.h >= 47.9, "{n}: {rect:?}");
        }
        // The fifth is green. The same again takes it away.
        test.tap_control(kind, COLORS + 4);
        test.until("the color", |t| color(t) == 5);
        test.input(Input::Move(Mouse, 7, [5.0, 300.0]));
        test.rest();
        let now = green(&mut test);
        assert!(now > before + 15, "{now} after {before}");
        assert!(test.viewer.scene().marks.is_empty(), "photos have none");
        let at = test.viewer.group_edge(group(&test).unwrap());
        test.menu(kind, at);
        test.tap_control(kind, COLORS + 4);
        test.until("none", |t| color(t) == 0);
        test.input(Input::Key(Key::Undo));
        test.until("undone", |t| color(t) == 5);
        test.input(Input::Key(Key::Redo));
        test.until("done again", |t| color(t) == 0);
        test.input(Input::Move(Mouse, 7, [5.0, 300.0]));
        test.quiet();
        test.rest();
    }
}

#[test]
fn what_was_merged_into_a_group_can_be_seen_and_changed() {
    const MERGE_GROUP: u64 = 1729;
    const MERGES: u64 = 1733;
    const CLOSE: u64 = 1750;
    const SEPARATE: u64 = 1753;
    const LEAD: u64 = 1754;
    const UNDO: u64 = 1755;
    const REMOVE: u64 = 1757;
    const SAVE: u64 = 1756;
    const BRANCHES: u64 = 1770;
    const PHOTOS: u64 = 1800;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    for (index, name) in [(0, "Rome"), (1, "Rome"), (4, "Italy"), (5, "Italy")] {
        test.tap(Mouse, test.viewer.photo_position(index));
        test.input(Input::Key(Key::AddToGroup));
        test.write(name);
        test.input(Input::Key(Key::Enter));
        test.rest();
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    test.shared.change_preferences(new);
    let place = |t: &Test, name: &str| {
        let labels = &t.viewer.scene().labels;
        labels.iter().position(|label| label == name)
    };
    test.until("the groups", |t| {
        place(t, "Rome").is_some() && place(t, "Italy").is_some()
    });
    // The photos of each group, and of those that were merged into it.
    type Known = (String, usize, Vec<(String, usize)>);
    let now = |t: &Test| -> Vec<Known> {
        let known = &t.viewer.scene().snapshot.fields;
        let values = known.values_of(fields::GROUP).into_iter();
        let unions = |v: &memories_engine::Value| {
            let unions = v.unions.iter();
            unions.map(|u| (u.name.clone(), u.photos.len())).collect()
        };
        let mut all: Vec<Known> = values
            .map(|v| (v.name.clone(), v.photos.len(), unions(v)))
            .collect();
        all.sort();
        all
    };
    let of = |name: &str, count, merged: &[(&str, usize)]| {
        let merged = merged
            .iter()
            .map(|(name, count)| (name.to_string(), *count));
        (name.to_string(), count, merged.collect::<Vec<_>>())
    };
    let apart = [of("Italy", 2, &[]), of("Rome", 2, &[])];
    for kind in [Touch, Mouse] {
        assert_eq!(now(&test), apart);
        test.input(Input::Key(Key::Home));
        test.rest();
        let at = test.viewer.group_edge(place(&test, "Italy").unwrap());
        test.menu(kind, at);
        test.tap_control(kind, MERGE_GROUP);
        // The only other one is chosen already.
        test.input(Input::Key(Key::Enter));
        test.rest();
        assert!(test.viewer.has_question());
        test.tap_control(kind, ROWS + 1);
        test.until("one group", |t| now(t) == [of("Rome", 4, &[("Italy", 2)])]);
        test.input(Input::Key(Key::Home));
        test.rest();
        let at = test.viewer.group_edge(place(&test, "Rome").unwrap());
        test.menu(kind, at);
        test.tap_control(kind, MERGES);
        test.rest();
        // One photo of Rome was from Italy. Nothing is saved yet.
        let before = [of("Rome", 4, &[("Italy", 2)])];
        test.tap_control(kind, BRANCHES);
        test.tap_control(kind, PHOTOS);
        test.tap_control(kind, BRANCHES + 1);
        assert!(test.there(UNDO) && test.there(SAVE));
        test.tap_control(kind, UNDO);
        assert!(!test.there(UNDO) && !test.there(SAVE), "nothing is left");
        test.tap_control(kind, BRANCHES);
        test.tap_control(kind, PHOTOS);
        test.tap_control(kind, BRANCHES + 1);
        test.tap_control(kind, BRANCHES + 1);
        test.tap_control(kind, SEPARATE);
        test.give_it_time();
        assert_eq!(now(&test), before);
        // Leaving asks first, and so does saving. "No" keeps the draft.
        for (control, by_key) in [(CLOSE, false), (CLOSE, true), (SAVE, false)] {
            match by_key {
                true => test.input(Input::Key(Key::Escape)),
                false => test.tap_control(kind, control),
            }
            test.rest();
            assert!(test.viewer.has_question());
            test.tap_control(kind, ROWS);
            test.rest();
            assert!(test.there(SAVE) && !test.viewer.has_question());
            assert_eq!(now(&test), before);
        }
        test.tap_control(kind, SAVE);
        test.rest();
        test.tap_control(kind, ROWS + 1);
        test.until("two groups", |t| {
            now(t) == [of("Italy", 3, &[]), of("Rome", 1, &[])]
        });
        test.rest();
        assert!(!test.there(SAVE) && !test.there(UNDO), "all is saved");
        test.tap_control(kind, CLOSE);
        test.rest();
        assert!(!test.there(CLOSE) && !test.viewer.has_question());
        // All of it was one action.
        test.input(Input::Key(Key::Undo));
        test.until("one again", |t| now(t) == before);
        test.rest();

        // The other name, and one photo less. Discarded, then saved.
        for save in [false, true] {
            test.input(Input::Key(Key::Home));
            test.rest();
            let at = test.viewer.group_edge(place(&test, "Rome").unwrap());
            test.menu(kind, at);
            test.tap_control(kind, MERGES);
            test.rest();
            test.tap_control(kind, LEAD);
            test.tap_control(kind, BRANCHES);
            test.tap_control(kind, PHOTOS + 1);
            test.tap_control(kind, REMOVE);
            test.tap_control(kind, if save { SAVE } else { CLOSE });
            test.rest();
            test.tap_control(kind, ROWS + 1);
            if save {
                test.until("both", |t| now(t) == [of("Italy", 3, &[("Rome", 2)])]);
                test.rest();
                test.tap_control(kind, CLOSE);
                test.rest();
                test.input(Input::Key(Key::Undo));
                test.until("neither", |t| now(t) == before);
            } else {
                test.rest();
                test.give_it_time();
                assert!(!test.there(CLOSE));
                assert_eq!(now(&test), before);
            }
        }
        // Everything is taken back.
        test.rest();
        test.input(Input::Key(Key::Undo));
        test.until("two groups again", |t| now(t) == apart);
    }
}

#[test]
fn a_missing_original_is_looked_for_from_the_menu() {
    const FIND_ORIGINAL: u64 = 1728;
    let Some(mut test) = Test::new() else { return };
    let elsewhere = tempfile::tempdir().unwrap();
    let away = elsewhere.path().join("something else");
    std::fs::rename(&test.photos, &away).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the drive is gone", |t| t.viewer.scene().is_absent(0));
    for kind in [Mouse, Touch] {
        test.input(Input::Key(Key::Home));
        test.rest();
        let at = test.viewer.photo_position(0);
        test.menu(kind, at);
        test.tap_control(kind, FIND_ORIGINAL);
        test.until("the question", |t| t.viewer.has_question());
        test.rest();
        test.viewer.take_actions();
        test.tap_control(kind, ROWS + 1);
        test.rest();
        let folder = test.viewer.scene().snapshot.folders[0].id;
        let wanted = [Action::PickFolder(Some(folder))];
        assert_eq!(test.viewer.take_actions(), wanted);
    }
    // Now it is not far from where it was.
    let near = test.photos.with_file_name("Archive").join("photos");
    std::fs::create_dir_all(near.parent().unwrap()).unwrap();
    std::fs::rename(&away, &near).unwrap();
    let at = test.viewer.photo_position(0);
    test.menu(Mouse, at);
    test.tap_control(Mouse, FIND_ORIGINAL);
    test.until("its new place", |t| {
        let folder = &t.viewer.scene().snapshot.folders[0];
        !folder.offline && folder.path == near && !t.viewer.scene().is_absent(0)
    });
    // It is no longer offered.
    test.rest();
    let at = test.viewer.photo_position(0);
    test.menu(Mouse, at);
    assert!(!test.there(FIND_ORIGINAL));
}

/// The original of a photo is shown as soon as any of its files can be read, whichever drive
/// goes away or comes back.
#[test]
fn a_duplicate_on_another_drive_is_opened_instead() {
    for first_goes in [true, false] {
        let Some(test) = Test::with_pixels() else {
            return;
        };
        open_duplicates(test, first_goes);
    }
}

pub(crate) fn open_duplicates(mut test: Test, first_goes: bool) {
    let first = test.photos.clone();
    let second = first.with_file_name("second");
    let away = |path: &std::path::Path| path.with_extension("away");
    std::fs::create_dir(&second).unwrap();
    for file in std::fs::read_dir(&first).unwrap() {
        let file = file.unwrap().path();
        std::fs::copy(&file, second.join(file.file_name().unwrap())).unwrap();
    }
    test.shared.folder_picked(None, second.clone());
    test.until("both folders", |t| {
        let scene = t.viewer.scene();
        let idle = t.shared.progress().is_idle();
        idle && scene.base.len() == 9 && scene.copies.iter().all(|n| *n == 2)
    });
    let offline = |t: &Test| {
        let folders = &t.viewer.scene().snapshot.folders;
        folders.iter().filter(|folder| folder.offline).count()
    };
    // Each time a photo that was not opened before, and not beside one that was, because those
    // are loaded as well. Else its picture would be there already.
    let mut index = 0;
    let mut next = |test: &mut Test| {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.open(index);
        index += 2;
        index - 2
    };
    let (gone, other) = match first_goes {
        true => (&first, &second),
        false => (&second, &first),
    };
    {
        // One of them is away before the photo is opened.
        std::fs::rename(gone, away(gone)).unwrap();
        test.input(Input::Key(Key::Rescan));
        test.until("one is away", |t| offline(t) == 1);
        let one = next(&mut test);
        test.until_shown(one);
        // Gone without anybody noticing, as a drive that was just pulled out.
        std::fs::rename(other, away(other)).unwrap();
        let one = next(&mut test);
        test.give_it_time();
        let photo = test.viewer.scene().photo_id(one);
        assert_eq!(test.shared.original_opacity(photo, test.now), None);
        // The other one is back, while the photo is open, and before a scan saw it leave.
        std::fs::rename(away(other), other).unwrap();
        test.input(Input::Key(Key::Rescan));
        test.until_shown(one);
        // Both are known to be away.
        std::fs::rename(other, away(other)).unwrap();
        test.input(Input::Key(Key::Rescan));
        test.until("both are away", |t| offline(t) == 2);
        let one = next(&mut test);
        test.give_it_time();
        std::fs::rename(away(other), other).unwrap();
        test.until("one is back", |t| offline(t) == 1);
        test.until_shown(one);
        std::fs::rename(away(gone), gone).unwrap();
        test.until("both are back", |t| offline(t) == 0);
        let one = next(&mut test);
        test.until_shown(one);
    }
}

#[test]
fn a_new_version_is_only_looked_for_if_the_user_wants_it() {
    const UPDATES: u64 = 1766;
    const UPDATE: u64 = 1767;
    let Some(mut test) = Test::new() else { return };
    assert!(!test.shared.preferences().updates, "off at first");
    for kind in [Touch, Mouse] {
        test.tap_control(kind, SETTINGS);
        test.turn_to(UPDATES);
        test.tap_control(kind, UPDATES);
        assert!(test.shared.preferences().updates);
        test.tap_control(kind, UPDATES);
        assert!(!test.shared.preferences().updates);
        // Without a program that can be replaced, as in tests, nothing is asked.
        test.tap_control(kind, UPDATE);
        test.give_it_time();
        assert!(test.titles().is_empty() && test.viewer.take_actions().is_empty());
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
}
