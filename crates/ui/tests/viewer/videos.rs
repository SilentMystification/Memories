use super::*;

/// From video.rs in `ui`.
pub(crate) const VIDEO_PLAY: u64 = 1500;
pub(crate) const VIDEO_TIME: u64 = 1501;
pub(crate) const VIDEO_ELSEWHERE: u64 = 1504;

impl Test {
    /// Adds a video of ten pictures, each with another gray, that lasts three seconds, and
    /// one that only the operating system could play. Returns their places in the scene.
    pub(crate) fn add_videos(&mut self) -> [usize; 2] {
        self.add_videos_of(10)
    }

    /// As `add_videos`, with a film of so many pictures of 0.3 s each.
    pub(crate) fn add_videos_of(&mut self, count: u8) -> [usize; 2] {
        let gray = |i: u8| {
            let mut image = memories_codec::image::Image::new(320, 240);
            image.rgb.fill(20 + (i % 10) * 20);
            memories_codec::encode::jpeg(&image, 90, None).unwrap()
        };
        let pictures: Vec<Vec<u8>> = (0..count).map(gray).collect();
        let file = memories_testkit::video::avi(&pictures, [320, 240], 300);
        std::fs::write(self.photos.join("film.avi"), file).unwrap();
        let other = memories_testkit::video::mp4(&Default::default());
        std::fs::write(self.photos.join("other.mp4"), other).unwrap();
        self.input(Input::Key(Key::Rescan));
        self.until("the videos", |t| {
            t.viewer.scene().base.len() == 11 && t.shared.progress().is_idle()
        });
        self.quiet();
        self.rest();
        let scene = self.viewer.scene();
        ["AVI", "MP4"].map(|kind| {
            let mut all = 0..scene.base.len();
            all.find(|i| scene.kinds(*i) == [kind]).unwrap()
        })
    }

    /// Whether this computer has a font for them.
    pub(crate) fn has_emoji(&self) -> bool {
        More::find(vec![('🎉', true)]).is_colorful()
    }

    /// A tap after which the film goes on. [`Test::tap`] would wait for its end.
    pub(crate) fn touch_and_go(&mut self, kind: PointerKind, at: Point) {
        self.input(Input::Down(kind, 7, at));
        self.frame();
        self.input(Input::Up(kind, 7, at));
        self.frame();
    }

    /// Opens a photo in the whole window. A video changes all the time, so this does not
    /// wait for rest.
    pub(crate) fn watch(&mut self, index: usize) {
        self.input(Input::Key(Key::Home));
        self.rest();
        let at = self.viewer.photo_position(index);
        self.touch_and_go(Mouse, at);
        self.touch_and_go(Mouse, at);
        self.input(Input::Key(Key::Enter));
        for _ in 0..80 {
            self.frame();
        }
        assert_eq!(self.viewer.focused(), Some(index));
    }
}

