use super::*;

impl Test {
    /// Three photos have a copy each, with these names. Those with "stuck" in them cannot
    /// be moved.
    pub(crate) fn with_copies(pixels: [u32; 2], names: [&str; 3]) -> Option<Self> {
        let mut test = Self::with(pixels, true)?;
        for (from, to) in names.into_iter().enumerate() {
            let from = test.photos.join(format!("{from}.jpg"));
            std::fs::copy(from, test.photos.join(format!("{to}.jpg"))).unwrap();
        }
        test.input(Input::Key(Key::Rescan));
        // They can only be compared once they were read.
        test.until("copies", |t| {
            let known = t.viewer.scene().snapshot.photos.len() == 12;
            known && t.shared.progress().thumbs_done == 12 && t.shared.progress().is_idle()
        });
        test.input(Input::Key(Key::FindDuplicates));
        test.until("duplicates", |t| t.viewer.scene().duplicates);
        test.quiet();
        Some(test)
    }

    pub(crate) fn files(&self) -> usize {
        std::fs::read_dir(&self.photos).unwrap().count()
    }

    pub(crate) fn in_bin(&self) -> usize {
        let bin = self.photos.parent().unwrap().join("bin");
        std::fs::read_dir(bin).unwrap().count()
    }

    /// Goes on to the setup, which can take several pages in a small window.
    pub(crate) fn read_promise(&mut self, kind: PointerKind) {
        const NEXT: u64 = 5000;
        assert!(self.there(NEXT));
        for _ in 0..12 {
            if self.there(NEXT) {
                self.tap_control(kind, NEXT);
            }
        }
        assert!(!self.there(NEXT));
    }

    pub(crate) fn there(&self, id: u64) -> bool {
        self.viewer.target_rect(id).is_some()
    }

    /// Long enough for the engine to do what it should not.
    pub(crate) fn give_it_time(&mut self) {
        for _ in 0..30 {
            self.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn a_photo_whose_file_is_missing_lets_the_text_behind_it_through() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let away = test.photos.with_file_name("not connected");
    let strength = |t: &Test, index| {
        let layers = t.viewer.layers(index);
        layers.iter().map(|(_, alpha)| *alpha).fold(0.0, f32::max)
    };
    let near = |t: &mut Test| {
        t.input(Input::Key(Key::Home));
        t.input(Input::Key(Key::Escape));
        t.rest();
        let at = t.viewer.photo_position(0);
        t.input(Input::Magnify(at, 4.0));
        t.rest();
    };
    near(&mut test);
    assert_eq!(strength(&test, 0), 1.0);
    std::fs::rename(&test.photos, &away).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the drive is gone", |t| {
        let folders = &t.viewer.scene().snapshot.folders;
        folders.iter().all(|folder| folder.offline)
    });
    test.rest();
    assert!(test.viewer.scene().is_absent(0));
    // From far away it looks like always.
    test.input(Input::Key(Key::Home));
    test.rest();
    assert_eq!(strength(&test, 0), 1.0);
    near(&mut test);
    let longest = |t: &Test| {
        let photo = t.viewer.scene().base[0];
        photo.width.max(photo.height) * t.viewer.view().zoom as f32
    };
    let closer = |t: &mut Test, factor: f32| {
        let at = t.viewer.photo_position(0);
        t.input(Input::Magnify(at, factor));
        t.rest();
    };
    // Its thumbnail has 512 pixels. Well below that, nothing is said yet.
    let factor = 330.0 / longest(&test);
    closer(&mut test, factor);
    assert_eq!(strength(&test, 0), 1.0);
    closer(&mut test, 1.5);
    let faded = strength(&test, 0);
    test.picture("absent");
    assert!((0.4..0.8).contains(&faded), "{faded}");
    for kind in [Mouse, Touch] {
        near(&mut test);
        // The thumbnail fills the window, and nothing shines through.
        let at = test.viewer.photo_position(0);
        test.double_tap(kind, at);
        test.rest();
        assert_eq!(test.viewer.focused(), Some(0));
        assert_eq!(strength(&test, 0), 1.0, "{kind:?}");
        let photo = test.viewer.scene().base[0];
        let zoom = test.viewer.view().zoom as f32;
        let fills = (photo.width * zoom / 800.0).max(photo.height * zoom / 600.0);
        assert!(fills > 0.75, "{fills}");
    }
    // It is back.
    std::fs::rename(&away, &test.photos).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("connected", |t| !t.viewer.scene().is_absent(0));
    near(&mut test);
    assert_eq!(strength(&test, 0), 1.0);
}

