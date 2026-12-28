use super::*;

/// One swipe leads to the photo at most, the next one to its own pixels, and then further.
#[test]
fn a_quick_zoom_ends_when_the_photo_fills_the_window() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let sides = |t: &Test| {
        let base = &t.viewer.scene().base[4];
        [base.width, base.height].map(|side| side * t.viewer.view().zoom as f32)
    };
    for kind in ["wheel", "trackpad", "fingers"] {
        test.input(Input::Key(Key::Home));
        test.rest();
        let at = test.viewer.photo_position(4);
        let turn = |t: &mut Test, frames: usize| {
            match kind {
                "wheel" => t.input(Input::Wheel(at, 1.0)),
                "trackpad" => t.input(Input::Magnify(at, 1.2)),
                _ => {
                    // Two fingers that move apart, without letting go.
                    let [x, y] = at;
                    if t.apart == 0.0 {
                        t.input(Input::Down(Touch, 1, [x - 10.0, y]));
                        t.input(Input::Down(Touch, 2, [x + 10.0, y]));
                        t.apart = 10.0;
                    }
                    t.apart = (t.apart * 1.2).min(390.0);
                    t.input(Input::Move(Touch, 1, [x - t.apart, y]));
                    t.input(Input::Move(Touch, 2, [x + t.apart, y]));
                }
            }
            (0..frames).for_each(|_| {
                t.frame();
            });
        };
        for _ in 0..40 {
            turn(&mut test, 2);
        }
        if kind == "fingers" {
            for (id, side) in [(1, -390.0), (2, 390.0)] {
                test.input(Input::Up(Touch, id, [at[0] + side, at[1]]));
            }
            test.apart = 0.0;
        }
        (0..60).for_each(|_| {
            test.frame();
        });
        test.picture(kind);
        let [w, h] = sides(&test);
        let [x, y] = test.viewer.photo_position(4);
        assert!(w > 0.7 * 800.0 || h > 0.7 * 600.0, "{kind}: {w} {h}");
        let edges = [
            x - w / 2.0,
            y - h / 2.0,
            800.0 - x - w / 2.0,
            600.0 - y - h / 2.0,
        ];
        assert!(edges.iter().all(|edge| *edge > 0.0), "{kind}: {edges:?}");
        if kind == "fingers" {
            // The next pinches lead further, however long the fingers rest on the way.
            for expected in [900.0, 900.0 * 8.0] {
                for i in 0..20 {
                    turn(&mut test, if i == 12 { 40 } else { 2 });
                }
                for (id, side) in [(1, -390.0), (2, 390.0)] {
                    test.input(Input::Up(Touch, id, [at[0] + side, at[1]]));
                }
                test.apart = 0.0;
                (0..60).for_each(|_| {
                    test.frame();
                });
                let [w, _] = sides(&test);
                assert!((w - expected).abs() < 2.0, "{kind}: {w} and not {expected}");
            }
            continue;
        }
        let clear = edges[1] > 59.0 && edges[3] > 59.0;
        assert!(clear, "{kind}: not clear of the buttons: {edges:?}");
        // After a moment, to its own 900 pixels, and then far beyond.
        for (expected, turns) in [(900.0, 40), (900.0 * 8.0, 40)] {
            for _ in 0..turns {
                turn(&mut test, 2);
            }
            (0..60).for_each(|_| {
                test.frame();
            });
            let [w, _] = sides(&test);
            assert!((w - expected).abs() < 2.0, "{kind}: {w} and not {expected}");
        }
        // It says what this photo is, without being opened, and not from far away.
        assert!(test.viewer.focused().is_none());
        assert!(test.viewer.described().unwrap().contains("900 × 600"));
        test.input(Input::Key(Key::Home));
        test.rest();
        assert_eq!(test.viewer.described(), None);
        // A small swipe is a small zoom, and does not lead to a stop.
        test.input(Input::Key(Key::Home));
        test.rest();
        let [before, _] = sides(&test);
        (0..2).for_each(|_| turn(&mut test, 2));
        test.rest();
        let grown = sides(&test)[0] / before;
        assert!((1.3..1.8).contains(&grown), "{kind}: {grown}");
        // Slow swipes with a trembling hand lead to the same places.
        test.input(Input::Key(Key::Home));
        test.rest();
        let mut met = Vec::new();
        for _ in 0..12 {
            for i in 0..5 {
                match kind {
                    _ if i != 3 => turn(&mut test, 4),
                    "wheel" => test.input(Input::Wheel(at, -0.1)),
                    _ => test.input(Input::Magnify(at, 0.98)),
                }
            }
            (0..30).for_each(|_| {
                test.frame();
            });
            met.push(sides(&test)[0].round());
        }
        let fit = met.iter().position(|side| (*side - w).abs() < 3.0);
        let fit = fit.unwrap_or_else(|| panic!("{kind}: not at {w}: {met:?}"));
        assert!((met[fit + 1] - 900.0).abs() < 3.0, "{kind}: {met:?}");
        assert!(met[fit + 2] > 1200.0, "{kind}: {met:?}");
        assert!(met[11] > 5000.0, "{kind}: stuck, {met:?}");
    }
}