#[test]
fn a_video_plays_pauses_and_goes_to_any_time() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let [film, other] = test.add_videos();
    test.watch(film);
    test.until("the controls", |t| {
        t.there(VIDEO_PLAY) && t.viewer.video().duration == 3000
    });
    test.until("it plays by itself", |t| {
        let video = t.viewer.video();
        video.playing || video.ended
    });
    // A slow computer may see it only after its three seconds.
    if test.viewer.video().ended {
        test.input(Input::Key(Key::Space));
        test.until("it plays once more", |t| t.viewer.video().playing);
    }
    test.input(Input::Key(Key::Space));
    test.until("it stands", |t| !t.viewer.video().playing);
    test.now += 0.5;
    let line = test.viewer.target_rect(VIDEO_TIME).unwrap();
    test.touch_and_go(Mouse, [line.x + 1.0, line.center()[1]]);
    test.until("the start", |t| t.viewer.video().position < 100);
    let middle = |t: &Test| t.green()(400, 250);
    // The time is told before its picture is there. The first one is the darkest, and the
    // next one is lighter by 20.
    test.until("the picture of the start", |t| middle(t) < 30);
    test.rest();
    for id in [VIDEO_PLAY, VIDEO_TIME] {
        let rect = test.viewer.target_rect(id).unwrap();
        assert!(rect.w >= 47.9 && rect.h >= 47.9, "{id}: {rect:?}");
    }
    let start = middle(&test);

    for kind in [Touch, Mouse] {
        // Near its end, with a tap on the line.
        let line = test.viewer.target_rect(VIDEO_TIME).unwrap();
        test.tap(kind, [line.x + 0.85 * line.w, line.center()[1]]);
        test.until("that time", |t| t.viewer.video().position > 2000);
        test.until("another picture", |t| (middle(t) - start).abs() > 40);
        // Dragged back to the start.
        let line = test.viewer.target_rect(VIDEO_TIME).unwrap();
        let y = line.center()[1];
        test.drag(kind, [line.x + 0.8 * line.w, y], [line.x + 2.0, y]);
        // Windows goes to that very millisecond, and not to a picture.
        test.until("the start", |t| t.viewer.video().position < 100);
        test.until("the first picture", |t| (middle(t) - start).abs() < 8);

        let at = test.center(VIDEO_PLAY);
        test.touch_and_go(kind, at);
        test.until("it plays", |t| {
            t.viewer.video().playing && t.viewer.video().position > 300
        });
        // A tap on the picture pauses it, and it stays open.
        test.touch_and_go(kind, [400.0, 250.0]);
        test.until("it stands", |t| !t.viewer.video().playing);
        test.give_it_time();
        let state = test.viewer.video();
        assert!(!state.playing && !state.ended, "{state:?}");
        test.now += 0.5;
        assert_eq!(test.viewer.focused(), Some(film));
        test.rest();
    }
    test.input(Input::Key(Key::Space));
    test.until("the end", |t| t.viewer.video().ended);
    test.input(Input::Key(Key::Space));
    test.until("again from the start", |t| {
        t.viewer.video().playing && t.viewer.video().position < 1500
    });

    // Another one ends it, and has no controls if it cannot be played here.
    test.watch(other);
    // While it is being opened, it counts as playing.
    test.until("it cannot be played", |t| !t.viewer.video().playing);
    if !cfg!(windows) {
        test.until("the button", |t| t.there(VIDEO_ELSEWHERE));
        assert!(!test.there(VIDEO_PLAY));
        test.tap_control(Touch, VIDEO_ELSEWHERE);
        let expected = Action::OpenFile(test.photos.join("other.mp4"));
        assert_eq!(test.viewer.take_actions(), [expected]);
    }
    // A photo has nothing of all this.
    let photo = (0..11).find(|i| ![film, other].contains(i)).unwrap();
    test.watch(photo);
    test.give_it_time();
    assert!(!test.there(VIDEO_PLAY) && !test.there(VIDEO_ELSEWHERE));
}