#[test]
fn a_photo_gets_a_note_a_status_and_a_lens() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(0);
    let menu = |t: &mut Test, kind, id| {
        // The window from before is still there.
        if !t.viewer.metadata_lines().is_empty() {
            t.input(Input::Key(Key::Escape));
            t.rest();
        }
        t.open(0);
        t.input(Input::Secondary(t.viewer.photo_position(0)));
        t.rest();
        for id in [METADATA, id] {
            let entry = t.center(id);
            t.input(Input::Down(kind, 7, entry));
            t.input(Input::Up(kind, 7, entry));
            // The line where one types blinks, so it never rests.
            for _ in 0..20 {
                t.frame();
            }
        }
    };
    let tap = |t: &mut Test, kind, id| {
        t.frame();
        let at = t.center(id);
        t.input(Input::Down(kind, 7, at));
        t.input(Input::Up(kind, 7, at));
        t.frame();
    };
    for kind in [Mouse, Touch] {
        menu(&mut test, kind, NOTE_LINE);
        test.input(Input::Text("For Anna: the big frame".into()));
        test.input(Input::Key(Key::Enter));
        test.until("the note", |t| {
            let photos = &t.viewer.scene().snapshot.photos;
            photos
                .notes
                .get(&photo)
                .is_some_and(|note| &**note == "For Anna: the big frame")
        });
        test.rest();
        // It is there again to be changed.
        menu(&mut test, kind, NOTE_LINE);
        for _ in 0.."For Anna: the big frame".len() {
            test.input(Input::Key(Key::Backspace));
        }
        test.input(Input::Key(Key::Enter));
        test.until("no note", |t| {
            t.viewer.scene().snapshot.photos.notes.is_empty()
        });
        test.rest();

        let status = |t: &Test| -> Vec<String> {
            let fields = &t.viewer.scene().snapshot.fields;
            let all = fields.values_of(fields.status().unwrap()).into_iter();
            let given = all.filter(|value| value.photos.contains(&photo));
            given.map(|value| value.name.clone()).collect()
        };
        menu(&mut test, kind, STATUS_LINE);
        test.input(Input::Text("done".into()));
        tap(&mut test, kind, ROWS);
        test.until("done", |t| status(t) == ["Done"]);
        test.rest();
        menu(&mut test, kind, STATUS_LINE);
        test.input(Input::Text("Framed".into()));
        test.input(Input::Key(Key::Enter));
        test.until("a new one", |t| status(t) == ["Framed"]);
        test.rest();
        menu(&mut test, kind, STATUS_LINE);
        test.input(Input::Key(Key::Up));
        test.input(Input::Key(Key::Enter));
        test.until("none", |t| status(t).is_empty());
        test.rest();

        menu(&mut test, kind, LENS_LINE);
        test.input(Input::Text("canon ef 50mm".into()));
        tap(&mut test, kind, ROWS);
        test.until("the lens", |t| {
            let photos = &t.viewer.scene().snapshot.photos;
            photos.fact(photo).lens.is_some() && !photos.edit(photo).lens.known.is_none()
        });
        test.quiet();
        test.input(Input::Key(Key::Undo));
        test.input(Input::Key(Key::Undo));
        test.until("undone", |t| {
            let photos = &t.viewer.scene().snapshot.photos;
            photos.fact(photo).lens.is_none() && photos.edit(photo).is_none()
        });
        test.rest();
    }
}

