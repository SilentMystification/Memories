use super::*;

/// Identifiers from timeline.rs and toolbar.rs.
pub(crate) const TIMELINE: u64 = 1600;
pub(crate) const EARLIER: u64 = 1601;
pub(crate) const ONLY_THESE: u64 = 1603;
pub(crate) const UNMARK: u64 = 1604;
pub(crate) const TIMELINE_BUTTON: u64 = 1609;
pub(crate) const TIMELINE_SWITCH: u64 = 1610;

impl Test {
    /// More photos, each with the date and the camera.
    pub(crate) fn add_dated(&mut self, all: &[(&str, &str)]) {
        let before = self.viewer.scene().base.len();
        for (i, (taken, model)) in all.iter().enumerate() {
            let file = jpeg(&JpegSpec {
                width: 900,
                height: 600,
                seed: 1000 + (before + i) as u64,
                exif: Some(Exif {
                    make: "Test",
                    model,
                    taken,
                    orientation: 1,
                    gps: None,
                    shot: None,
                }),
                ..Default::default()
            });
            let name = format!("dated {}.jpg", before + i);
            std::fs::write(self.photos.join(name), file).unwrap();
        }
        self.input(Input::Key(Key::Rescan));
        let count = before + all.len();
        self.until("photos with dates", |t| {
            t.viewer.scene().base.len() == count && t.shared.progress().thumbs_left == 0
        });
        self.step = 0.2;
        self.shared.dismiss_notices();
        self.rest();
        self.step = 1.0 / 60.0;
        self.input(Input::Key(Key::Home));
        self.rest();
    }

    /// Two photos of May 2019, three of August 2019 and one of January 2021.
    pub(crate) fn with_months() -> Option<Self> {
        let mut test = Self::new()?;
        test.add_dated(&[
            ("2019:05:03 10:00:00", "One"),
            ("2019:05:20 10:00:00", "Two"),
            ("2019:08:01 10:00:00", "One"),
            ("2019:08:01 11:00:00", "Two"),
            ("2019:08:30 10:00:00", "One"),
            ("2021:01:01 00:10:00", "Two"),
        ]);
        Some(test)
    }

    /// The middle of a month in the bar, counted from May 2019. There are 21.
    pub(crate) fn month(&self, number: usize) -> Point {
        let bar = self.viewer.target_rect(TIMELINE).expect("the bar");
        let x = bar.x + bar.w * (number as f32 + 0.5) / 21.0;
        [x, bar.y + 10.0]
    }

    /// Photos that are drawn as strongly as ever.
    pub(crate) fn strong(&self) -> Vec<usize> {
        let count = self.viewer.scene().base.len();
        let strong = |i: &usize| self.viewer.layers(*i).iter().any(|(_, a)| *a > 0.9);
        (0..count).filter(strong).collect()
    }

    pub(crate) fn drag(&mut self, kind: PointerKind, from: Point, to: Point) {
        self.input(Input::Down(kind, 7, from));
        self.frame();
        for i in 1..=10 {
            let share = i as f32 / 10.0;
            let at = [0, 1].map(|n| from[n] + (to[n] - from[n]) * share);
            self.input(Input::Move(kind, 7, at));
            self.frame();
        }
        self.input(Input::Up(kind, 7, to));
        self.frame();
        self.now += 0.5;
        self.rest();
    }
}

pub(crate) fn taken_in(test: &Test, span: [&str; 2]) -> Vec<usize> {
    let scene = test.viewer.scene();
    let label = |i: &usize| {
        let taken = scene.snapshot.photos.taken[scene.layout.photos[*i].row as usize];
        Criterion::Month
            .date_label(Criterion::Month.key(taken, 0, memories_engine::FolderId(0)))
            .is_some_and(|month| month.as_str() >= span[0] && month.as_str() <= span[1])
    };
    (0..scene.base.len()).filter(label).collect()
}