#[test]
fn a_video_plays_as_soon_as_it_is_larger_than_its_thumbnail() {
    let Some(mut test) = Test::new() else { return };
    // Long, so that a slow computer does not see only its end.
    let [film, other] = test.add_videos_of(200);
    test.until("the thumbnail", |t| t.shared.progress().is_idle());
    let longest = |t: &Test| {
        let base = &t.viewer.scene().base[film];
        base.width.max(base.height) as f64 * t.viewer.view().zoom
    };
    let wheel = |t: &mut Test, steps: f32| {
        let at = t.viewer.photo_position(film);
        t.input(Input::Wheel(at, steps));
        for _ in 0..40 {
            t.frame();
        }
    };
    // Its thumbnail has 320 pixels, which is all there is. On the way there, it is opened,
    // and nobody notices.
    while longest(&test) < 150.0 {
        wheel(&mut test, 1.0);
    }
    assert!(longest(&test) < 290.0);
    test.until("it is ready", |t| t.viewer.video().duration == 60_000);
    // Its length is written on it, and moves with it, also between two pixels.
    assert!(test.shared.preferences().smooth && test.viewer.has_moving_letters());
    for _ in 0..30 {
        test.frame();
    }
    assert!(!test.viewer.video().playing);
    assert!(!test.there(VIDEO_PLAY));
    assert_eq!(test.viewer.focused(), None);

    while longest(&test) < 310.0 {
        wheel(&mut test, 1.0);
    }
    test.until("it plays", |t| t.viewer.video().playing);
    assert!(test.there(VIDEO_PLAY));
    // The user has the last word.
    test.input(Input::Key(Key::Space));
    test.until("it stands", |t| !t.viewer.video().playing);
    wheel(&mut test, 1.0);
    assert!(!test.viewer.video().playing);
    test.input(Input::Key(Key::Space));
    test.until("it plays again", |t| t.viewer.video().playing);

    // It goes on as long as it is in the window.
    test.input(Input::Key(Key::Home));
    test.until("small again", |t| {
        longest(t) < 290.0 && t.viewer.videos() == 1
    });
    test.input(Input::Magnify([1.0, 1.0], 40.0));
    for _ in 0..3 {
        test.frame();
    }
    assert_eq!(test.viewer.videos(), 0, "nothing of it can be seen");
    test.input(Input::Key(Key::Home));
    test.rest();
    assert_eq!(test.viewer.video(), &Default::default());

    // One that cannot be played here says nothing before it is large.
    let at = test.viewer.photo_position(other);
    test.input(Input::Magnify(at, 1.5));
    test.give_it_time();
    assert!(!test.there(VIDEO_ELSEWHERE));
}

#[test]
fn a_photo_below_a_resting_mouse_is_loaded_before_it_is_opened() {
    let Some(mut test) = Test::new() else { return };
    // In a view of many, nobody looks at a single one.
    let at = test.viewer.photo_position(4);
    test.input(Input::Move(Mouse, 7, at));
    for _ in 0..60 {
        test.frame();
        assert!(!test.viewer.is_loading(test.viewer.scene().photo_id(4)));
    }
    // Closer, but not towards a photo, which would be loaded for that.
    test.input(Input::Move(Mouse, 7, [1.0, 599.0]));
    test.input(Input::Magnify([1.0, 1.0], 1.8));
    test.rest();
    let inside = |t: &Test, i: usize| {
        let [x, y] = t.viewer.photo_position(i);
        (100.0..700.0).contains(&x) && (150.0..450.0).contains(&y)
    };
    let index = (0..9).find(|i| inside(&test, *i)).unwrap();
    let photo = test.viewer.scene().photo_id(index);
    let at = test.viewer.photo_position(index);
    test.input(Input::Move(Mouse, 7, at));
    test.frame();
    assert!(!test.viewer.is_loading(photo), "the mouse may only pass");
    test.until("the original", |t| t.viewer.is_loading(photo));
    assert_eq!(
        (test.viewer.focused(), test.viewer.selected()),
        (None, None)
    );
}

#[test]
fn a_video_ends_when_it_is_left() {
    let Some(mut test) = Test::new() else { return };
    let [film, _] = test.add_videos();
    test.watch(film);
    test.until("it plays", |t| t.viewer.video().playing);
    // Nobody hears a tab that is not in front.
    test.viewer.leave();
    test.until("it stands", |t| !t.viewer.video().playing);
    test.input(Input::Key(Key::Space));
    test.until("it plays", |t| t.viewer.video().playing);
    // Out of the window.
    test.input(Input::Key(Key::Home));
    for _ in 0..60 {
        test.frame();
    }
    test.input(Input::Magnify([1.0, 1.0], 60.0));
    for _ in 0..3 {
        test.frame();
    }
    assert_eq!(test.viewer.videos(), 0);
    test.input(Input::Key(Key::Home));
    test.rest();
    assert!(!test.viewer.video().playing);
}