#[test]
fn a_long_menu_has_more_pages_in_a_small_window() {
    /// From menu.rs.
    const MORE: u64 = 1724;
    let Some(mut test) = Test::new() else { return };
    test.viewer.resize([320.0, 320.0], 1.0);
    // Most of the window is beyond the edge of the screen.
    test.viewer.set_off_screen([0.0, 0.0, 120.0, 150.0]);
    test.input(Input::Key(Key::Home));
    test.rest();
    test.input(Input::Secondary(test.viewer.photo_position(0)));
    test.rest();
    assert!(
        test.viewer.has_popup(),
        "{:?}",
        test.viewer.photo_position(0)
    );
    assert!(
        test.there(MORE) && test.there(MENU_PHOTO),
        "{:?}",
        test.viewer.targets()
    );
    let mut seen = std::collections::BTreeSet::<u64>::new();
    let mut pages = 0;
    while pages == 0 || !test.there(MENU_PHOTO) {
        seen.extend(test.viewer.targets().iter().map(|(id, _)| id));
        let entry = test.center(MORE);
        test.input(Input::Down(Touch, 7, entry));
        test.input(Input::Up(Touch, 7, entry));
        test.rest();
        assert!(test.viewer.has_popup(), "it stays open");
        pages += 1;
        assert!(pages < 9);
    }
    assert!(pages > 1);
    for id in [MENU_PHOTO, MENU_DETAILS, MENU_EDIT, MENU_GROUP_WINDOW] {
        assert!(seen.contains(&id), "{id} is on no page");
    }
}

#[test]
fn a_series_of_exposures_opens_from_the_menu() {
    /// From menu.rs.
    const BRACKET: u64 = 1721;
    const MERGE: u64 = 1722;
    let Some(mut test) = Test::new() else {
        return;
    };
    for (i, (time, bias)) in [(250, 0), (500, -1), (125, 1)].into_iter().enumerate() {
        let shot = memories_testkit::exif::Shot {
            time: [1, time],
            aperture: [8, 1],
            iso: 100,
            bias: [bias, 1],
            focal: 24,
            bracket: true,
            lens: "FE 24-105mm F4 G OSS",
        };
        let file = jpeg(&JpegSpec {
            width: 300,
            height: 200,
            seed: 20,
            exif: Some(Exif {
                make: "SONY",
                model: "ILCE-7M4",
                taken: "2024:07:01 12:00:00",
                orientation: 1,
                gps: None,
                shot: Some(shot),
            }),
            ..Default::default()
        });
        std::fs::write(test.photos.join(format!("DSC0100{i}.jpg")), file).unwrap();
    }
    test.input(Input::Key(Key::Rescan));
    test.until("the series", |t| {
        let scene = t.viewer.scene();
        scene.base.len() == 10 && scene.brackets.len() == 1 && t.shared.progress().is_idle()
    });
    test.quiet();
    let scene = test.viewer.scene();
    let shown = *scene.brackets.keys().next().unwrap();
    let index = (0..10).find(|i| scene.photo_id(*i) == shown).unwrap();
    for kind in [Mouse, Touch] {
        test.open(index);
        let at = test.viewer.photo_position(index);
        test.input(Input::Secondary(at));
        test.rest();
        assert!(test.there(BRACKET));
        let details = test.center(MENU_DETAILS);
        test.input(Input::Down(kind, 7, details));
        test.input(Input::Up(kind, 7, details));
        test.until("how it was exposed", |t| {
            let text = t.viewer.message().unwrap_or_default();
            text.contains("1/250 s · f/8 · ISO 100 · 24 mm · FE 24-105mm")
        });
        test.input(Input::Key(Key::Escape));
        test.open(index);
        let at = test.viewer.photo_position(index);
        test.input(Input::Secondary(at));
        test.rest();
        let entry = test.center(BRACKET);
        test.input(Input::Down(kind, 7, entry));
        test.input(Input::Up(kind, 7, entry));
        test.frame();
        let opened = test.viewer.take_actions();
        assert_eq!(opened.len(), 1, "{opened:?}");
        test.input(Input::Key(Key::Escape));
        test.rest();
        // Merged into one, and back.
        for merged in [true, false] {
            test.open(index);
            let at = test.viewer.photo_position(index);
            test.input(Input::Secondary(at));
            test.rest();
            let entry = test.center(MERGE);
            test.input(Input::Down(kind, 7, entry));
            test.input(Input::Up(kind, 7, entry));
            test.until("the change", |t| {
                t.viewer.scene().snapshot.photos.edit(shown).merged == merged
            });
            test.input(Input::Key(Key::Escape));
            test.rest();
        }
    }
}

