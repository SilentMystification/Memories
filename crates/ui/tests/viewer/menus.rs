use super::*;
use crate::slideshow::{SLIDE_BACK, SLIDE_NEXT, SLIDE_PAUSE};

/// Identifiers from menu.rs, for a photo inside a group.
pub(crate) const MENU_PHOTO: u64 = 910;
pub(crate) const MENU_PHOTO_WINDOW: u64 = 911;
pub(crate) const MENU_DETAILS: u64 = 912;
pub(crate) const MENU_GROUP_WINDOW: u64 = 914;

#[test]
fn right_click_and_long_press_open_the_same_menu() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(2);
    let view = test.viewer.view();
    let mut menus = Vec::new();
    for touch in [false, true] {
        if touch {
            test.input(Input::Down(Touch, 1, at));
            test.now += 0.6;
            test.frame();
            // A finger never rests completely.
            test.input(Input::Move(Touch, 1, [at[0] + 1.0, at[1]]));
            // Lifting the finger is neither a tap nor a choice.
            test.input(Input::Up(Touch, 1, at));
        } else {
            test.input(Input::Secondary(at));
        }
        test.frame();
        let entry = |id| {
            let rect = test.viewer.target_rect(id);
            rect.unwrap_or_else(|| panic!("{id} is not in the menu, {touch}"))
        };
        menus.push([MENU_PHOTO, MENU_DETAILS, MENU_GROUP_WINDOW].map(entry));
        assert_eq!(test.viewer.focused(), None);
        assert_eq!(test.viewer.view(), view);
        // A tap beside the menu closes it and does nothing else.
        test.tap(Touch, [60.0, 100.0]);
        assert!(test.viewer.target_rect(MENU_PHOTO).is_none());
        assert_eq!(test.viewer.view(), view);
    }
    assert_eq!(menus[0], menus[1]);

    // It appears gradually, but can be used from its first frame.
    test.input(Input::Secondary(at));
    assert!(test.frame(), "it starts to open");
    let entry = test.center(MENU_PHOTO);
    test.input(Input::Down(Mouse, 7, entry));
    test.input(Input::Up(Mouse, 7, entry));
    test.frame();
    assert_eq!(test.viewer.focused(), Some(2));
    test.input(Input::Key(Key::Escape));
    test.input(Input::Key(Key::Home));
    test.rest();

    test.input(Input::Secondary(at));
    test.frame();
    // Not `tap`, which waits until the message is gone.
    let entry = test.center(MENU_DETAILS);
    test.input(Input::Down(Touch, 7, entry));
    test.input(Input::Up(Touch, 7, entry));
    test.until("the path", |t| {
        t.viewer.message().is_some_and(|text| text.contains(".jpg"))
    });
    assert!(test.viewer.message().unwrap().contains("900 × 600"));
}

#[test]
fn photos_and_groups_open_in_windows_of_their_own() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(2);
    let photo = test.viewer.scene().photo_id(2);
    for (entry, count) in [(MENU_PHOTO_WINDOW, 9), (MENU_GROUP_WINDOW, 9)] {
        test.input(Input::Secondary(at));
        test.frame();
        let position = test.center(entry);
        test.input(Input::Down(Mouse, 7, position));
        test.input(Input::Up(Mouse, 7, position));
        test.frame();
        let actions = test.viewer.take_actions();
        let [Action::OpenWindow(id, title)] = &actions[..] else {
            panic!("expected a new window, not {actions:?}");
        };
        assert!(!title.is_empty());
        let size = SIZE.map(|side| side as f32);
        let window = Viewer::with_id(&test.shared, *id, size, 1.0);
        test.windows.push(window);
        test.until("the window", |t| {
            t.windows.last().unwrap().scene().base.len() == count
        });
    }
    test.rest();
    let open = |own: &Viewer| own.focused().map(|index| own.scene().photo_id(index));
    // A group begins with one photo as well, and the arrow keys go through the others.
    let group = &mut test.windows[1];
    let first = open(group);
    assert!(first.is_some() && group.target_rect(SETTINGS).is_none());
    group.input(&mut test.shared, Input::Key(Key::Right));
    test.rest();
    let second = open(&test.windows[1]);
    assert!(second.is_some() && second != first);
    test.windows[1].input(&mut test.shared, Input::Key(Key::Left));
    test.rest();
    assert_eq!(open(&test.windows[1]), first);
    let single = &mut test.windows[0];
    // It fills the window at once, with the others behind it, and has no controls of the library.
    assert_eq!(open(single), Some(photo));
    assert!(single.target_rect(SETTINGS).is_none());
    // The controls are those of a slideshow, which begins here and leaves the photo that it has
    // come to.
    let press = |test: &mut Test, id: u64| {
        let single = &mut test.windows[0];
        single.input(&mut test.shared, Input::Move(Mouse, 7, [300.0, 200.0]));
        test.step = 0.05;
        for _ in 0..20 {
            test.frame();
        }
        let single = &mut test.windows[0];
        let at = single.target_rect(id).unwrap().center();
        single.input(&mut test.shared, Input::Down(Mouse, 7, at));
        single.input(&mut test.shared, Input::Up(Mouse, 7, at));
        for _ in 0..20 {
            test.frame();
        }
    };
    press(&mut test, SLIDE_PAUSE);
    assert_eq!(test.windows[0].slide(), Some(photo));
    press(&mut test, SLIDE_NEXT);
    let next = test.windows[0].slide();
    assert!(next.is_some() && next != Some(photo));
    press(&mut test, SLIDE_PAUSE);
    assert_eq!(
        (test.windows[0].slide(), open(&test.windows[0])),
        (None, next)
    );
    press(&mut test, SLIDE_BACK);
    assert_eq!(open(&test.windows[0]), Some(photo));
    test.step = 1.0 / 1000.0;
    let single = &mut test.windows[0];
    // The menu of the photo is there wherever one clicks, also beside it.
    single.input(&mut test.shared, Input::Secondary([1.0, 1.0]));
    test.rest();
    let single = &mut test.windows[0];
    assert!(single.target_rect(ASSIGN_PHOTO).is_some());
    single.input(&mut test.shared, Input::Key(Key::Escape));
    test.rest();
    let single = &mut test.windows[0];
    // Escape goes out to the others, and then closes it.
    single.input(&mut test.shared, Input::Key(Key::Escape));
    test.rest();
    let single = &mut test.windows[0];
    assert!(single.focused().is_none() && single.take_actions().is_empty());
    single.input(&mut test.shared, Input::Key(Key::Escape));
    assert_eq!(single.take_actions(), [Action::CloseWindow]);
    let closed = test.windows.remove(0);
    test.shared.close(&closed);
    test.rest();
    assert_eq!(test.viewer.scene().base.len(), 9);
}