#[test]
fn a_month_of_the_timeline_shows_its_photos() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    let timeline = &test.viewer.scene().timeline;
    assert_eq!((timeline.counts.len(), timeline.sum(0..=20)), (21, 6));
    let everything: Vec<usize> = (0..15).collect();
    for kind in [Touch, Mouse] {
        assert_eq!(test.strong(), everything);
        let home = test.viewer.view();
        let at = test.month(0);
        test.tap(kind, at);
        let may = taken_in(&test, ["2019-05", "2019-05"]);
        assert_eq!(may.len(), 2);
        let strong = test.strong();
        assert!(may.iter().all(|i| strong.contains(i)), "{strong:?}");
        assert!(strong.len() < 5, "the others are faint: {strong:?}");
        assert!(test.viewer.view().zoom > 1.2 * home.zoom, "it flew there");
        for photo in may {
            let [x, y] = test.viewer.photo_position(photo);
            assert!((0.0..800.0).contains(&x) && (0.0..600.0).contains(&y));
        }
        // Beside a month with photos.
        let at = test.month(2);
        test.tap(kind, at);
        let august = taken_in(&test, ["2019-08", "2019-08"]);
        let strong = test.strong();
        assert!(august.iter().all(|i| strong.contains(i)), "{strong:?}");
        // With a button as well, because months can be narrow.
        test.tap_control(kind, EARLIER);
        let strong = test.strong();
        assert!(!august.iter().any(|i| strong.contains(i)), "{strong:?}");
        test.tap_control(kind, UNMARK);
        test.input(Input::Key(Key::Home));
        test.rest();
    }
}

#[test]
fn both_ends_of_the_marked_time_can_be_dragged() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    for kind in [Touch, Mouse] {
        let (august, january) = (test.month(3), test.month(20));
        test.tap(kind, january);
        // From its left end back to August, and on to May.
        test.drag(kind, january, august);
        let august = test.month(3);
        let may = test.month(0);
        test.drag(kind, august, may);
        test.input(Input::Key(Key::Home));
        test.rest();
        let marked = taken_in(&test, ["2019-05", "2021-01"]);
        assert_eq!(test.strong(), marked);
        // The other end.
        let january = test.month(20);
        let august = test.month(3);
        test.drag(kind, january, august);
        test.tap_control(kind, ONLY_THESE);
        test.until("what was found", |t| t.viewer.scene().base.len() == 5);
        assert_eq!(test.viewer.scene().search.trim(), "2019-05..2019-08");
        test.rest();
        assert_eq!(test.strong().len(), 5, "nothing is marked any more");
        // The bar still has all months, and another choice replaces this one.
        let january = test.month(20);
        test.tap(kind, january);
        test.tap_control(kind, ONLY_THESE);
        test.until("the other month", |t| t.viewer.scene().base.len() == 1);
        assert_eq!(test.viewer.scene().search.trim(), "2021-01");
        test.input(Input::Key(Key::Home));
        test.input(Input::Key(Key::Escape));
        test.until("everything", |t| t.viewer.scene().base.len() == 15);
        test.rest();
    }
}

#[test]
fn dragging_over_the_timeline_goes_from_month_to_month() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    let (from, to) = (test.month(20), test.month(0));
    test.drag(Touch, from, to);
    test.input(Input::Key(Key::Home));
    test.rest();
    assert_eq!(test.strong(), taken_in(&test, ["2019-05", "2019-05"]));
}

#[test]
fn keys_do_all_that_the_timeline_can() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    test.tab_to(TIMELINE);
    let marked = |t: &mut Test| {
        let focus = t.viewer.focused_control();
        t.rest();
        assert_eq!(focus, Some(TIMELINE));
        let strong = t.strong();
        let all = [
            ["2019-05", "2019-05"],
            ["2019-08", "2019-08"],
            ["2021-01", "2021-01"],
        ];
        all.map(|span| taken_in(t, span).iter().all(|i| strong.contains(i)))
    };
    test.input(Input::Key(Key::Left));
    assert!(marked(&mut test)[2], "it begins with the latest");
    test.input(Input::Key(Key::Left));
    test.rest();
    test.input(Input::Key(Key::Left));
    assert!(marked(&mut test)[0]);
    for _ in 0..3 {
        test.input(Input::Key(Key::Plus));
    }
    assert_eq!(marked(&mut test)[..2], [true, true]);
    test.input(Input::Key(Key::Enter));
    test.until("what was found", |t| t.viewer.scene().base.len() == 5);
}

