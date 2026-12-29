use super::*;
use memories_testkit::Rng;
use memories_ui::Kind;

// Not the one that records the speed: a recording is one for the whole process, and other
// tests run in it at the same time.
const KEYS: &[Key] = &[
    Key::Left,
    Key::Right,
    Key::Up,
    Key::Down,
    Key::Plus,
    Key::Minus,
    Key::Fit,
    Key::Home,
    Key::Escape,
    Key::Enter,
    Key::Space,
    Key::Tab(false),
    Key::Tab(true),
    Key::Menu,
    Key::Settings,
    Key::AddFolder,
    Key::Import,
    Key::People,
    Key::Rescan,
    Key::FindDuplicates,
    Key::Remove,
    Key::Fullscreen,
    Key::Debug,
    Key::Backspace,
    Key::EraseWord,
    Key::AddToGroup,
    Key::Keywords,
    Key::Eyes,
    Key::Tilt(false),
    Key::Tilt(true),
    Key::Search,
    Key::Undo,
    Key::Redo,
    Key::Rename,
    Key::Help,
    Key::Select,
    Key::SelectAll,
    Key::Invert,
    Key::Timeline,
    Key::Turn(true),
    Key::Turn(false),
    Key::Slides,
    Key::Map,
    Key::Sort,
    Key::Edit,
    Key::CopyFile,
    Key::CopyJpeg,
    Key::PasteEdit,
    Key::Original,
    Key::Flag(true),
    Key::Flag(false),
    Key::Digit(0),
    Key::Digit(1),
    Key::Digit(5),
    Key::Digit(7),
    Key::NextTab(false),
    Key::CloseTab,
];

const WORDS: &[&str] = &[
    "a",
    "cat",
    "2024",
    "-",
    ":",
    " ",
    "shows:",
    "\u{fc}",
    "\u{1f600}",
    "\"",
    "is:raw",
];

/// Someone who does everything at once, and does not wait for anything.
struct Hand {
    random: Rng,
    /// What was done, to say it if something goes wrong.
    done: Vec<String>,
}

impl Hand {
    fn below(&mut self, n: u64) -> u64 {
        self.random.below(n)
    }

    fn point(&mut self) -> Point {
        // Sometimes outside of the window.
        [
            self.below(SIZE[0] as u64 + 100) as f32 - 50.0,
            self.below(SIZE[1] as u64 + 100) as f32 - 50.0,
        ]
    }

    /// Mostly on a control, because there is much behind them.
    fn place(&mut self, test: &Test) -> Point {
        let targets = test.viewer.targets();
        if targets.is_empty() || self.below(3) == 0 {
            return self.point();
        }
        targets[self.below(targets.len() as u64) as usize]
            .1
            .center()
    }

    fn kind(&mut self) -> PointerKind {
        [Mouse, Touch][self.below(2) as usize]
    }

    fn give(&mut self, test: &mut Test, input: Input) {
        self.done.push(format!("{input:?}"));
        test.input(input);
    }

    /// One thing that a person could do, with a few frames or none at all.
    fn act(&mut self, test: &mut Test) {
        let at = self.place(test);
        let kind = self.kind();
        let finger = self.below(3);
        match self.below(16) {
            0..=3 => {
                self.give(test, Input::Down(kind, finger, at));
                self.frames(test, 2);
                self.give(test, Input::Up(kind, finger, at));
            }
            4 => {
                // A drag, which may never end.
                self.give(test, Input::Down(kind, finger, at));
                for _ in 0..self.below(6) {
                    let to = self.point();
                    self.give(test, Input::Move(kind, finger, to));
                    self.frames(test, 1);
                }
                if self.below(4) != 0 {
                    let to = self.point();
                    self.give(test, Input::Up(kind, finger, to));
                }
            }
            5 => {
                // Two fingers, which leave in any order.
                let other = self.point();
                self.give(test, Input::Down(Touch, 1, at));
                self.give(test, Input::Down(Touch, 2, other));
                for _ in 0..self.below(4) {
                    let to = self.point();
                    let which = 1 + self.below(2);
                    self.give(test, Input::Move(Touch, which, to));
                    self.frames(test, 1);
                }
                let first = 1 + self.below(2);
                self.give(test, Input::Up(Touch, first, at));
                self.give(test, Input::Up(Touch, 3 - first, other));
            }
            6 => {
                // Held down.
                self.give(test, Input::Down(kind, finger, at));
                test.now += 0.8;
                self.frames(test, 2);
                self.give(test, Input::Up(kind, finger, at));
            }
            7 => {
                let notches = self.below(9) as f32 - 4.0;
                self.give(test, Input::Wheel(at, notches));
            }
            8 => {
                let factor = [0.2, 0.8, 1.3, 4.0][self.below(4) as usize];
                self.give(test, Input::Magnify(at, factor));
                let [x, y] = self.point();
                self.give(test, Input::Scroll(x - 400.0, y - 300.0));
            }
            9 => self.give(test, Input::Secondary(at)),
            10..=13 => {
                let key = KEYS[self.below(KEYS.len() as u64) as usize];
                self.give(test, Input::Key(key));
            }
            14 => {
                let (shift, control) = (self.below(2) == 0, self.below(2) == 0);
                self.give(test, Input::Modifiers { shift, control });
                if test.viewer.wants_text() {
                    let word = WORDS[self.below(WORDS.len() as u64) as usize];
                    self.give(test, Input::Text(word.into()));
                }
            }
            _ => self.give(test, Input::Cancel),
        }
        let frames = self.below(4);
        self.frames(test, frames);
    }