/// From resolve.rs and panel.rs.
pub(crate) const RESOLVE_CLOSE: u64 = 1440;
pub(crate) const RESOLVE_BACK: u64 = 1441;
pub(crate) const RESOLVE_SAME: u64 = 1443;
pub(crate) const RESOLVE_DIFFERENT: u64 = 1444;
pub(crate) const RESOLVE_SETTING: u64 = 1661;

#[test]
fn the_user_says_which_photos_are_the_same_picture() {
    for (kind, pixels) in [(Mouse, SIZE), (Touch, [420, 800])] {
        let Some(mut test) = Test::with(pixels, false) else {
            return;
        };
        // One photo turned, and a part of another one.
        let photo = |n: u32| {
            let file = std::fs::read(test.photos.join(format!("{n}.jpg"))).unwrap();
            memories_codec::image::decode(&file).unwrap()
        };
        let (first, whole) = (photo(1).oriented(6), photo(2));
        let (w, h) = (whole.width as usize, whole.height as usize);
        let mut part = memories_codec::image::Image::new(w as u32 * 9 / 10, h as u32 * 9 / 10);
        let wide = part.width as usize * 3;
        for (y, row) in part.rgb.chunks_mut(wide).enumerate() {
            row.copy_from_slice(&whole.rgb[(y + h / 20) * w * 3..][..wide]);
        }
        for (name, image) in [("turned", first), ("part", part)] {
            let file = std::fs::File::create(test.photos.join(format!("{name}.png"))).unwrap();
            let mut encoder = png::Encoder::new(file, image.width, image.height);
            encoder.set_color(png::ColorType::Rgb);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&image.rgb).unwrap();
        }
        test.input(Input::Key(Key::Rescan));
        let count = test.viewer.scene().base.len() + 2;
        test.until("the new photos", |t| {
            let prints = &t.viewer.scene().snapshot.photos.fingerprint;
            prints.len() == count && prints.iter().all(|print| *print != 0)
        });
        test.input(Input::Key(Key::FindDuplicates));
        let same = |t: &Test| -> Vec<Option<bool>> {
            let pairs = &t.viewer.scene().snapshot.photos.pairs;
            pairs.values().map(|pair| pair.same).collect()
        };
        // Two of the others look a little alike as well, which is less likely.
        test.until("the search", |t| same(t) == [None; 3]);

        test.input(Input::Key(Key::Settings));
        test.rest();
        test.tap_control(kind, RESOLVE_SETTING);
        test.rest();
        assert!(test.there(RESOLVE_SAME) && !test.there(RESOLVE_BACK));
        test.quiet();
        // Nothing happens by a key that means something elsewhere.
        test.input(Input::Key(Key::Enter));
        test.tap_control(kind, RESOLVE_SAME);
        test.input(Input::Key(Key::Up));
        test.input(Input::Key(Key::Down));
        test.until("all answers", |t| {
            let mut told = same(t);
            told.sort();
            told == [Some(false), Some(true), Some(true)]
        });
        test.rest();
        assert!(!test.there(RESOLVE_SAME), "nothing is left to ask");
        // Two of them are hidden behind the others now.
        test.until("two pictures less", |t| {
            t.viewer.scene().base.len() == count - 2
        });
        // The user thinks again.
        test.tap_control(kind, RESOLVE_BACK);
        test.rest();
        test.input(Input::Key(Key::Left));
        test.input(Input::Key(Key::Down));
        test.rest();
        test.input(Input::Key(Key::Left));
        test.input(Input::Key(Key::Left));
        test.tap_control(kind, RESOLVE_DIFFERENT);
        test.until("all pictures", |t| {
            same(t) == [Some(false); 3] && t.viewer.scene().base.len() == count
        });
        test.tap_control(kind, RESOLVE_CLOSE);
        test.rest();
        assert!(!test.there(RESOLVE_CLOSE));
        test.input(Input::Key(Key::Settings));
        test.rest();
        assert!(!test.there(RESOLVE_SETTING), "there is nothing to decide");
    }
}