#[test]
fn videos_play_beside_each_other_until_they_are_out_of_the_window() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let gray = |i: u8| {
        let mut image = memories_codec::image::Image::new(320, 240);
        image.rgb.fill(20 + i * 2);
        memories_codec::encode::jpeg(&image, 90, None).unwrap()
    };
    let pictures: Vec<Vec<u8>> = (0..600).map(|i| gray((i % 100) as u8)).collect();
    // Long enough for a slow computer, and different.
    for (i, name) in ["one.avi", "two.avi"].iter().enumerate() {
        let file = memories_testkit::video::avi(&pictures[i..], [320, 240], 300);
        std::fs::write(test.photos.join(name), file).unwrap();
    }
    test.input(Input::Key(Key::Rescan));
    test.until("the videos", |t| {
        t.viewer.scene().base.len() == 11 && t.shared.progress().is_idle()
    });
    test.quiet();
    test.rest();
    let scene = test.viewer.scene();
    let all = 0..scene.base.len();
    let films: Vec<usize> = all.filter(|i| scene.kinds(*i) == ["AVI"]).collect();
    let frames = |t: &mut Test, count: usize| {
        for _ in 0..count {
            t.frame();
        }
    };
    // The first is opened by two clicks.
    let at = test.viewer.photo_position(films[0]);
    test.touch_and_go(Mouse, at);
    test.touch_and_go(Mouse, at);
    test.until("the first plays", |t| t.viewer.videos() == 1);
    // Out again, until both are in the window, and in on the other one.
    let seen = |t: &Test| {
        let [x, y] = t.viewer.photo_position(films[1]);
        (60.0..740.0).contains(&x) && (100.0..500.0).contains(&y)
    };
    while !seen(&test) {
        test.input(Input::Wheel([400.0, 300.0], -1.0));
        frames(&mut test, 30);
    }
    assert_eq!(test.viewer.videos(), 1, "it goes on");
    let longest = |t: &Test, i: usize| {
        let base = &t.viewer.scene().base[films[i]];
        base.width.max(base.height) as f64 * t.viewer.view().zoom
    };
    while longest(&test, 1) < 310.0 {
        let at = test.viewer.photo_position(films[1]);
        test.input(Input::Wheel(at, 1.0));
        frames(&mut test, 30);
    }
    let [x, y] = test.viewer.photo_position(films[0]);
    let away = longest(&test, 0) as f32 * 0.7;
    let out = x < -away || y < -away || x > 800.0 + away || y > 600.0 + away;
    let count = if out { 1 } else { 2 };
    test.until("the second plays", |t| {
        t.viewer.video().playing && t.viewer.videos() == count
    });
    test.picture("videos");
    // Both are out of the window.
    test.input(Input::Magnify([1.0, 1.0], 60.0));
    frames(&mut test, 3);
    assert_eq!(test.viewer.videos(), 0);
}

#[test]
fn a_nearly_full_disk_is_told_once_and_can_be_silenced() {
    let Some(mut test) = Test::new() else { return };
    let disk = memories_engine::LowSpace {
        folder: "/photos".into(),
        free: 5 << 30,
        total: 100 << 30,
    };
    let title = "The disk is nearly full";
    test.shared.show_low_space(&disk);
    test.rest();
    assert_eq!(test.titles(), [title]);
    // It stays until the user has seen it.
    for _ in 0..1200 {
        test.frame();
    }
    assert_eq!(test.titles(), [title]);
    let card = test.card();
    for id in [card, card + SILENCE] {
        let rect = test.viewer.target_rect(id).unwrap();
        assert!(rect.w >= 47.9 && rect.h >= 47.9, "{rect:?}");
    }
    test.tap_control(Touch, card);
    test.rest();
    assert!(test.titles().is_empty());
    test.shared.show_low_space(&disk);
    test.rest();
    let card = test.card();
    test.tap_control(Mouse, card + SILENCE);
    test.tap_control(Mouse, card);
    test.rest();
    test.shared.show_low_space(&disk);
    assert!(test.titles().is_empty(), "never again");
}
