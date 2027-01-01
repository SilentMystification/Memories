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
    let Some(mut test) = Test::with_files_and_pixels() else {
        return;
    };
    let [film, other] = test.add_videos();
    test.watch(film);
    test.until("its length", |t| t.viewer.video().duration == 3000);
    // They hide while the mouse rests and the film goes on.
    test.input(Input::Move(Mouse, 7, [420.0, 260.0]));
    test.until("the controls", |t| t.there(VIDEO_PLAY));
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
    // Without any picture it is black.
    test.until("the picture of the start", |t| {
        (10..30).contains(&middle(t))
    });
    test.rest();
    for id in [VIDEO_PLAY, VIDEO_TIME] {
        let rect = test.viewer.target_rect(id).unwrap();
        assert!(rect.w >= 47.9 && rect.h >= 47.9, "{id}: {rect:?}");
    }
    // How bright the first picture is, see `add_videos_of`. Not what is seen now: that can still
    // be a later picture, because nobody tells when the one after a jump is there.
    let start = 20;

    for kind in BY_TOUCH {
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
        test.rest();
        let state = test.viewer.video();
        assert!(!state.playing && !state.ended, "{state:?}");
        test.now += 0.5;
        assert_eq!(test.viewer.focused(), Some(film));
        test.rest();
    }
    // Not all of it has to be waited for.
    let line = test.viewer.target_rect(VIDEO_TIME).unwrap();
    test.touch_and_go(Mouse, [line.x + 0.95 * line.w, line.center()[1]]);
    test.until("nearly the end", |t| t.viewer.video().position > 2500);
    test.input(Input::Key(Key::Space));
    test.until("the end", |t| t.viewer.video().ended);
    test.input(Input::Key(Key::Space));
    // At once. How far it is a moment later depends on the computer.
    let state = test.viewer.video();
    assert!(
        state.playing && !state.ended && state.position == 0,
        "{state:?}"
    );
    // Nothing comes to rest while a film goes on.
    test.input(Input::Key(Key::Space));
    test.until("it stands", |t| !t.viewer.video().playing);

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
    test.finish();
    assert!(!test.there(VIDEO_PLAY) && !test.there(VIDEO_ELSEWHERE));
}

#[test]
fn videos_play_beside_each_other_until_they_are_out_of_the_window() {
    let Some(mut test) = Test::with_files() else {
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
    for _ in 0..40 {
        if seen(&test) {
            break;
        }
        test.input(Input::Wheel([400.0, 300.0], -1.0));
        frames(&mut test, 30);
    }
    assert!(seen(&test));
    assert_eq!(test.viewer.videos(), 1, "it goes on");
    let longest = |t: &Test, i: usize| {
        let base = &t.viewer.scene().base[films[i]];
        base.width.max(base.height) as f64 * t.viewer.view().zoom
    };
    for _ in 0..40 {
        if longest(&test, 1) >= 310.0 {
            break;
        }
        let at = test.viewer.photo_position(films[1]);
        test.input(Input::Wheel(at, 1.0));
        frames(&mut test, 30);
    }
    assert!(longest(&test, 1) >= 310.0);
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

#[test]
fn a_moving_picture_plays_over_and_over() {
    let Some(mut test) = Test::with_files_and_pixels() else {
        return;
    };
    let gif = include_bytes!("../../../codec/tests/data/play.gif");
    let still = include_bytes!("../../../codec/tests/data/photo.webp");
    std::fs::write(test.photos.join("play.gif"), gif).unwrap();
    std::fs::write(test.photos.join("still.webp"), still).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the pictures", |t| {
        t.viewer.scene().base.len() == 11 && t.shared.progress().is_idle()
    });
    test.quiet();
    test.rest();
    let scene = test.viewer.scene();
    let [gif, still] = ["GIF", "WEBP"].map(|kind| {
        let mut all = 0..scene.base.len();
        all.find(|i| scene.kinds(*i) == [kind]).unwrap()
    });
    assert!(!scene.is_video(gif));
    test.watch(gif);
    test.until("it plays", |t| t.viewer.video().playing);
    assert_eq!(test.viewer.video().duration, 600);
    // It begins again without an end. A slow computer does not see each picture.
    let (last, again) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
    test.until("the beginning twice", |t| {
        let now = t.viewer.video().position;
        again.set(again.get() + (now < last.replace(now)) as u32);
        again.get() == 2
    });
    assert!(!test.viewer.video().ended);
    test.input(Input::Key(Key::Space));
    test.until("it stands", |t| !t.viewer.video().playing);
    test.watch(still);
    for _ in 0..40 {
        test.frame();
    }
    assert_eq!(test.viewer.video().duration, 0);
    assert!(!test.there(VIDEO_PLAY));
}

#[test]
fn a_live_photo_is_one_photo_that_can_play() {
    /// From finder.rs.
    const JOINED: u64 = 4398;
    let Some(mut test) = Test::with_files_and_pixels() else {
        return;
    };
    let made = |seed, [width, height]: [u16; 2], taken| {
        jpeg(&JpegSpec {
            width,
            height,
            seed,
            exif: Some(Exif {
                make: "Test",
                model: "Phone",
                taken,
                orientation: 1,
                gps: None,
                shot: None,
            }),
            ..Default::default()
        })
    };
    let photo = made(90, [900, 600], "2026:05:03 10:00:02");
    std::fs::write(test.photos.join("IMG_7.jpg"), photo).unwrap();
    // One belongs to it. The other has the same name, but is of another day.
    let film = |taken| {
        let pictures: Vec<_> = (0..3).map(|i| made(91 + i, [480, 320], taken)).collect();
        memories_testkit::video::avi(&pictures, [480, 320], 300)
    };
    std::fs::write(test.photos.join("IMG_7.avi"), film("2026:05:03 10:00:01")).unwrap();
    let other = test.photos.join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("IMG_7.avi"), film("2026:05:04 10:00:01")).unwrap();
    test.input(Input::Key(Key::Rescan));
    let count = |t: &Test, n| t.viewer.scene().base.len() == n && t.shared.progress().is_idle();
    test.until("the photo and the other video", |t| count(t, 11));
    test.quiet();
    test.rest();
    let scene = test.viewer.scene();
    let live: Vec<usize> = (0..11).filter(|i| scene.is_live(*i)).collect();
    let [live] = live[..] else {
        panic!("{live:?}");
    };
    assert_eq!(scene.kinds(live), ["JPG"]);

    test.watch(live);
    test.until("its length", |t| t.viewer.video().duration == 900);
    // It is a photo until the user wants more.
    for _ in 0..40 {
        test.frame();
    }
    assert!(!test.viewer.video().playing && test.viewer.video().position == 0);
    test.input(Input::Key(Key::Space));
    test.until("the end", |t| t.viewer.video().ended);
    test.input(Input::Key(Key::Space));
    // At once: a slow computer draws the next frame only after the end of so short a video.
    let again = test.viewer.video();
    assert!(!again.ended && again.position == 0, "{again:?}");

    test.input(Input::Key(Key::Home));
    test.tap_control(Mouse, SEARCH);
    test.rest();
    test.picture("live-toggle");
    test.tap_control(Mouse, JOINED);
    test.until("both", |t| count(t, 12));
}