#[test]
fn duplicates_go_to_the_bin_only_after_a_question() {
    let Some(mut test) = Test::with_copies(UNSEEN, ["a", "b", "c"]) else {
        return;
    };
    for (round, kind) in [Touch, Mouse].into_iter().enumerate() {
        let files = test.files();
        test.tap_control(kind, REVIEW_TOOL);
        test.until("the files", |t| t.there(REVIEW_FILES + 1));
        test.rest();
        for id in [REVIEW_FILES, REVIEW_FILES + 1, REVIEW_MARK, REVIEW_MOVE] {
            let rect = test.viewer.target_rect(id).unwrap();
            assert!(rect.w >= 47.9 && rect.h >= 47.9, "{id}: {rect:?}");
        }
        // Nothing was chosen yet, so there is nothing to ask.
        test.tap_control(kind, REVIEW_MOVE);
        assert!(!test.there(PICKER_ROW));
        test.tap_control(kind, REVIEW_MARK);
        test.tap_control(kind, REVIEW_MOVE);
        assert!(test.there(PICKER_ROW), "the question");
        test.give_it_time();
        assert_eq!((test.files(), test.in_bin()), (files, round));

        // "Cancel", and then "Move them".
        test.tap_control(kind, PICKER_ROW);
        test.give_it_time();
        assert_eq!((test.files(), test.in_bin()), (files, round));
        test.tap_control(kind, REVIEW_MOVE);
        test.tap_control(kind, PICKER_ROW + 1);
        test.until("the result", |t| t.there(REVIEW_GO_ON));
        assert_eq!((test.files(), test.in_bin()), (files - 1, round + 1));
        test.tap_control(kind, REVIEW_GO_ON);
        test.rest();
        test.tap_control(kind, REVIEW_CLOSE);
        assert!(!test.there(REVIEW_FILES));
        test.quiet();
        test.rest();
    }
}

#[test]
fn duplicates_are_reviewed_with_keys_and_a_refused_file_stays() {
    let Some(mut test) = Test::with_copies(UNSEEN, ["a", "b", "stuck"]) else {
        return;
    };
    let view = test.viewer.view();
    test.tap_control(Mouse, REVIEW_TOOL);
    test.until("the files", |t| t.there(REVIEW_FILES + 1));
    test.rest();
    assert!(test.there(REVIEW_NEXT));
    // The photos behind it cannot be reached.
    test.input(Input::Wheel([400.0, 300.0], 3.0));
    test.input(Input::Magnify([400.0, 300.0], 2.0));
    test.input(Input::Scroll(50.0, 50.0));
    test.input(Input::Secondary([400.0, 300.0]));
    test.input(Input::Key(Key::Plus));
    test.input(Input::Key(Key::Remove));
    test.rest();
    assert_eq!(test.viewer.view(), view);
    assert!(!test.there(PICKER_ROW), "nothing is chosen");

    // Two pictures are chosen, and the third is left alone. Enter answers "Cancel".
    test.input(Input::Key(Key::Enter));
    test.input(Input::Key(Key::Enter));
    test.input(Input::Key(Key::Remove));
    test.input(Input::Key(Key::Enter));
    test.give_it_time();
    assert_eq!((test.files(), test.in_bin()), (12, 0));

    // With all identical ones, but one of them is in use.
    test.tap_control(Mouse, REVIEW_IDENTICAL);
    test.input(Input::Key(Key::Down));
    test.input(Input::Key(Key::Enter));
    test.until("the result", |t| t.there(REVIEW_GO_ON));
    assert_eq!((test.files(), test.in_bin()), (10, 2));
    assert!(test.photos.join("stuck.jpg").exists() && test.photos.join("2.jpg").exists());
    test.input(Input::Key(Key::Enter));
    // Only one picture has copies now.
    test.until("what is left", |t| {
        t.there(REVIEW_FILES + 1) && !t.there(REVIEW_NEXT)
    });
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(!test.there(REVIEW_CLOSE));
    assert_eq!(test.viewer.view(), view);
}

