use super::*;
use memories_reading::{sample::Colors, Error, Line, Picture, Reader};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Counts how many pictures were read.
struct Counting(Arc<AtomicUsize>);

impl Reader for Counting {
    fn id(&self) -> &'static str {
        Colors.id()
    }

    fn read(&self, picture: Picture) -> Result<Vec<Line>, Error> {
        let lines = Colors.read(picture);
        self.0.fetch_add(1, Relaxed);
        lines
    }
}

/// Text is found, marked where it is, and copied.
#[test]
fn words_in_photos_are_marked_and_copied() {
    use memories_reading::sample::WORDS;
    const TEXTS: u64 = 1665;
    const FORGET_TEXTS: u64 = 1667;
    const RECOGNIZE_AGAIN: u64 = 1675;
    const COPY_TEXT: u64 = 1736;
    let write = |photos: &Path| {
        let (red, green, gray) = ([200, 0, 0], [0, 200, 0], [90, 90, 90]);
        write_faces(&photos.join("0.png"), &[gray, red]);
        write_faces(&photos.join("1.png"), &[green, gray]);
        write_faces(&photos.join("2.png"), &[gray, gray]);
    };
    let count = Arc::new(AtomicUsize::new(0));
    let start = |dir: &Path| {
        let count = count.clone();
        let reader: memories_engine::OpenReader =
            Arc::new(move |_| Ok(Box::new(Counting(count.clone()))));
        Engine::with_reader(dir.join("data"), reader, Arc::new(|| {}))
    };
    let Some(mut test) = Test::with_photos(SIZE, 3, write, start) else {
        return;
    };
    let library = |test: &mut Test, kind| {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.tap_control(kind, SETTINGS);
        test.rest();
        // The tab of the library.
        test.tap_control(kind, 82);
        test.rest();
    };
    for kind in [Mouse, Touch] {
        library(&mut test, kind);
        assert!(!test.there(FORGET_TEXTS));
        test.picture("recognition");
        test.tap_control(kind, TEXTS);
        test.until("the texts", |t| t.viewer.scene().words.read == 3);
        assert_eq!(test.viewer.scene().words.pages.len(), 2);
        test.input(Input::Key(Key::Escape));
        test.rest();
        test.shared.search("text:hotel");
        test.until("one of them", |t| {
            t.viewer.scene().base.len() == 1 && !t.viewer.scene().search.is_empty()
        });
        test.rest();
        test.open(0);
        test.input(Input::Key(Key::Enter));
        test.rest();
        // The word is in the right half, at half of the height.
        let photo = test.viewer.scene().base[0];
        let zoom = (test.viewer.view().zoom * test.viewer.photo_swell(0)) as f32;
        let [x, y] = test.viewer.photo_position(0);
        let bytes = test.bytes();
        let color = |u: f32, v: f32| {
            let x = x + (u - 0.5) * photo.width * zoom;
            let y = y + (v - 0.5) * photo.height * zoom;
            let at = 4 * (y as usize * SIZE[0] as usize + x as usize);
            [bytes[at], bytes[at + 1], bytes[at + 2]]
        };
        let (marked, beside) = (color(0.75, 0.5), color(0.75, 0.3));
        assert!(marked[1] > 60 && beside[1] < 40, "{marked:?} {beside:?}");
        let at = test.viewer.photo_position(0);
        test.menu(kind, at);
        test.viewer.take_actions();
        test.tap_control(kind, COPY_TEXT);
        let copied = Action::Copy(WORDS[0].into());
        assert_eq!(test.viewer.take_actions(), [copied]);
        test.rest();
        test.shared.search("");
        test.until("all", |t| t.viewer.scene().base.len() == 3);
        library(&mut test, kind);
        test.tap_control(kind, RECOGNIZE_AGAIN);
        test.rest();
        assert!(test.viewer.has_question(), "it takes long");
        let before = count.load(Relaxed);
        test.tap_control(kind, ROWS + 1);
        // That nothing is read for a moment may pass between two looks.
        test.until("it is read again", |_| count.load(Relaxed) >= before + 3);
        test.until("all of it", |t| t.viewer.scene().words.read == 3);
        test.input(Input::Key(Key::Escape));
        test.rest();
        library(&mut test, kind);
        test.tap_control(kind, FORGET_TEXTS);
        test.rest();
        assert!(test.viewer.has_question());
        test.tap_control(kind, ROWS + 1);
        test.until("nothing", |t| {
            t.viewer.scene().words.read == 0 && !t.shared.preferences().texts
        });
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
}

/// The user chooses which graphics card draws, and which ones compute.
#[test]
fn how_frames_are_shown_is_chosen_in_the_settings() {
    const FRAMES: u64 = 4370;
    let Some(mut test) = Test::new() else { return };
    let now = |t: &Test| {
        let frames = t.shared.preferences().frames;
        [frames.vsync, frames.triple, frames.low_latency]
    };
    assert_eq!(now(&test), [true, false, false]);
    for kind in [Mouse, Touch] {
        test.tap_control(kind, SETTINGS);
        test.tap_control(kind, FRAMES + 1);
        assert_eq!(now(&test), [true, true, false]);
        // Three pictures cannot be fewer at the same time.
        assert!(!test.there(FRAMES + 2));
        test.tap_control(kind, FRAMES + 1);
        test.tap_control(kind, FRAMES + 2);
        test.tap_control(kind, FRAMES);
        assert_eq!(now(&test), [false, false, true]);
        assert!(!test.there(FRAMES + 1), "only with VSync");
        test.tap_control(kind, FRAMES);
        test.tap_control(kind, FRAMES + 2);
        assert_eq!(now(&test), [true, false, false]);
        test.tap_control(kind, CLOSE);
    }
    // What cannot be done cannot be chosen.
    test.shared.set_frame_modes([false; 2]);
    test.tap_control(Mouse, SETTINGS);
    test.reveal(FRAMES + 2);
    assert!(!test.there(FRAMES) && !test.there(FRAMES + 1));
}

#[test]
fn the_screen_stays_on_if_the_user_wants_it() {
    const SCREEN_ON: u64 = 4376;
    const ALWAYS: u64 = 4377;
    let Some(mut test) = Test::new() else { return };
    let mut on = test.shared.preferences().screen_on;
    for kind in [Mouse, Touch] {
        test.tap_control(kind, SETTINGS);
        test.tap_control(kind, SCREEN_ON);
        on = !on;
        assert_eq!(test.shared.preferences().screen_on, on);
        test.tap_control(kind, ALWAYS);
        assert!(test.shared.preferences().screen_always_on);
        assert!(!test.there(SCREEN_ON), "always is also during work");
        test.tap_control(kind, ALWAYS);
        assert!(!test.shared.preferences().screen_always_on);
        assert_eq!(test.shared.preferences().screen_on, on);
        test.tap_control(kind, CLOSE);
    }
}

#[test]
fn graphics_cards_are_chosen_in_the_settings() {
    const DRAWING: u64 = 1 << 24;
    const COMPUTING: u64 = DRAWING + 1000;
    const DIALOG_BUTTONS: u64 = 3010;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let card = |key: &str, name: &str, software| memories_engine::Card {
        key: key.into(),
        name: name.into(),
        software,
    };
    let cards = vec![
        card("1:1", "Large one", false),
        card("1:1 #2", "Large one", false),
        card("2:1", "Small one", false),
        card("3:0", "Pretended one", true),
    ];
    test.shared.set_cards(cards);
    for kind in [Mouse, Touch] {
        test.tap_control(kind, SETTINGS);
        test.rest();
        assert_eq!(test.shared.drawing_gpu(), Some(""));
        test.tap_control(kind, DRAWING);
        test.reveal(DRAWING + 3);
        // Automatic, and those that are real.
        assert!(!test.there(DRAWING + 5));
        test.tap_control(kind, DRAWING + 3);
        test.rest();
        // The present one draws until then.
        assert!(test.viewer.take_actions().is_empty());
        test.tap_control(kind, DIALOG_BUTTONS);
        assert!(test.viewer.take_actions().is_empty(), "later");
        test.rest();
        assert_eq!(test.shared.drawing_gpu(), Some("1:1 #2"));
        assert!(!test.there(DRAWING + 1), "the list is closed again");
        test.tap_control(kind, COMPUTING);
        test.tap_control(kind, COMPUTING + 2);
        assert_eq!(test.shared.preferences().spared_gpus, ["1:1", "2:1"]);
        assert!(
            !test.there(COMPUTING + 3),
            "the software cannot be turned off"
        );
        test.picture("cards");
        test.tap_control(kind, COMPUTING);
        test.tap_control(kind, COMPUTING + 2);
        assert!(test.shared.preferences().spared_gpus.is_empty());
        test.tap_control(kind, DRAWING);
        test.tap_control(kind, DRAWING + 1);
        test.rest();
        test.tap_control(kind, DIALOG_BUTTONS + 1);
        assert_eq!(test.viewer.take_actions(), [Action::StartAgain]);
        test.rest();
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
}

/// macOS names the key Cmd.
pub(crate) const SEARCH_NAME: &str = if cfg!(target_os = "macos") {
    "Search and group (Cmd + F)"
} else {
    "Search and group (Ctrl + F)"
};

/// Icons do not say everything, so the name of a button shows once the mouse rests on it, or a
/// finger stays on it.
#[test]
fn a_button_tells_its_name() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let search = test.center(1100);
    test.input(Input::Move(Mouse, 0, search));
    test.frame();
    test.frame();
    assert_eq!(test.viewer.shown_name(), None, "not while the mouse passes");
    test.rest();
    assert_eq!(test.viewer.shown_name(), Some(SEARCH_NAME));
    test.picture("name");
    let settings = test.center(SETTINGS);
    test.input(Input::Move(Mouse, 0, settings));
    test.rest();
    assert_eq!(test.viewer.shown_name(), Some("Settings (,)"));
    test.input(Input::Move(Mouse, 0, [400.0, 590.0]));
    test.rest();
    assert_eq!(test.viewer.shown_name(), None);
    // Each button above the photos has a key, which does the same.
    for (id, name, key) in memories_ui::TOOLBAR {
        let Some(rect) = test.viewer.target_rect(id.0) else {
            continue;
        };
        test.input(Input::Move(Mouse, 0, rect.center()));
        test.rest();
        let shown = test.viewer.shown_name().unwrap();
        assert!(shown.starts_with(name) && shown.ends_with(')'), "{shown}");
        if key == Key::Import {
            test.viewer.take_actions();
            // Both ask where the photos come from, and nothing else yet.
            for press in [true, false] {
                match press {
                    true => test.tap(Mouse, rect.center()),
                    false => test.input(Input::Key(key)),
                }
                test.rest();
                assert!(test.viewer.has_popup());
                assert!(test.viewer.take_actions().is_empty());
                test.input(Input::Key(Key::Escape));
                test.rest();
                assert!(!test.viewer.has_popup());
            }
        }
    }
    test.input(Input::Move(Mouse, 0, [400.0, 590.0]));
    test.rest();
    test.input(Input::Down(Touch, 7, search));
    for _ in 0..60 {
        test.frame();
    }
    assert_eq!(test.viewer.shown_name(), Some(SEARCH_NAME));
    test.input(Input::Cancel);
    test.rest();
    assert_eq!(test.viewer.shown_name(), None);
}

/// Rectangle, brush and whole groups, from the buttons below the one for choosing, and Shift
/// and Control as in other programs.
#[test]
fn photos_are_chosen_in_several_ways() {
    const WAYS: u64 = 4320;
    const MINUS: u64 = 4324;
    const ALL: u64 = 4325;
    const INVERT: u64 = 4326;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let count = |t: &Test| t.viewer.chosen().len();
    let drag = |t: &mut Test, kind, from: Point, to: Point| {
        t.input(Input::Down(kind, 7, from));
        for step in 1..=20 {
            let at = |i: usize| from[i] + (to[i] - from[i]) * step as f32 / 20.0;
            t.input(Input::Move(kind, 7, [at(0), at(1)]));
            t.frame();
        }
        t.input(Input::Up(kind, 7, to));
        t.rest();
    };
    let keys = |t: &mut Test, shift, control| t.input(Input::Modifiers { shift, control });
    let around = |t: &Test, i: usize| {
        let [x, y] = t.viewer.photo_position(i);
        ([x - 9.0, y - 9.0], [x + 9.0, y + 9.0])
    };
    // Not behind the buttons, nor behind the numbers at the bottom.
    let free: Vec<usize> = (0..9)
        .filter(|i| {
            let [x, y] = test.viewer.photo_position(*i);
            x > 200.0 && (140.0..480.0).contains(&y)
        })
        .collect();
    let [a, b, c, ..] = free[..] else {
        panic!("{free:?}")
    };
    for kind in [Touch, Mouse] {
        assert!(!test.there(WAYS));
        test.tap_control(kind, SELECT);
        test.tap_control(kind, WAYS + 1);
        let view = test.viewer.view();
        for (photo, expected) in [(a, 1), (b, if kind == Touch { 2 } else { 1 })] {
            let (from, to) = around(&test, photo);
            drag(&mut test, kind, from, to);
            // A finger adds. The mouse begins anew, as everywhere.
            assert_eq!(count(&test), expected, "{kind:?}");
        }
        assert_eq!(test.viewer.view(), view);
        test.tap_control(kind, ALL);
        assert_eq!(count(&test), 9);
        test.tap_control(kind, MINUS);
        let (from, to) = around(&test, a);
        drag(&mut test, kind, from, to);
        assert_eq!(count(&test), 8);
        test.tap_control(kind, MINUS);
        test.tap_control(kind, INVERT);
        let first = test.viewer.scene().photo_id(a);
        assert_eq!(test.viewer.chosen(), [first]);
        // The brush goes over two of them.
        test.tap_control(kind, INVERT);
        test.tap_control(kind, INVERT);
        test.tap_control(kind, WAYS + 2);
        let (from, to) = (test.viewer.photo_position(b), test.viewer.photo_position(c));
        test.picture("ways");
        drag(&mut test, kind, from, to);
        let chosen = test.viewer.chosen();
        for photo in [b, c] {
            assert!(chosen.contains(&test.viewer.scene().photo_id(photo)));
        }
        // One tap takes the whole day, and another one takes it away.
        test.tap_control(kind, INVERT);
        test.tap_control(kind, WAYS + 3);
        let at = test.viewer.photo_position(a);
        test.tap(kind, at);
        assert_eq!(count(&test), 9);
        test.tap(kind, at);
        assert_eq!(count(&test), 0);
        test.tap_control(kind, WAYS);
        test.tap_control(kind, SELECT);
        test.rest();
        assert!(!test.there(WAYS));
    }
    // With keys, without the buttons.
    let tap = |t: &mut Test, i: usize| {
        let at = t.viewer.photo_position(i);
        t.tap(Mouse, at);
    };
    tap(&mut test, a);
    keys(&mut test, false, true);
    tap(&mut test, b);
    assert_eq!(count(&test), 2, "the one before belongs to it");
    tap(&mut test, b);
    assert_eq!(count(&test), 1);
    keys(&mut test, true, false);
    let (from, to) = around(&test, c);
    drag(&mut test, Mouse, from, [to[0], to[1]]);
    keys(&mut test, false, false);
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert_eq!(count(&test), 0);
    test.input(Input::Key(Key::Escape));
    tap(&mut test, 2);
    keys(&mut test, true, false);
    tap(&mut test, 6);
    assert_eq!(count(&test), 5, "all from one to the other");
    keys(&mut test, false, true);
    let near = |t: &Test, i: usize| around(t, i);
    let (from, to) = near(&test, 4);
    drag(&mut test, Mouse, from, to);
    assert!(count(&test) < 5);
    keys(&mut test, false, false);
    test.input(Input::Key(Key::SelectAll));
    assert_eq!(count(&test), 9);
    test.input(Input::Key(Key::Invert));
    assert_eq!(count(&test), 0);
}

/// Turned on for the first time, the button for people says what is missing. Nothing is
/// downloaded before the user presses the button for that.
#[test]
fn the_button_for_people_offers_the_model() {
    const PERSON: u64 = 4327;
    const FETCH: u64 = 1916;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    assert!(!test.there(PERSON));
    let mut new = test.shared.preferences().clone();
    new.people = true;
    test.shared.change_preferences(new);
    for kind in [Mouse, Touch] {
        test.rest();
        test.tap_control(kind, PERSON);
        test.until("the offer", |t| t.there(FETCH));
        test.rest();
        test.picture("beginning");
        test.input(Input::Key(Key::Escape));
        test.rest();
        assert!(!test.there(FETCH));
    }
}

#[test]
fn a_file_can_be_gone_to_and_zooming_closes_the_menu() {
    /// From menu.rs in `ui`.
    const GO_TO_FILE: u64 = 1739;
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(4);
    test.input(Input::Secondary(at));
    test.rest();
    test.tap_control(Mouse, GO_TO_FILE);
    let start = Instant::now();
    let shown = loop {
        match test.viewer.take_actions().pop() {
            Some(Action::ShowFile(path)) => break path,
            Some(other) => panic!("{other:?}"),
            None => test.frame(),
        };
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(1));
    };
    assert!(shown.is_file(), "{shown:?}");
    let folder = shown.parent().unwrap().to_string_lossy().into_owned();
    let file = shown.to_string_lossy().into_owned();
    for (kind, id, wanted) in [(Mouse, 1718, file), (Touch, 1719, folder)] {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.input(Input::Secondary(test.viewer.photo_position(4)));
        test.rest();
        test.tap_control(kind, id);
        let start = Instant::now();
        let text = loop {
            match test.viewer.take_actions().pop() {
                Some(Action::Copy(text)) => break text,
                Some(other) => panic!("{other:?}"),
                None => test.frame(),
            };
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(text, wanted);
    }
    let zooms = [
        Input::Wheel(at, 1.0),
        Input::Magnify(at, 1.2),
        Input::Key(Key::Plus),
        Input::Key(Key::Minus),
    ];
    for zoom in zooms {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.input(Input::Secondary(test.viewer.photo_position(4)));
        test.rest();
        assert!(test.there(GO_TO_FILE));
        test.input(zoom);
        test.rest();
        assert!(!test.there(GO_TO_FILE), "it is closed");
    }
}

#[test]
fn a_search_that_is_chosen_again_counts_again() {
    let Some(mut test) = Test::new() else { return };
    // With a term that finds something, typed and confirmed once.
    test.input(Input::Key(Key::Search));
    test.input(Input::Text("is:landscape".into()));
    test.rest();
    test.input(Input::Key(Key::Enter));
    test.rest();
    for times in 2..4 {
        test.input(Input::Key(Key::Search));
        test.until("the history", |t| {
            let first = t.viewer.examples().first();
            first.is_some_and(|e| e.times == times - 1)
        });
        test.rest();
        // The first row is the last search.
        test.tap_control(Mouse, ROWS);
        test.rest();
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
    test.input(Input::Key(Key::Search));
    test.until("three times", |t| {
        t.viewer.examples().first().is_some_and(|e| e.times == 3)
    });
}

#[test]
fn identical_devices_get_names_and_a_photo_has_one() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(0);
    let named = |t: &Test, name: &str| {
        let fields = &t.viewer.scene().snapshot.fields;
        let mut all = fields.values.iter();
        all.any(|value| value.name == name && value.photos[..] == [photo])
    };
    for name in ["Anna's iPhone", "Ben's iPhone"] {
        test.menu(Mouse, test.viewer.photo_position(0));
        test.edit_line(Mouse, DEVICE_LINE);
        test.input(Input::Text(name.into()));
        test.input(Input::Key(Key::Enter));
        test.until("the name", |t| named(t, name));
        test.rest();
        assert_eq!(test.viewer.metadata_lines()[1], name);
        test.tap_control(Mouse, METADATA_CLOSE);
    }
    assert!(!named(&test, "Anna's iPhone"), "one name for each photo");
}

#[test]
fn the_time_of_chosen_photos_is_corrected_from_their_menu() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(0);
    let taken = |t: &Test| {
        let photos = &t.viewer.scene().snapshot.photos;
        photos.taken[photos.position(photo).unwrap()]
    };
    let correct = |test: &mut Test, text: &str| {
        test.input(Input::Key(Key::SelectAll));
        test.rest();
        test.menu(Mouse, test.viewer.photo_position(0));
        test.edit_line(Mouse, TAKEN_LINE);
        test.input(Input::Text(text.into()));
        test.input(Input::Key(Key::Enter));
    };
    // These have no date yet, so they get one first.
    correct(&mut test, "2000-01-01 10:00");
    test.until("a date", |t| taken(t) != memories_engine::NO_DATE);
    test.rest();
    // The window, then the choosing.
    for _ in 0..2 {
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
    let old = taken(&test);
    correct(&mut test, "+2h");
    test.until("two hours later", |t| taken(t) == old + 7200);
    // Writing it into the files asks first, and nothing is written by itself.
    let read = |t: &Test| std::fs::read(t.photos.join("4.jpg")).unwrap();
    let before = read(&test);
    for _ in 0..2 {
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
    test.input(Input::Key(Key::SelectAll));
    test.rest();
    test.menu(Mouse, test.viewer.photo_position(0));
    test.tap_control(Mouse, 1792);
    assert!(test.viewer.has_question());
    test.input(Input::Key(Key::Enter));
    test.rest();
    assert!(!test.viewer.has_question());
    assert_eq!(read(&test), before);
}

#[test]
fn a_click_beside_the_chosen_photos_lets_them_go() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    // The place that is farthest from all photos and on none of the controls.
    let places: Vec<Point> = (0..9).map(|i| test.viewer.photo_position(i)).collect();
    let away = |at: &Point| {
        let far = places.iter().map(|p| (p[0] - at[0]).hypot(p[1] - at[1]));
        far.fold(f32::MAX, f32::min)
    };
    let grid = (2..30).flat_map(|x| (6..22).map(move |y| [x as f32 * 25.0, y as f32 * 25.0]));
    let free = grid.filter(|at| !test.viewer.is_over_interface(*at));
    let beside = free.max_by(|a, b| away(a).total_cmp(&away(b))).unwrap();
    let choose = |t: &mut Test| {
        t.input(Input::Key(Key::SelectAll));
        t.rest();
        assert_eq!(t.viewer.chosen().len(), 9);
    };
    for kind in [Mouse, Touch] {
        choose(&mut test);
        let view = test.viewer.view();
        test.tap(kind, beside);
        assert_eq!(test.viewer.chosen(), [], "{kind:?}");
        assert_eq!(test.viewer.view(), view, "and nothing else happens");
    }
    // While choosing, the mouse begins anew with another photo. A finger adds it.
    test.input(Input::Key(Key::Select));
    let first = test.viewer.photo_position(0);
    let second = test.viewer.photo_position(4);
    test.tap(Mouse, first);
    test.tap(Mouse, second);
    assert_eq!(test.viewer.chosen(), [test.viewer.scene().photo_id(4)]);
    test.tap(Touch, first);
    assert_eq!(test.viewer.chosen().len(), 2);
    test.tap(Touch, beside);
    assert_eq!(test.viewer.chosen(), []);
}