#[test]
fn the_timeline_marks_photos_whatever_they_are_grouped_by() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    for criteria in [
        vec![Criterion::Device],
        vec![Criterion::Month],
        vec![Criterion::Device, Criterion::Year],
        vec![],
    ] {
        let mut new = test.shared.preferences().clone();
        new.criteria = criteria.clone();
        test.shared.change_preferences(new);
        test.until("the grouping", |t| t.viewer.scene().criteria == criteria);
        test.rest();
        let at = test.month(3);
        test.tap(Touch, at);
        let august = taken_in(&test, ["2019-08", "2019-08"]);
        for photo in &august {
            let [x, y] = test.viewer.photo_position(*photo);
            assert!((0.0..800.0).contains(&x) && (0.0..600.0).contains(&y));
        }
        test.input(Input::Key(Key::Home));
        test.rest();
        assert_eq!(test.strong(), august, "{criteria:?}");
        test.tap_control(Touch, UNMARK);
    }
}

#[test]
fn the_timeline_can_be_hidden() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    let is_there = |t: &Test| t.viewer.target_rect(TIMELINE).is_some();
    assert!(is_there(&test));
    test.tap_control(Touch, TIMELINE_BUTTON);
    assert!(!is_there(&test));
    assert_eq!(test.shared.preferences().timeline, Some(false));
    test.input(Input::Key(Key::Timeline));
    test.rest();
    assert!(is_there(&test));
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, TIMELINE_SWITCH);
    assert!(!is_there(&test));
    // With no choice of the user, it depends on the window.
    let mut new = test.shared.preferences().clone();
    new.timeline = None;
    test.shared.change_preferences(new);
    test.input(Input::Key(Key::Settings));
    test.rest();
    assert!(is_there(&test));
    test.viewer.resize([360.0, 780.0], 1.0);
    test.rest();
    assert!(!is_there(&test));
    assert!(test.viewer.target_rect(TIMELINE_BUTTON).is_none());
    test.input(Input::Key(Key::Timeline));
    test.rest();
    assert!(
        is_there(&test),
        "also in a narrow window if the user wants it"
    );
}

#[test]
fn a_photo_that_fills_the_window_has_no_timeline() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    let photo = taken_in(&test, ["2021-01", "2021-01"])[0];
    let at = test.viewer.photo_position(photo);
    test.double_tap(Touch, at);
    assert_eq!(test.viewer.focused(), Some(photo));
    assert!(test.viewer.target_rect(TIMELINE).is_none());
    test.input(Input::Key(Key::Home));
    test.rest();
    assert!(test.viewer.target_rect(TIMELINE).is_some());
}

#[test]
fn the_timeline_fits_into_every_window() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    let mut new = test.shared.preferences().clone();
    new.timeline = Some(true);
    test.shared.change_preferences(new);
    for size in [
        [320.0, 320.0],
        [360.0, 780.0],
        [200.0, 150.0],
        [90.0, 700.0],
        [1.0, 1.0],
        [1280.0, 800.0],
        [5120.0, 720.0],
    ] {
        test.viewer.resize(size, 1.0);
        test.rest();
        test.viewer.set_tabs(&["Library", "Another", "Third"], 1);
        test.tab_to(TIMELINE);
        test.input(Input::Key(Key::Left));
        for open in [false, true] {
            if open {
                test.input(Input::Key(Key::Settings));
            }
            test.rest();
            for (id, rect) in test.viewer.targets().iter().filter(|(id, _)| *id >= 1600) {
                let hidden = rect.w <= 0.0 || rect.h <= 0.0;
                let inside = rect.x >= -0.5 && rect.x + rect.w <= size[0] + 0.5;
                let inside = inside && rect.y >= -0.5 && rect.y + rect.h <= size[1] + 0.5;
                assert!(hidden || inside, "{id} at {rect:?} in {size:?}, {open}");
            }
        }
        test.input(Input::Key(Key::Settings));
        test.viewer.set_tabs(&["Library"], 0);
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
}