#[test]
fn the_files_of_a_picture_are_drawn_beside_each_other() {
    let Some(mut test) = Test::with_copies(SIZE, ["a", "b", "c"]) else {
        return;
    };
    test.tap_control(Mouse, REVIEW_TOOL);
    test.until("the files", |t| t.there(REVIEW_FILES + 1));
    test.rest();
    test.input(Input::Move(Mouse, 7, [5.0, 590.0]));
    test.rest();
    let green = test.green();
    // Both have the same picture, in the upper part of their cards.
    let [a, b] = [0, 1].map(|i| test.viewer.target_rect(REVIEW_FILES + i).unwrap());
    let samples = |rect: memories_ui::Rect| -> Vec<i32> {
        let at = |i: i32| {
            let x = rect.x + rect.w * (0.2 + 0.03 * i as f32);
            green(x as i32, (rect.y + 0.25 * rect.h) as i32)
        };
        (0..20).map(at).collect()
    };
    let (a, b) = (samples(a), samples(b));
    let range = a.iter().max().unwrap() - a.iter().min().unwrap();
    assert!(range > 20, "a picture, not a surface: {a:?}");
    let apart = a.iter().zip(&b).map(|(a, b)| (a - b).abs()).max().unwrap();
    assert!(apart < 40, "{a:?} and {b:?}");
}

/// From panel.rs and dialog.rs.
pub(crate) const CONSOLIDATE: u64 = 1660;
pub(crate) const DIALOG_CLOSE: u64 = 3000;
pub(crate) const DIALOG_NO: u64 = 3010;
pub(crate) const DIALOG_YES: u64 = 3011;
pub(crate) const DIALOG_SWITCH: u64 = 3030;

impl Test {
    /// With the photos outside of the folder of the library, and the settings open.
    pub(crate) fn scattered() -> Option<Self> {
        let mut test = Self::with(UNSEEN, true)?;
        let library = test.photos.parent().unwrap().join("library");
        test.shared.library_picked(library);
        test.tap_control(Mouse, SETTINGS);
        test.until("the button", |t| {
            // It is only there once it is known what is outside.
            t.shared.spread().is_some_and(|spread| spread.photos == 9)
        });
        test.rest();
        Some(test)
    }

    pub(crate) fn moved(&self) -> usize {
        let library = self.photos.parent().unwrap().join("library/photos");
        std::fs::read_dir(library).map_or(0, |entries| entries.count())
    }
}

#[test]
fn consolidating_asks_first_and_can_be_left_in_every_way() {
    let Some(mut test) = Test::scattered() else {
        return;
    };
    for (round, kind) in [Touch, Mouse, Touch, Mouse].into_iter().enumerate() {
        test.tap_control(kind, CONSOLIDATE);
        assert!(test.viewer.has_question());
        assert!(!test.viewer.wants_text(), "no keyboard for a question");
        for id in [DIALOG_CLOSE, DIALOG_NO, DIALOG_YES, DIALOG_SWITCH] {
            let rect = test
                .viewer
                .target_rect(id)
                .unwrap_or_else(|| panic!("{id}"));
            assert!(rect.w >= 47.9 && rect.h >= 47.9, "{id}: {rect:?}");
        }
        assert!(test.viewer.target_rect(CONSOLIDATE).is_none(), "behind it");
        match round {
            0 => test.tap_control(kind, DIALOG_NO),
            1 => test.tap_control(kind, DIALOG_CLOSE),
            2 => test.input(Input::Key(Key::Escape)),
            // The button that changes nothing is chosen at first.
            _ => test.input(Input::Key(Key::Enter)),
        }
        assert!(!test.viewer.has_question());
        test.rest();
        assert!(!test.there(DIALOG_YES), "it has faded out");
        test.give_it_time();
        assert_eq!((test.files(), test.moved()), (9, 0));
    }
    test.tap_control(Touch, CONSOLIDATE);
    test.tap_control(Touch, DIALOG_YES);
    test.until("the move", |t| t.moved() == 9 && t.files() == 0);
    // There is nothing left to do then.
    test.until("the button", |t| {
        t.shared.spread().is_some_and(|spread| spread.photos == 0)
    });
    test.rest();
    assert!(!test.there(CONSOLIDATE));
    assert_eq!(test.viewer.scene().base.len(), 9);
}