    fn frames(&mut self, test: &mut Test, count: u64) {
        for _ in 0..count {
            // Time runs unevenly, as on a busy computer.
            test.step = [0.0, 1.0 / 240.0, 1.0 / 60.0, 0.1, 0.7][self.below(5) as usize];
            test.frame();
        }
        test.step = 1.0 / 60.0;
    }

    /// What happens beside the user: files come and go, and windows are opened and closed.
    fn disturb(&mut self, test: &mut Test) {
        let which = self.below(4);
        std::fs::create_dir_all(&test.photos).unwrap();
        let file = test.photos.join(format!("new-{which}.jpg"));
        // Now and then all photos are gone at once, while something is open.
        if self.below(8) == 0 {
            let folders: Vec<_> = test.shared.folders().iter().map(|f| f.id).collect();
            for folder in folders {
                test.forget(folder);
            }
            self.done.push("all folders forgotten".into());
            for _ in 0..self.below(30) {
                self.act(test);
            }
            // All of it may have been moved into one folder before.
            std::fs::create_dir_all(&test.photos).unwrap();
            test.shared.folder_picked(None, test.photos.clone());
            return;
        }
        match self.below(3) {
            0 => {
                let spec = JpegSpec {
                    width: 120,
                    height: 90,
                    seed: 100 + self.below(8),
                    ..Default::default()
                };
                // In one step, or a half of it could be read and taken for a damaged one.
                let beside = test.photos.with_file_name("being-written");
                std::fs::write(&beside, jpeg(&spec)).unwrap();
                std::fs::rename(&beside, &file).unwrap();
            }
            // Only those that came here. The others must never be lost.
            // Never the last one: all others may have been moved away, and an empty folder
            // that had photos is rightly said to be not connected.
            1 => {
                if std::fs::read_dir(&test.photos).unwrap().count() > 1 {
                    drop(std::fs::remove_file(&file));
                }
            }
            _ => {
                let size = [
                    200.0 + self.below(1400) as f32,
                    150.0 + self.below(900) as f32,
                ];
                test.viewer.resize(size, 1.0);
                self.done.push(format!("window of {size:?}"));
            }
        }
        test.input(Input::Key(Key::Rescan));
    }

    /// Does what the app does when the interface asks for it.
    fn obey(&mut self, test: &mut Test) {
        let actions = test.viewer.take_actions();
        for action in actions {
            match action {
                Action::OpenWindow(id, _) | Action::OpenSlides(id, _) => {
                    test.windows.truncate(1);
                    let size = SIZE.map(|side| side as f32);
                    test.windows
                        .push(Viewer::with_id(&test.shared, id, size, 1.0));
                }
                Action::CloseWindow => test.windows.clear(),
                _ => {}
            }
        }
        if self.below(40) == 0 {
            for mut window in test.windows.drain(..) {
                window.leave();
            }
        }
    }
}

/// Whether nothing is open over the photos.
fn is_calm(viewer: &Viewer) -> bool {
    !viewer.has_question()
        && !viewer.wants_text()
        && !viewer.has_popup()
        && viewer.chosen().is_empty()
        && viewer.sorting().is_none()
        && viewer.slides().is_none()
        && viewer.editor().is_none()
}

/// What must hold whatever was done.
fn check(test: &Test, hand: &Hand) {
    let last = || hand.done.iter().rev().take(12).collect::<Vec<_>>();
    for (id, rect) in test.viewer.targets() {
        let numbers = [rect.x, rect.y, rect.w, rect.h];
        assert!(
            numbers.iter().all(|n| n.is_finite()) && rect.w >= 0.0 && rect.h >= 0.0,
            "control {id} at {rect:?} after {:?}",
            last()
        );
    }
    // A job that failed or hangs, or a thread that is gone.
    let broken = test.shared.notices().find(|notice| {
        matches!(notice.kind, Kind::Failure | Kind::Critical)
            || notice.title.contains("Something in Memories failed")
    });
    assert_eq!(broken, None, "after {:?}", last());
}

/// The bytes of every file below a folder.
fn contents(folder: &Path, out: &mut std::collections::HashSet<Vec<u8>>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            contents(&path, out);
        } else if let Ok(bytes) = std::fs::read(&path) {
            out.insert(bytes);
        }
    }
}