/// How photos are grouped is beside the search, and what is shown below that.
#[test]
fn what_to_show_is_below_the_groups_and_both_are_beside_the_search() {
    /// From finder.rs in `ui`.
    const STARS: u64 = 1130;
    const GROUPS: u64 = 10;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let [w, h] = SIZE.map(|side| side as f32);
    for scale in [0.5, 1.0] {
        test.viewer.resize([w, h], scale);
        test.input(Input::Key(Key::Search));
        test.rest();
        let place = |id| test.viewer.target_rect(id).unwrap();
        let (stars, groups) = (place(STARS), place(GROUPS));
        assert!(stars.x > w / 2.0 && groups.x > w / 2.0);
        assert!(stars.y > groups.y, "the groups are above");
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
}

/// From menu.rs in `ui`.
pub(crate) const COPY_FILES: u64 = 1737;
pub(crate) const COPY_JPEG: u64 = 1738;
pub(crate) const FILES: u64 = 1760;

#[test]
fn files_are_copied_to_the_clipboard() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let copied = |t: &mut Test| -> Vec<std::path::PathBuf> {
        let start = Instant::now();
        loop {
            match t.viewer.take_actions().pop() {
                Some(Action::CopyFiles(files, _)) => return files,
                Some(other) => panic!("{other:?}"),
                None => t.frame(),
            };
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    // One file: at once.
    let at = test.viewer.photo_position(4);
    test.input(Input::Secondary(at));
    test.rest();
    test.tap_control(Mouse, COPY_FILES);
    let one = copied(&mut test);
    assert!(one.len() == 1 && one[0].is_file(), "{one:?}");

    // Keys do the same for the photo that is selected.
    for key in [Key::CopyFile, Key::CopyJpeg] {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.tap(Mouse, test.viewer.photo_position(4));
        test.rest();
        test.input(Input::Key(key));
        let by_key = copied(&mut test);
        assert_eq!(by_key.len(), 1, "{by_key:?}");
    }
    test.input(Input::Key(Key::Home));
    test.rest();

    // Others can be converted, in the same line of the menu.
    test.input(Input::Secondary(at));
    test.rest();
    assert!(!test.there(COPY_JPEG), "it is one");
    test.input(Input::Key(Key::Escape));
    test.rest();
    let mut image = memories_codec::image::Image::new(300, 200);
    image.rgb.fill(90);
    let png = memories_codec::encode::png(&image).unwrap();
    std::fs::write(test.photos.join("other.png"), png).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the PNG", |t| {
        t.viewer.scene().base.len() == 10 && t.shared.progress().is_idle()
    });
    test.quiet();
    test.rest();
    let scene = test.viewer.scene();
    let index = (0..10).find(|i| scene.kinds(*i) == ["PNG"]).unwrap();
    for (kind, id, name) in [
        (Touch, COPY_JPEG, "other.jpg"),
        (Mouse, COPY_FILES, "other.png"),
    ] {
        // No card about the last copy lies on the photo.
        test.quiet();
        test.input(Input::Secondary(test.viewer.photo_position(index)));
        test.rest();
        test.picture("pair");
        let [left, right] = [COPY_FILES, COPY_JPEG].map(|id| test.viewer.target_rect(id).unwrap());
        assert!(left.y == right.y && left.x + left.w < right.x);
        assert!([left, right].iter().all(|r| r.w >= 47.9 && r.h >= 47.9));
        test.tap_control(kind, id);
        let files = copied(&mut test);
        assert!(files.len() == 1 && files[0].ends_with(name), "{files:?}");
        test.rest();
    }

    // A copy of it in another folder, so another menu asks which.
    std::fs::create_dir(test.photos.join("Backup")).unwrap();
    let copy = test.photos.join("Backup").join(one[0].file_name().unwrap());
    std::fs::copy(&one[0], &copy).unwrap();
    test.input(Input::Key(Key::Rescan));
    let both = |t: &Test| {
        let scene = t.viewer.scene();
        (0..scene.base.len()).find(|i| scene.copies_of(*i).len() == 2)
    };
    test.until("the copy", |t| {
        both(t).is_some() && t.shared.progress().is_idle()
    });
    test.quiet();
    test.rest();
    let mut each = Vec::new();
    for (kind, entry) in [(Touch, 1), (Mouse, 2), (Mouse, 0)] {
        let at = test.viewer.photo_position(both(&test).unwrap());
        test.input(Input::Secondary(at));
        test.rest();
        test.tap_control(kind, COPY_FILES);
        test.until("the second menu", |t| t.there(FILES + 2));
        assert!(!test.there(COPY_FILES) && !test.there(FILES + 3));
        test.rest();
        test.picture("files");
        test.tap_control(kind, FILES + entry);
        each.push(copied(&mut test));
    }
    let all = each.pop().unwrap();
    assert_eq!(all, each.concat(), "one, the other, and both");
    assert!(all.len() == 2 && all.contains(&one[0]) && all.contains(&copy));
}

