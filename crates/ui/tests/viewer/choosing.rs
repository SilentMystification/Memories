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
        Engine::with_reader(dir.join("data"), reader, waker())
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
    for kind in BY_TOUCH {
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

#[test]
fn the_screen_stays_on_if_the_user_wants_it() {
    const SCREEN_ON: u64 = 4376;
    const ALWAYS: u64 = 4377;
    let Some(mut test) = Test::new() else { return };
    let mut on = test.shared.preferences().screen_on;
    for kind in BY_TOUCH {
        test.tap_control(kind, SETTINGS);
        test.tap_control(kind, SCREEN_ON);
        on = !on;
        assert_eq!(test.shared.preferences().screen_on, on);
        test.tap_control(kind, ALWAYS);
        assert!(test.shared.preferences().screen_always_on);
        assert!(!test.there(SCREEN_ON), "always is also during work");
        test.tap_control(kind, ALWAYS);
        assert!(!test.shared.preferences().screen_always_on);
        on = true;
        assert!(test.shared.preferences().screen_on, "always turned it on");
        test.tap_control(kind, CLOSE);
    }
}

/// A switch for each log, and a list for how much it gets.
#[test]
fn logs_are_turned_on_and_get_what_the_user_chose() {
    use memories_log::LevelFilter::{Debug, Off};
    const LOG: u64 = 56;
    const LEVELS: u64 = 4970;
    const DEBUG: u64 = 4;
    let _alone = LOG_LEVELS.write().unwrap_or_else(|all| all.into_inner());
    let Some(mut test) = Test::with_files() else {
        return;
    };
    let before = memories_log::levels();
    memories_log::set_levels(memories_log::Levels::OFF);
    test.tap_control(Mouse, SETTINGS);
    for (kind, which) in [(Mouse, 0), (Touch, 1)] {
        let level = |t: &Test| {
            let log = t.shared.preferences().log;
            assert_eq!(log, memories_log::levels());
            [log.console, log.file][which as usize]
        };
        let (switch, list) = (LOG + which, LEVELS + 10 * which);
        test.turn_to(switch);
        assert!(!test.there(list), "a log that is off has nothing to choose");
        test.tap_control(kind, switch);
        assert_ne!(level(&test), Off);
        test.tap_control(kind, list);
        test.tap_control(kind, list + DEBUG);
        assert_eq!(level(&test), Debug);
        test.rest();
        assert!(!test.there(list + DEBUG), "the list closes");
        test.tap_control(kind, switch);
        assert_eq!(level(&test), Off);
        // It still knows what was chosen.
        test.tap_control(kind, switch);
        assert_eq!(level(&test), Debug);
    }
    memories_log::set_levels(before);
}

/// Rectangle, brush and whole groups, from the buttons below the one for choosing, and Shift
/// and Control as in other programs.
#[test]
fn photos_are_chosen_in_several_ways() {
    const WAYS: u64 = 4320;
    const MINUS: u64 = 4324;
    const ALL: u64 = 4325;
    const INVERT: u64 = 4326;
    let Some(mut test) = Test::for_pictures() else {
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
    let pick = |t: &mut Test, kind, way: u64| {
        t.tap_control(kind, SELECT);
        t.rest();
        t.tap_control(kind, way);
        t.rest();
    };
    for kind in [Touch, Mouse] {
        assert!(!test.there(WAYS));
        // The button only opens them, and a tap beside them closes them.
        test.tap_control(kind, SELECT);
        test.rest();
        assert!(test.there(WAYS));
        test.tap(kind, [790.0, 300.0]);
        test.rest();
        assert!(!test.there(WAYS) && count(&test) == 0);
        pick(&mut test, kind, WAYS + 1);
        assert!(!test.there(WAYS));
        let view = test.viewer.view();
        for (photo, expected) in [(a, 1), (b, if kind == Touch { 2 } else { 1 })] {
            let (from, to) = around(&test, photo);
            drag(&mut test, kind, from, to);
            // A finger adds. The mouse begins anew, as everywhere.
            assert_eq!(count(&test), expected, "{kind:?}");
        }
        assert_eq!(test.viewer.view(), view);
        pick(&mut test, kind, ALL);
        assert_eq!(count(&test), 9);
        pick(&mut test, kind, MINUS);
        let (from, to) = around(&test, a);
        drag(&mut test, kind, from, to);
        assert_eq!(count(&test), 8);
        pick(&mut test, kind, MINUS);
        pick(&mut test, kind, INVERT);
        let first = test.viewer.scene().photo_id(a);
        assert_eq!(test.viewer.chosen(), [first]);
        // The brush goes over two of them.
        pick(&mut test, kind, INVERT);
        pick(&mut test, kind, INVERT);
        pick(&mut test, kind, WAYS + 2);
        let (from, to) = (test.viewer.photo_position(b), test.viewer.photo_position(c));
        test.picture("ways");
        drag(&mut test, kind, from, to);
        let chosen = test.viewer.chosen();
        for photo in [b, c] {
            assert!(chosen.contains(&test.viewer.scene().photo_id(photo)));
        }
        // One tap takes the whole day, and another one takes it away.
        pick(&mut test, kind, INVERT);
        pick(&mut test, kind, WAYS + 3);
        let at = test.viewer.photo_position(a);
        test.tap(kind, at);
        assert_eq!(count(&test), 9);
        test.tap(kind, at);
        assert_eq!(count(&test), 0);
        // S goes on in the way of the last time, and the same way once more ends it.
        test.input(Input::Key(Key::Escape));
        test.input(Input::Key(Key::Select));
        test.tap(kind, at);
        assert_eq!(count(&test), 9);
        pick(&mut test, kind, WAYS + 3);
        assert_eq!(count(&test), 0);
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

#[test]
fn the_time_of_chosen_photos_is_corrected_from_their_menu() {
    let Some(mut test) = Test::with_files() else {
        return;
    };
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