fn run(seed: u64, steps: usize) {
    memories_engine::Engine::stay_offline();
    let _shared = LOG_LEVELS.read().unwrap_or_else(|all| all.into_inner());
    let Some(mut test) = Test::with(UNSEEN, true) else {
        return;
    };
    let originals: Vec<Vec<u8>> = (0..9)
        .map(|i| std::fs::read(test.photos.join(format!("{i}.jpg"))).unwrap())
        .collect();
    let mut hand = Hand {
        random: Rng(seed + from()),
        done: Vec::new(),
    };
    for step in 0..steps {
        hand.act(&mut test);
        hand.obey(&mut test);
        if hand.below(25) == 0 {
            hand.disturb(&mut test);
        }
        check(&test, &hand);
        if step % 100 != 99 {
            continue;
        }
        // From wherever this is, Escape leads back, and everything comes to rest.
        test.windows.clear();
        test.input(Input::Modifiers {
            shift: false,
            control: false,
        });
        for _ in 0..40 {
            test.input(Input::Cancel);
            // Escape would keep on editing when asked about changes.
            if test.viewer.editor().is_some() && test.viewer.has_question() {
                test.input(Input::Key(Key::Down));
                test.input(Input::Key(Key::Enter));
            } else {
                test.input(Input::Key(Key::Escape));
            }
            test.now += 1.0;
            test.frame();
            test.frame();
            if is_calm(&test.viewer) {
                break;
            }
        }
        assert!(
            is_calm(&test.viewer),
            "seed {seed}, step {step}: cannot get back. question {}, text {}, popup {}, \
             chosen {}, sorting {}, slides {}, editor {}, after {:?}",
            test.viewer.has_question(),
            test.viewer.wants_text(),
            test.viewer.has_popup(),
            test.viewer.chosen().len(),
            test.viewer.sorting().is_some(),
            test.viewer.slides().is_some(),
            test.viewer.editor().is_some(),
            hand.done.iter().rev().take(8).collect::<Vec<_>>()
        );
        test.viewer.resize(SIZE.map(|side| side as f32), 1.0);
        test.until("the work to be done", |t| t.shared.progress().is_idle());
        test.shared.dismiss_notices();
        test.rest();
        check(&test, &hand);
    }
    let mut kept = std::collections::HashSet::new();
    contents(test.photos.parent().unwrap(), &mut kept);
    for (i, original) in originals.iter().enumerate() {
        assert!(
            kept.contains(original),
            "seed {seed}: {i}.jpg was changed or lost"
        );
    }
}

/// Every key, twice in a row, and every control, where there is nothing to act on.
fn press_everything(test: &mut Test, label: &str) {
    let _shared = LOG_LEVELS.read().unwrap_or_else(|all| all.into_inner());
    let mut hand = Hand {
        random: Rng(7),
        done: vec![label.into()],
    };
    for &first in KEYS {
        for &then in KEYS {
            hand.give(test, Input::Key(first));
            hand.frames(test, 1);
            hand.give(test, Input::Key(then));
            hand.frames(test, 1);
            hand.obey(test);
            check(test, &hand);
            test.windows.clear();
            for _ in 0..4 {
                test.input(Input::Key(Key::Escape));
                test.frame();
            }
        }
    }
    for _ in 0..600 {
        hand.act(test);
        hand.obey(test);
        check(test, &hand);
    }
}

#[test]
fn a_library_without_photos_takes_any_input() {
    memories_engine::Engine::stay_offline();
    let start = |dir: &Path| Engine::start(dir.join("data"), GpuImport::Off, Arc::new(|| {}));
    let Some(mut test) = Test::with_photos(UNSEEN, 0, |_| {}, start) else {
        return;
    };
    press_everything(&mut test, "no photos");
}

#[test]
fn a_search_that_finds_nothing_takes_any_input() {
    memories_engine::Engine::stay_offline();
    let Some(mut test) = Test::with(UNSEEN, true) else {
        return;
    };
    test.input(Input::Key(Key::Search));
    test.input(Input::Text("nothingiscalledthis".into()));
    test.input(Input::Key(Key::Enter));
    test.rest();
    press_everything(&mut test, "nothing found");
}

/// Set MEMORIES_SEED to try other hands.
fn from() -> u64 {
    let from = std::env::var("MEMORIES_SEED").ok();
    from.and_then(|from| from.parse().ok()).unwrap_or(0)
}

fn times() -> usize {
    let times = std::env::var("MEMORIES_CHAOS").ok();
    times.and_then(|times| times.parse().ok()).unwrap_or(1)
}

#[test]
fn a_wild_hand_breaks_nothing() {
    run(1, 400 * times());
}

#[test]
fn another_wild_hand_breaks_nothing() {
    run(2, 400 * times());
}

#[test]
fn a_third_wild_hand_breaks_nothing() {
    run(3, 400 * times());
}