#[test]
fn consolidating_needs_enough_free_space() {
    let Some(mut test) = Test::scattered() else {
        return;
    };
    let real = test.shared.spread().unwrap().clone();
    test.tap_control(Mouse, CONSOLIDATE);
    assert!(test.there(DIALOG_YES));
    test.input(Input::Key(Key::Down));
    // The disk gets full while the question is there.
    test.shared.pretend_spread(memories_engine::Spread {
        needed: 5 << 30,
        needed_unique: 3 << 29,
        free: Some(2 << 30),
        total: Some(100 << 30),
        ..real.clone()
    });
    test.viewer.renew_question(&test.shared);
    test.rest();
    assert!(!test.there(DIALOG_YES), "it cannot be pressed");
    assert!(test.there(DIALOG_NO) && test.there(DIALOG_CLOSE));
    // Without duplicates there is room, and the numbers are right at once.
    test.tap_control(Mouse, DIALOG_SWITCH);
    assert!(test.there(DIALOG_YES), "it fits without duplicates");
    test.tap_control(Mouse, DIALOG_SWITCH);
    assert!(!test.there(DIALOG_YES));
    test.input(Input::Key(Key::Down));
    test.input(Input::Key(Key::Enter));
    test.give_it_time();
    assert!(!test.viewer.has_question(), "that was Cancel");
    assert_eq!((test.files(), test.moved()), (9, 0));
}

#[test]
fn a_question_fades_in_and_out() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    // Otherwise the photos move as well.
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, MOTION);
    test.tap_control(Mouse, CLOSE);
    let corner = |t: &Test| t.green()(3, 300);
    let plain = corner(&test);
    test.viewer.ask_to_restore("backup.db".into(), None);
    let mut seen = vec![plain];
    for _ in 0..30 {
        test.frame();
        seen.push(corner(&test));
    }
    assert!(seen[30] < plain, "darker behind it");
    test.input(Input::Key(Key::Escape));
    for _ in 0..30 {
        test.frame();
        seen.push(corner(&test));
    }
    assert_eq!(seen[60], plain);
    let steps = seen.windows(2).map(|pair| (pair[0] - pair[1]).abs());
    let whole = (plain - seen[30]).max(1);
    assert!(steps.max().unwrap() * 2 <= whole + 2, "{seen:?}");
}

#[test]
fn controls_behind_a_question_stay_as_they_are() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, MOTION);
    test.tap_control(Mouse, CLOSE);
    test.input(Input::Move(Mouse, 7, [400.0, 590.0]));
    test.rest();
    // Around the first button at the top left.
    let shape = |t: &Test| -> Vec<bool> {
        let green = t.green();
        let ground = green(90, 100);
        (0..80).map(|x| (green(x, 36) - ground).abs() > 6).collect()
    };
    let before = shape(&test);
    test.viewer.ask_to_restore("backup.db".into(), None);
    test.rest();
    let during = shape(&test);
    let changed = before.iter().zip(&during).filter(|(a, b)| a != b).count();
    assert!(changed <= 4, "{changed}: {before:?} and {during:?}");
}