/// Nobody wants to see what is between photos.
#[test]
fn the_wheel_leads_to_the_closest_photo() {
    let Some(mut test) = Test::new() else { return };
    let spots = [
        [400.0, 300.0],
        [20.0, 300.0],
        [700.0, 120.0],
        [300.0, 520.0],
    ];
    for at in spots {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.input(Input::Move(Mouse, 7, at));
        test.rest();
        let distance = |i: usize| {
            let [x, y] = test.viewer.photo_position(i);
            (x - at[0]).hypot(y - at[1])
        };
        let nearest = (0..9).min_by(|a, b| distance(*a).total_cmp(&distance(*b)));
        for _ in 0..14 {
            test.input(Input::Wheel(at, 1.0));
            test.rest();
        }
        assert_eq!(test.viewer.hovered(), nearest, "at {at:?}");
        // Without end, and still on it.
        for _ in 0..14 {
            test.input(Input::Wheel(at, 1.0));
            test.frame();
        }
        test.rest();
        let index = nearest.unwrap();
        let side = test.viewer.scene().base[index].width as f64 * test.viewer.view().zoom;
        let [x, y] = test.viewer.photo_position(index);
        let off = (x - at[0]).abs().max((y - at[1]).abs()) as f64;
        assert!(off < side / 2.0, "{off} of {side}");
    }
}

#[test]
fn originals_are_asked_for_while_the_camera_zooms_in() {
    let Some(mut test) = Test::new() else { return };
    assert!(test.shared.originals_asked().is_empty());
    assert!(test.longest(4) < 250.0, "{}", test.longest(4));
    // Turn the wheel, a notch in each frame.
    let mut notches = 0;
    while test.asked(4).is_empty() {
        assert!(notches < 20, "never asked");
        test.wheel(4, 1.0);
        test.unheard();
        notches += 1;
    }
    assert!(test.viewer.is_heading(), "the camera is still moving");
    // Before the 512 px thumbnail runs out.
    assert!(test.longest(4) < 512.0, "{}", test.longest(4));
    assert_eq!(test.asked(4), [900]);
    assert_eq!(test.shared.originals_asked().len(), 1, "only this one");

    // Zooming on keeps the load that runs.
    for _ in 0..12 {
        test.wheel(4, 1.0);
        for _ in 0..4 {
            test.unheard();
            assert_eq!(test.asked(4), [900]);
        }
    }
    for _ in 0..20 {
        test.unheard();
    }
    assert!(test.longest(4) > 512.0, "it fills the window");
    assert_eq!(test.asked(4), [900]);

    // Zooming out cancels it, as soon as the thumbnail is enough again.
    for _ in 0..24 {
        test.wheel(4, -1.0);
    }
    for _ in 0..30 {
        test.unheard();
    }
    assert!(test.longest(4) < 250.0);
    assert!(test.shared.originals_asked().is_empty());
}

#[test]
fn a_zoom_that_turns_to_another_photo_cancels_the_load() {
    let Some(mut test) = Test::new() else { return };
    let (first, other) = (0, 8);
    test.wheel(first, 9.0);
    for _ in 0..40 {
        test.unheard();
    }
    assert_eq!(test.asked(first).len(), 1);
    // Out again, and in on a photo far away.
    test.wheel(first, -12.0);
    for _ in 0..40 {
        test.unheard();
    }
    test.wheel(other, 13.0);
    for _ in 0..40 {
        test.unheard();
    }
    assert_eq!(test.asked(first), [0; 0]);
    assert_eq!(test.asked(other).len(), 1);
}

#[test]
fn opening_a_photo_asks_for_it_at_once() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Enter));
    test.unheard();
    let open = test.viewer.focused().unwrap();
    assert!(test.viewer.is_heading());
    assert!(test.longest(open) < 512.0);
    assert_eq!(test.asked(open), [900]);
}

#[test]
fn passing_many_photos_quickly_loads_none_of_them() {
    let Some(mut test) = Test::new() else { return };
    // Close enough that every photo in view needs its original.
    test.input(Input::Magnify([400.0, 300.0], 11.0));
    for _ in 0..30 {
        test.unheard();
    }
    let before = test.shared.originals_asked();
    assert!(!before.is_empty());
    assert!(before.len() < 9, "not the whole library");

    let new = |test: &Test| {
        let asked = test.shared.originals_asked();
        asked.iter().filter(|a| !before.contains(a)).count()
    };
    // Dragged, with frames in which the pointer did not move.
    for i in 0..60 {
        if i % 3 != 2 {
            let direction = if i < 30 { 1.0 } else { -1.0 };
            test.input(Input::Scroll(40.0 * direction, 25.0 * direction));
        }
        test.unheard();
        assert_eq!(new(&test), 0, "frame {i}");
    }
    // Flung.
    test.input(Input::Down(Touch, 7, [700.0, 500.0]));
    for i in 1..6 {
        test.input(Input::Move(Touch, 7, [700.0 - 100.0 * i as f32, 500.0]));
        test.unheard();
    }
    test.input(Input::Up(Touch, 7, [200.0, 500.0]));
    for i in 0..10 {
        test.unheard();
        assert_eq!(new(&test), 0, "frame {i}");
    }
    // Going to one of them loads it.
    for _ in 0..100 {
        test.unheard();
    }
    test.input(Input::Key(Key::Enter));
    for _ in 0..40 {
        test.unheard();
    }
    let open = test.viewer.focused().unwrap();
    assert_eq!(test.asked(open).len(), 1);
}