#[test]
fn an_open_menu_survives_changes_of_the_library() {
    let Some(mut test) = Test::with_files() else {
        return;
    };
    let photo = test.viewer.scene().photo_id(5);
    let at = test.viewer.photo_position(5);
    test.input(Input::Secondary(at));
    test.rest();
    // Older than all others, so every index changes.
    let older = jpeg(&JpegSpec {
        seed: 50,
        ..Default::default()
    });
    std::fs::write(test.photos.join("older.jpg"), older).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the new photo", |t| t.viewer.scene().base.len() == 10);
    let entry = test.center(MENU_PHOTO);
    test.input(Input::Down(Mouse, 7, entry));
    test.input(Input::Up(Mouse, 7, entry));
    test.frame();
    let opened = test.viewer.focused().expect("the menu still works");
    assert_eq!(test.viewer.scene().photo_id(opened), photo);

    // If the photo itself disappears, so does the menu.
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.input(Input::Secondary(test.viewer.photo_position(opened)));
    test.rest();
    assert!(test.viewer.target_rect(MENU_PHOTO).is_some());
    for entry in std::fs::read_dir(&test.photos).unwrap() {
        let path = entry.unwrap().path();
        if !path.ends_with("older.jpg") {
            std::fs::remove_file(path).unwrap();
        }
    }
    test.input(Input::Key(Key::Rescan));
    test.until("the change", |t| t.viewer.scene().base.len() == 1);
    test.rest();
    assert!(test.viewer.target_rect(MENU_PHOTO).is_none());
}

#[test]
fn notices_can_be_closed_with_fingers_mouse_and_keys() {
    let Some(mut test) = Test::new() else { return };
    let before = test.viewer.view();
    for (id, kind) in [(1, Some(Touch)), (2, Some(Mouse)), (3, None)] {
        test.shared.report_problem(&format!("Problem {id}"));
        test.rest();
        assert_eq!(test.titles(), ["Something went wrong"]);
        // A tap on the card itself does not reach the photos behind it.
        let card = test.card();
        let [x, y] = test.center(card);
        test.tap(Touch, [x - 150.0, y]);
        assert_eq!(test.titles().len(), 1);
        match kind {
            Some(kind) => test.tap(kind, [x, y]),
            None => {
                test.tab_to(card);
                test.input(Input::Key(Key::Enter));
                test.rest();
            }
        }
        assert!(test.titles().is_empty(), "{kind:?}");
        assert!(test.viewer.target_rect(card).is_none());
    }
    assert_eq!(test.viewer.view(), before);
}

#[test]
fn a_notice_can_be_silenced_and_brought_back() {
    let Some(mut test) = Test::new() else { return };
    test.shared.report_problem("The disk is full");
    test.rest();
    let card = test.card();
    // The switch alone does nothing yet, and can be switched back.
    test.tap_control(Touch, card + SILENCE);
    test.tap_control(Touch, card + SILENCE);
    test.tap_control(Touch, card);
    test.rest();
    assert!(test.titles().is_empty() && test.shared.preferences().silenced.is_empty());
    test.shared.report_problem("The disk is full, too");
    test.rest();
    let card = test.card();
    test.tap_control(Touch, card + SILENCE);
    assert!(test.shared.preferences().silenced.is_empty());
    test.tap_control(Touch, card);
    test.rest();
    assert!(test.titles().is_empty());
    assert_eq!(
        test.shared.preferences().silenced,
        ["The disk is full, too"]
    );
    test.shared.report_problem("The disk is full, too");
    assert!(test.titles().is_empty());

    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, SHOW_HIDDEN);
    assert!(test.shared.preferences().silenced.is_empty());
    assert!(test.viewer.target_rect(SHOW_HIDDEN).is_none());
}