/// Identifiers from notices.rs and finder.rs.
pub(crate) const SHOW: u64 = 1 << 33;
pub(crate) const ON_THIS_DAY: u64 = 1650;

#[test]
fn photos_of_this_day_in_earlier_years_are_offered_once() {
    let Some(mut test) = Test::new() else { return };
    // Some days around it count as well, so it does not matter if midnight passes.
    let today = memories_catalog::backup::today().unwrap();
    let dates: Vec<String> = (1..=4)
        .map(|years| {
            let day = Criterion::Day.date_label(today - years * 365).unwrap();
            format!("{} 10:00:00", day.replace('-', ":"))
        })
        .collect();
    let all: Vec<(&str, &str)> = dates.iter().map(|date| (date.as_str(), "One")).collect();
    for kind in [Touch, Mouse] {
        if kind == Touch {
            test.add_dated(&all);
            // It is only looked for at times, so open the search by hand here.
            test.input(Input::Key(Key::Search));
            test.rest();
            test.tap_control(kind, ON_THIS_DAY);
        } else {
            // The engine may have said it as well.
            test.quiet();
            test.shared.show_on_this_day(4);
            assert_eq!(test.titles(), ["On this day"]);
            test.rest();
            let id = test.card() + SHOW;
            test.tap_control(kind, id);
            assert!(test.titles().is_empty(), "it has done its work");
        }
        test.until("what was found", |t| t.viewer.scene().base.len() == 4);
        assert_eq!(test.viewer.scene().search.trim(), "is:onthisday");
        test.input(Input::Key(Key::Escape));
        test.input(Input::Key(Key::Escape));
        test.until("everything", |t| t.viewer.scene().base.len() == 13);
        test.rest();
    }
}

/// From menu.rs and picker.rs.
pub(crate) const PICKER_ROW: u64 = 3010;

#[test]
fn the_time_of_a_camera_is_corrected_from_the_menu() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    let times = |t: &Test| -> Vec<String> {
        let taken = &t.viewer.scene().snapshot.photos.taken;
        let known = taken.iter().filter(|t| **t != memories_engine::NO_DATE);
        let mut all: Vec<String> = known.map(|t| memories_engine::time_text(*t)).collect();
        all.sort();
        all
    };
    let before = times(&test);
    for kind in [Touch, Mouse] {
        let index = taken_in(&test, ["2021-01", "2021-01"])[0];
        test.input(Input::Key(Key::Home));
        test.rest();
        let at = test.viewer.photo_position(index);
        test.menu(kind, at);
        test.edit_line(kind, TAKEN_LINE);
        // Two hours before what it says now.
        for _ in 0..5 {
            test.input(Input::Key(Key::Backspace));
        }
        test.write("22:1");
        test.tap_control(kind, PICKER_ROW);
        assert_eq!(times(&test), before, "nothing happens with half a time");
        test.write("0");
        test.tap_control(kind, PICKER_ROW);
        test.until("the right time", |t| times(t) != before);
        let after = times(&test);
        // Two more of the same camera, in May and August of 2019.
        assert!(after.contains(&"2021-01-01 22:10".to_owned()), "{after:?}");
        let changed = after.iter().filter(|time| !before.contains(time));
        assert_eq!(changed.count(), 3, "{after:?}");
        test.input(Input::Key(Key::Undo));
        test.until("undone", |t| times(t) == before);
        test.input(Input::Key(Key::Escape));
        test.rest();
        test.quiet();
    }
}

/// From review.rs, toolbar.rs and menu.rs.
pub(crate) const REVIEW_CLOSE: u64 = 1400;
pub(crate) const REVIEW_NEXT: u64 = 1402;
pub(crate) const REVIEW_MARK: u64 = 1404;
pub(crate) const REVIEW_MOVE: u64 = 1405;
pub(crate) const REVIEW_IDENTICAL: u64 = 1406;
pub(crate) const REVIEW_GO_ON: u64 = 1411;
pub(crate) const REVIEW_TOOL: u64 = 1412;
pub(crate) const REVIEW_FILES: u64 = 1420;