#[test]
fn an_original_fades_in_over_the_thumbnail_by_time() {
    let Some(mut test) = Test::new() else { return };
    for rate in [30.0, 144.0] {
        // Each rate on a photo of its own, which has no original yet.
        let index = if rate == 30.0 { 0 } else { 4 };
        test.step = 1.0 / 60.0;
        test.input(Input::Key(Key::Home));
        test.rest();
        test.step = 1.0 / rate;
        let photo = test.viewer.scene().photo_id(index);
        // It arrives in the middle of a zoom, which goes on.
        test.wheel(index, 5.0);
        test.unheard();
        test.give(index, 450, false);
        let start = test.now + test.step;
        let (mut last, mut took) = (0.0, None);
        loop {
            test.unheard();
            let layers = test.viewer.layers(index);
            let (top, alpha) = *layers.last().unwrap();
            assert_eq!(top, Layer::Original, "{layers:?}");
            // It begins and ends gently. How long it takes depends on how soft the thumbnail
            // is, and not on the number of frames.
            if (0.05..0.95).contains(&alpha) {
                let share = 0.5 - ((1.0 - 2.0 * alpha as f64).asin() / 3.0).sin();
                let whole = (test.now - start) / share;
                assert!((0.17..0.36).contains(&whole), "{alpha}: {whole}");
                assert!(took.is_none_or(|took: f64| (took - whole).abs() < 0.01));
                took = Some(whole);
            }
            assert!(alpha >= last);
            last = alpha;
            if alpha == 1.0 {
                assert_eq!(layers.len(), 1, "nothing is needed below");
                break;
            }
            // The thumbnail stays below, opaque, in the same place.
            assert_eq!(layers.len(), 2, "{layers:?}");
            assert!(matches!(layers[0].0, Layer::Thumb(_) | Layer::Tiny));
            assert_eq!(layers[0].1, 1.0);
            assert_eq!(test.shared.original_opacity(photo, test.now), Some(alpha));
        }

        // A sharper one fades in over the softer one, not over the thumbnail.
        test.give(index, 900, true);
        let mut alphas = Vec::new();
        loop {
            test.unheard();
            let layers = test.viewer.layers(index);
            let (top, alpha) = *layers.last().unwrap();
            assert_eq!(top, Layer::Original);
            alphas.push(alpha);
            if alpha == 1.0 {
                assert_eq!(layers.len(), 1);
                break;
            }
            assert_eq!(layers[..layers.len() - 1], [(Layer::Previous, 1.0)]);
        }
        assert_eq!(alphas[0], 0.0);
        let time = (alphas.len() - 1) as f64 / rate;
        assert!((0.17..0.40).contains(&time), "{alphas:?}");
        assert!(alphas.windows(2).all(|a| a[0] < a[1]), "{alphas:?}");
    }
}

impl Test {
    /// The last frame, in rows of `(SIZE[0] * 4).next_multiple_of(256)` bytes.
    pub(crate) fn pixels(&self) -> Vec<u32> {
        assert_eq!(self.texture.width(), SIZE[0], "use Test::with_pixels");
        let test = self;
        let row = SIZE[0] * 4;
        assert_eq!(row % 256, 128, "rows need padding to 256 bytes");
        let padded = row.next_multiple_of(256);
        let buffer =
            memories_gpu::storage_buffer(&test.gpu, "pixels", (padded / 4 * SIZE[1]) as u64);
        let mut encoder = test.gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            test.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: None,
                },
            },
            test.texture.size(),
        );
        test.gpu.queue.submit([encoder.finish()]);
        test.gpu.read_u32(&buffer)
    }

    /// Green of the last frame.
    pub(crate) fn green(&self) -> impl Fn(i32, i32) -> i32 {
        let pixels = self.pixels();
        let row = (SIZE[0] * 4).next_multiple_of(256) as usize / 4;
        move |x, y| (pixels[y as usize * row + x as usize] >> 8 & 255) as i32
    }
}