#[test]
fn one_window_edits_everything_about_the_chosen_photos() {
    let Some(mut test) = Test::new() else { return };
    let [first, second] = [0, 1].map(|i| test.viewer.scene().photo_id(i));
    // One of them has a note already.
    test.menu(Mouse, test.viewer.photo_position(0));
    test.edit_line(Mouse, NOTE_LINE);
    test.write("Frame it");
    test.input(Input::Key(Key::Enter));
    test.until("the note", |t| t.viewer.metadata_lines()[4] == "Frame it");
    test.rest();
    assert_eq!(test.viewer.metadata_lines()[3], "None");
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(test.viewer.metadata_lines().is_empty());

    for kind in [Mouse, Touch] {
        test.input(Input::Key(Key::SelectAll));
        test.rest();
        test.menu(kind, test.viewer.photo_position(1));
        test.tap_control(kind, METADATA);
        let lines = test.viewer.metadata_lines();
        assert!(lines[4].starts_with("Varies"), "{lines:?}");
        assert_eq!(lines[3], "None", "{lines:?}");
        test.tap_control(kind, METADATA_CLOSE);
        test.input(Input::Key(Key::Escape));
        test.rest();
    }

    // What is said for all of them is then the same.
    test.input(Input::Key(Key::SelectAll));
    test.rest();
    test.menu(Mouse, test.viewer.photo_position(1));
    test.edit_line(Mouse, NOTE_LINE);
    test.write("All of them");
    test.input(Input::Key(Key::Enter));
    test.until("one note", |t| {
        t.viewer.metadata_lines()[4] == "All of them"
    });
    let notes = &test.viewer.scene().snapshot.photos.notes;
    assert!([first, second]
        .iter()
        .all(|photo| notes.contains_key(photo)));
}

#[test]
fn a_folder_is_chosen_without_a_window_of_the_system() {
    /// From browser.rs in `ui`.
    const USE: u64 = 3402;
    const ROWS: u64 = 1 << 35;
    let Some(mut test) = Test::new() else { return };
    let top = std::env::temp_dir().join(format!("memories-chooser-{}", std::process::id()));
    for folder in ["b", "A", ".hidden"] {
        std::fs::create_dir_all(top.join(folder)).unwrap();
    }
    test.viewer
        .choose_folder(&test.shared, None, vec![top.clone()]);
    test.until("its folders are listed", |t| t.there(ROWS + 1));
    test.rest();
    assert!(!test.there(ROWS + 2), "hidden folders are left out");
    // Into the first one, "A".
    test.tap_control(Touch, ROWS);
    test.until("it is listed", |t| !t.there(ROWS));
    test.tap_control(Touch, USE);
    test.until("the folder is added", |t| {
        let folders = &t.viewer.scene().snapshot.folders;
        folders.iter().any(|folder| folder.path.ends_with("A"))
    });
    test.until("the chooser is gone", |t| !t.there(USE));

    // To import from it, such as from a memory card, is asked about first.
    let before = test.viewer.scene().snapshot.folders.len();
    test.viewer.choose_import(&test.shared, vec![top.clone()]);
    test.until("its folders are listed", |t| t.there(ROWS + 1));
    test.rest();
    test.tap_control(Touch, USE);
    test.rest();
    assert!(test.viewer.is_asked_about_files());
    assert_eq!(test.viewer.scene().snapshot.folders.len(), before);
    std::fs::remove_dir_all(&top).unwrap();
}

#[test]
fn forward_returns_to_where_going_back_began() {
    /// Closes the help.
    const CLOSE_HELP: u64 = 1111;
    let Some(mut test) = Test::new() else { return };
    let view = |t: &Test| t.viewer.view();
    let all = view(&test);
    test.input(Input::Key(Key::Fit));
    test.rest();
    let photo = view(&test);
    assert!(photo.zoom > all.zoom * 2.0);
    test.input(Input::Key(Key::Escape));
    test.rest();
    let out = view(&test);
    assert!(out.zoom < photo.zoom);
    test.input(Input::Key(Key::Forward));
    test.rest();
    // Photos drift a little, so it is not to the last digit.
    let back = view(&test);
    assert_eq!(back.zoom, photo.zoom);
    assert!(
        (back.x - photo.x).hypot(back.y - photo.y) < 0.01,
        "{back:?}, {photo:?}"
    );

    // Also what was closed, one step at a time.
    test.input(Input::Key(Key::Help));
    test.rest();
    assert!(test.there(CLOSE_HELP));
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(!test.there(CLOSE_HELP));
    test.input(Input::Key(Key::Forward));
    test.rest();
    assert!(test.there(CLOSE_HELP));

    // Going elsewhere forgets the way forward.
    test.input(Input::Key(Key::Escape));
    test.input(Input::Key(Key::Home));
    test.rest();
    test.input(Input::Key(Key::Forward));
    test.rest();
    assert_eq!(view(&test), all);
}