#[test]
fn an_original_lines_up_with_its_thumbnail() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let index = 4;
    // Large at once, so that only a small thumbnail is there to be stretched.
    let at = test.viewer.photo_position(index);
    test.input(Input::Magnify(at, 700.0 / test.longest(index) as f32));
    // The photo comes to rest first, without the sharper file.
    for _ in 0..30 {
        test.unheard();
    }
    let layers = test.viewer.layers(index);
    let [(Layer::Thumb(px), _)] = layers[..] else {
        panic!("expected a thumbnail, not {layers:?}");
    };
    assert!(px <= 256, "{px}");
    let thumbnail = test.green();

    // Which of the files it is.
    let [cx, cy] = test.viewer.photo_position(index);
    let width = test.longest(index) as f32;
    let [left, top] = [cx - width / 2.0, cy - width / 3.0];
    let decode = |seed| {
        let file = std::fs::read(test.photos.join(format!("{seed}.jpg"))).unwrap();
        memories_codec::image::decode(&file).unwrap()
    };
    let unlike = |image: &memories_codec::image::Image| -> i32 {
        let mut total = 0;
        for y in (25..600).step_by(50) {
            for x in (25..900).step_by(50) {
                let at = |start: f32, v: i32| (start + v as f32 * width / 900.0) as i32;
                let (sx, sy) = (at(left, x), at(top, y));
                if (0..800).contains(&sx) && (0..600).contains(&sy) {
                    let green = image.rgb[(y * 900 + x) as usize * 3 + 1];
                    total += (thumbnail(sx, sy) - green as i32).abs();
                }
            }
        }
        total
    };
    let image = (0..9).map(decode).min_by_key(unlike).unwrap();

    let photo = test.viewer.scene().photo_id(index);
    let rgb = image.rgb.as_chunks::<3>().0.iter();
    test.shared.give_original(Original {
        key: 0,
        photo,
        width: 900,
        height: 600,
        orientation: 1,
        rgba: rgb.flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        full: true,
        substitute: false,
    });
    for _ in 0..30 {
        test.unheard();
    }
    assert_eq!(test.viewer.layers(index), [(Layer::Original, 1.0)]);
    let original = test.green();

    // In strips along the edges, both match best without any shift.
    let inside = |at: f32, side: i32| (at as i32).clamp(4, side - 5);
    let right = inside(left + width, 800);
    let bottom = inside(top + width * 2.0 / 3.0, 600);
    let (left, top) = (inside(left, 800), inside(top, 600));
    let strips = [
        (left + 4..left + 60, top + 4..bottom - 4),
        (right - 60..right - 4, top + 4..bottom - 4),
        (left + 4..right - 4, top + 4..top + 60),
        (left + 4..right - 4, bottom - 60..bottom - 4),
    ];
    for (i, (across, down)) in strips.into_iter().enumerate() {
        let difference = |[dx, dy]: [i32; 2]| -> i64 {
            let columns = across.clone();
            let pairs = columns.flat_map(|x| down.clone().map(move |y| (x, y)));
            pairs
                .map(|(x, y)| (original(x, y) - thumbnail(x + dx, y + dy)).abs() as i64)
                .sum()
        };
        // Across the strips at the sides, down in the others.
        let shifts = (-3..=3).map(|d| if i < 2 { [d, 0] } else { [0, d] });
        let best = shifts.min_by_key(|&shift| difference(shift));
        // The thumbnail is too blurry to tell less than a pixel.
        let [dx, dy] = best.unwrap();
        eprintln!("strip {i}: {dx} {dy}");
        assert!(dx.abs() <= 1 && dy.abs() <= 1, "strip {i}: {dx} {dy}");
    }
}

#[test]
fn originals_are_turned_as_their_orientation_says() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    // Nothing moves by itself, which would move what is compared.
    let mut new = test.shared.preferences().clone();
    new.still = true;
    test.shared.change_preferences(new);
    test.rest();
    let index = 4;
    let at = test.viewer.photo_position(index);
    test.input(Input::Magnify(at, 600.0 / test.longest(index) as f32));
    // Clear of the buttons.
    test.input(Input::Scroll(400.0 - at[0], 300.0 - at[1]));
    test.unheard();
    let photo = test.viewer.scene().photo_id(index);
    // Stored 3 by 2, each sixth of it with a brightness of its own.
    const WIDTH: u32 = 300;
    const HEIGHT: u32 = 200;
    let value = |x: u32, y: u32| (40 + 35 * (x / 100 + 3 * (y / 100))) as u8;
    let pixels = (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y)));
    let rgba: Vec<u8> = pixels
        .flat_map(|(x, y)| [value(x, y), value(x, y), value(x, y), 255])
        .collect();
    let grey = memories_codec::image::Image {
        width: WIDTH,
        height: HEIGHT,
        rgb: rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect(),
    };
    for orientation in 1..=8 {
        test.shared.give_original(Original {
            key: 0,
            photo,
            // Each replaces the last one, which only a sharper one does.
            width: WIDTH,
            height: HEIGHT,
            orientation,
            rgba: rgba.clone(),
            full: true,
            substitute: true,
        });
        for _ in 0..60 {
            test.unheard();
        }
        let green = test.green();
        let upright = grey.clone().oriented(orientation);
        // The place of the photo keeps its shape, so compare in shares of it.
        let [cx, cy] = test.viewer.photo_position(index);
        let width = test.longest(index) as f32;
        let height = width * 2.0 / 3.0;
        for (column, row) in (0..6).flat_map(|c| (0..6).map(move |r| (c, r))) {
            let share = |i: u32| (2 * i + 1) as f32 / 12.0;
            let x = (cx - width / 2.0 + share(column) * width) as i32;
            let y = (cy - height / 2.0 + share(row) * height) as i32;
            let from = (share(row) * upright.height as f32) as u32 * upright.width
                + (share(column) * upright.width as f32) as u32;
            let expected = upright.rgb[from as usize * 3] as i32;
            // Away from the borders between the sixths.
            let border = |i: u32, side: u32| {
                let at = share(i) * side as f32;
                (at % 100.0).min(100.0 - at % 100.0) < 6.0
            };
            if border(column, upright.width) || border(row, upright.height) {
                continue;
            }
            let shown = green(x, y);
            assert!(
                (shown - expected).abs() <= 2,
                "orientation {orientation} at {column},{row}: {shown} {expected}"
            );
        }
    }
}

#[test]
fn the_neighbors_of_an_open_photo_are_made_ready() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(4);
    test.double_tap(Mouse, at);
    let open = test.viewer.focused().expect("a photo is open");
    assert!(open > 0 && open < 8, "{open}");
    let ids: Vec<_> = (0..9).map(|i| test.viewer.scene().photo_id(i)).collect();
    test.until("both neighbors", |t| {
        let there = |i: usize| t.shared.original_size(ids[i]).is_some();
        there(open - 1) && there(open) && there(open + 1)
    });
    // Going to one asks for nothing more of it, and it fades in as it comes.
    test.input(Input::Key(Key::Right));
    let mut alphas = Vec::new();
    for _ in 0..60 {
        test.unheard();
        assert_eq!(test.asked(open + 1), [0; 0]);
        let layers = test.viewer.layers(open + 1);
        if let Some(&(Layer::Original, alpha)) = layers.last() {
            alphas.push(alpha);
        }
    }
    assert!(alphas.windows(2).all(|a| a[0] <= a[1]), "{alphas:?}");
    assert_eq!(alphas.last(), Some(&1.0));
}

/// The photos that were viewed last stay in memory, with all of their pixels.
#[test]
fn coming_back_to_a_photo_reads_nothing_again() {
    let Some(mut test) = Test::new() else { return };
    let known: Vec<_> = (0..9).map(|i| test.viewer.scene().photo_id(i)).collect();
    let file = jpeg(&JpegSpec {
        width: 3000,
        height: 2000,
        seed: 77,
        ..Default::default()
    });
    std::fs::write(test.photos.join("large.jpg"), file).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the large photo", |t| {
        t.viewer.scene().base.len() == 10 && t.shared.progress().is_idle()
    });
    test.quiet();
    test.rest();
    let scene = test.viewer.scene();
    let large = (0..10)
        .find(|&i| !known.contains(&scene.photo_id(i)))
        .unwrap();
    let photo = scene.photo_id(large);
    let at = test.viewer.photo_position(large);
    // A new layout between the taps would move the photo away from under them.
    for _ in 0..2 {
        test.input(Input::Down(Mouse, 7, at));
        test.unheard();
        test.input(Input::Up(Mouse, 7, at));
        test.unheard();
    }
    test.rest();
    assert_eq!(test.viewer.focused(), Some(large));
    // First what the window needs, then the rest, without zooming in.
    test.until("some of it", |t| t.shared.original_size(photo).is_some());
    test.until("all of it", |t| t.shared.original_size(photo) == Some(3000));

    for _ in 0..2 {
        test.input(Input::Key(Key::Home));
        for _ in 0..90 {
            test.unheard();
            assert_eq!(test.asked(large), [0; 0], "zooming out");
        }
        for _ in 0..30 {
            test.wheel(large, 1.0);
            for _ in 0..3 {
                test.unheard();
                assert_eq!(test.asked(large), [0; 0], "zooming in");
            }
        }
        assert!(test.longest(large) > 512.0, "{}", test.longest(large));
        assert_eq!(test.shared.original_size(photo), Some(3000));
    }
}

/// Every key, and a tap, a long press and the wheel all over the window.
pub(crate) fn try_everything(test: &mut Test) {
    use Key::*;
    let keys = [
        Left,
        Right,
        Up,
        Down,
        Plus,
        Minus,
        Home,
        Enter,
        Left,
        Right,
        Menu,
        Escape,
        AddToGroup,
        Escape,
        Keywords,
        Escape,
        Rename,
        Escape,
        Undo,
        Redo,
        Help,
        Help,
        Search,
        Escape,
        Timeline,
        Timeline,
        Select,
        Escape,
        Flag(true),
        Flag(false),
        Digit(0),
        Digit(3),
        Digit(7),
        NextTab(false),
        NextTab(true),
        CloseTab,
        Backspace,
        Rescan,
        FindDuplicates,
        Remove,
        Digit(1),
        Right,
        Down,
        Escape,
        Debug,
        Settings,
        Tab(false),
        Tab(true),
        Settings,
        Debug,
        Escape,
        Escape,
        Home,
    ];
    for key in keys {
        test.input(Input::Key(key));
        test.frame();
    }
    for at in [[400.0, 300.0], [100.0, 500.0], [799.0, 599.0], [0.0, 0.0]] {
        for input in [
            Input::Wheel(at, 3.0),
            Input::Wheel(at, -60.0),
            Input::Wheel(at, 60.0),
            Input::Secondary(at),
            Input::Key(Escape),
            Input::Magnify(at, 0.5),
            Input::Scroll(1e6, -1e6),
            Input::Down(Touch, 1, at),
            Input::Up(Touch, 1, at),
            Input::Cancel,
            Input::Key(Home),
        ] {
            test.input(input);
            test.frame();
        }
    }
    test.viewer.take_actions();
    let view = test.viewer.view();
    assert!(view.x.is_finite() && view.y.is_finite() && view.zoom.is_finite() && view.zoom > 0.0);
}

#[test]
fn none_one_and_two_photos() {
    let Some(mut test) = Test::new() else { return };
    let file = |i: usize| test.photos.join(format!("{i}.jpg"));
    let files: Vec<_> = (0..9).map(file).collect();
    // From nine down to one, while everything is tried.
    for left in [2, 1] {
        files[left..]
            .iter()
            .for_each(|file| drop(std::fs::remove_file(file)));
        test.input(Input::Key(Key::Rescan));
        test.until("fewer photos", |t| t.viewer.scene().base.len() == left);
        try_everything(&mut test);
        test.input(Input::Key(Key::Home));
        test.unheard();
        test.rest();
        // They are where they can be seen, and large enough to recognize.
        for i in 0..left {
            let [x, y] = test.viewer.photo_position(i);
            assert!(
                (0.0..800.0).contains(&x) && (0.0..600.0).contains(&y),
                "{x} {y}"
            );
        }
        assert!(
            test.viewer.view().zoom > 60.0,
            "{}",
            test.viewer.view().zoom
        );
    }
    // One photo that is open when it goes away with its folder.
    test.input(Input::Key(Key::Enter));
    test.frame();
    assert_eq!(test.viewer.focused(), Some(0));
    let empty = test.photos.parent().unwrap().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let folder = test.shared.folders()[0].id;
    test.shared.folder_picked(None, empty);
    test.until("the empty folder", |t| t.shared.folders().len() == 2);
    test.forget(folder);
    test.until("no photo", |t| t.viewer.scene().base.is_empty());
    assert_eq!(test.viewer.focused(), None);
    try_everything(&mut test);
    // Nothing moves where nothing is.
    test.unheard();
    test.rest();
    assert!(test.viewer.target_rect(SETTINGS).is_some());
}

#[test]
fn menus_are_always_completely_on_the_screen() {
    let Some(mut test) = Test::new() else { return };
    // Only where things end up matters here.
    test.step = 0.2;
    // A photo with a group of its own, a group around it, and stars has the longest.
    let photo = test.viewer.scene().photo_id(0);
    test.input(Input::Key(Key::Enter));
    test.rest();
    test.input(Input::Key(Key::Digit(4)));
    test.until("stars", |t| !t.viewer.scene().marks.is_empty());
    assert!(test
        .viewer
        .scene()
        .snapshot
        .photos
        .position(photo)
        .is_some());
    for (size, scale) in [
        ([800.0, 600.0], 1.0),
        ([1203.0, 590.0], 1.5),
        ([320.0, 640.0], 1.0),
        ([640.0, 320.0], 1.0),
        ([320.0, 320.0], 1.0),
        ([2560.0, 1440.0], 2.0),
    ] {
        test.viewer.resize(size, scale);
        // The window reaches beyond the edge of the screen on one side, or not.
        for off in [
            [0.0; 4],
            [0.0, 0.0, 0.0, 90.0],
            [60.0, 0.0, 0.0, 0.0],
            [0.0, 50.0, 40.0, 0.0],
        ] {
            test.viewer.set_off_screen(off);
            for (x, y) in [
                (0.02, 0.98),
                (0.98, 0.98),
                (0.5, 0.99),
                (0.99, 0.5),
                (0.5, 0.5),
            ] {
                test.input(Input::Key(Key::Home));
                test.rest();
                // The photo goes to where the menu is wanted. Close by, because the
                // cloud cannot be moved out of the window.
                let from = test.viewer.photo_position(0);
                test.input(Input::Magnify(from, 12.0));
                let at = [x * size[0], y * size[1]];
                test.input(Input::Scroll(at[0] - from[0], at[1] - from[1]));
                test.frame();
                // A panel that is just there, such as the line with a message while it
                // moves, keeps the click for itself.
                if test.viewer.is_over_interface(at) {
                    continue;
                }
                test.input(Input::Secondary(at));
                assert!(test.viewer.has_popup(), "no menu at {at:?} of {size:?}");
                for _ in 0..3 {
                    test.frame();
                }
                let area = test.viewer.menu_rect().unwrap();
                let place = format!("{area:?} at {at:?} of {size:?}, {off:?} beyond");
                assert!(area.w > 40.0 && area.h > 40.0, "{place}");
                assert!(area.x >= off[0] && area.y >= off[1], "{place}");
                assert!(area.x + area.w <= size[0] - off[2] + 0.01, "{place}");
                assert!(area.y + area.h <= size[1] - off[3] + 0.01, "{place}");
                // So is everything in it.
                for id in 910..1000 {
                    let Some(entry) = test.viewer.target_rect(id) else {
                        continue;
                    };
                    let inside = entry.y >= area.y && entry.y + entry.h <= area.y + area.h + 0.01;
                    assert!(inside, "entry {id} {entry:?} is not in {place}");
                }
                test.input(Input::Key(Key::Escape));
                test.rest();
            }
        }
    }
}

/// Opens every part of the interface in windows of all shapes.
#[test]
fn everything_fits_into_every_window() {
    let Some(mut test) = Test::new() else { return };
    test.add_places(&[[41.9, 12.5]]);
    test.step = 0.2;
    let sizes = [
        ([1280.0, 800.0], 1.0),
        ([1203.0, 590.0], 1.5),
        ([320.0, 320.0], 1.0),
        ([360.0, 780.0], 1.0),
        ([780.0, 360.0], 1.0),
        ([200.0, 150.0], 1.0),
        ([90.0, 700.0], 1.0),
        ([5120.0, 720.0], 1.0),
        ([1080.0, 3840.0], 1.0),
        ([3840.0, 2160.0], 1.0),
        ([7680.0, 4320.0], 1.0),
        ([1.0, 1.0], 1.0),
        ([1000.0, 700.0], 3.0),
    ];
    let mut wrong = Vec::new();
    let mut check = |test: &mut Test, what: &str, size: [f32; 2], scrolls: bool| {
        test.rest();
        let mut seen = std::collections::HashSet::new();
        for (id, rect) in test.viewer.targets() {
            // One would answer for the other.
            if !seen.insert(id) {
                wrong.push(format!("{what}: two controls have the number {id}"));
            }
            // What is scrolled away has no size.
            let hidden = rect.w <= 0.0 || rect.h <= 0.0;
            let inside = rect.x >= -0.5
                && rect.x + rect.w <= size[0] + 0.5
                && rect.y >= -0.5
                && rect.y + rect.h <= size[1] + 0.5;
            if hidden && !scrolls || !hidden && !inside {
                wrong.push(format!("{what}: {id} at {rect:?} in {size:?}"));
            }
        }
        if let Some(rect) = test.viewer.overlay_rect() {
            if rect.x + rect.w > size[0] || rect.y + rect.h > size[1] {
                wrong.push(format!("{what}: overlay {rect:?} in {size:?}"));
            }
        }
    };
    for (size, scale) in sizes {
        test.viewer.resize(size, scale);
        let usual = size[0].min(size[1]) >= 100.0;
        test.input(Input::Key(Key::Home));
        check(&mut test, "nothing open", size, false);
        // Tabs, and the overlay at the same time.
        test.viewer
            .set_tabs(&["Library", "A very long name of a group", "Third"], 1);
        test.input(Input::Key(Key::Debug));
        check(&mut test, "tabs", size, false);
        test.input(Input::Key(Key::Settings));
        check(&mut test, "settings", size, true);
        test.input(Input::Key(Key::Settings));
        test.viewer.set_tabs(&["Library"], 0);
        test.input(Input::Key(Key::Debug));
        test.input(Input::Key(Key::Help));
        check(&mut test, "the shortcuts", size, false);
        test.input(Input::Key(Key::Help));
        test.input(Input::Key(Key::Map));
        check(&mut test, "the map", size, false);
        test.input(Input::Key(Key::Right));
        assert!(test.viewer.map_chosen().is_some() || !usual);
        check(&mut test, "a place on the map", size, false);
        test.input(Input::Key(Key::Map));
        test.rest();
        test.input(Input::Key(Key::Sort));
        check(&mut test, "sorting", size, false);
        if let Some(at) = test.viewer.target_rect(SORT_NUMBERS) {
            test.tap(Mouse, at.center());
            check(&mut test, "sorting into groups", size, false);
            let at = test.viewer.target_rect(SORT_NUMBERS).unwrap();
            test.tap(Mouse, at.center());
        }
        for _ in 0..10 {
            test.input(Input::Key(Key::Right));
        }
        check(&mut test, "the end of sorting", size, false);
        test.input(Input::Key(Key::Sort));
        test.rest();
        // An open photo, the menu, and the question for a group.
        test.input(Input::Key(Key::Enter));
        check(&mut test, "a photo", size, false);
        if usual {
            test.input(Input::Key(Key::Menu));
            check(&mut test, "the menu", size, false);
            test.input(Input::Key(Key::Escape));
            test.input(Input::Key(Key::AddToGroup));
            check(&mut test, "the group", size, false);
            test.input(Input::Key(Key::Escape));
            test.input(Input::Key(Key::Home));
            test.input(Input::Key(Key::Search));
            check(&mut test, "the search", size, true);
            test.input(Input::Key(Key::Escape));
            test.input(Input::Key(Key::Select));
            check(&mut test, "choosing", size, false);
            test.input(Input::Key(Key::Escape));
            test.viewer.dropped(vec![test.photos.clone()]);
            check(&mut test, "the import", size, false);
            test.input(Input::Key(Key::Escape));
            test.viewer.dropped(vec!["a.lrcat".into()]);
            check(&mut test, "Lightroom", size, false);
            test.input(Input::Key(Key::Escape));
        }
        test.input(Input::Key(Key::Home));
        test.rest();
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // A very large screen shows the same, only larger.
    test.viewer.resize([7680.0, 4320.0], 1.0);
    assert!(test.viewer.scale() > 3.0);
    test.rest();
    assert!(test.viewer.target_rect(SETTINGS).unwrap().w > 3.0 * 48.0);
}
