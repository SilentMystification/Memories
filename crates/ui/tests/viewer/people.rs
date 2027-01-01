use super::*;

/// A picture of one color for each person, from left to right.
pub(crate) fn write_faces(path: &Path, faces: &[[u8; 3]]) {
    let (width, height) = (300 * faces.len() as u32, 300);
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    let row: Vec<u8> = faces.iter().flat_map(|face| face.repeat(300)).collect();
    writer.write_image_data(&row.repeat(300)).unwrap();
    writer.finish().unwrap();
}

#[test]
fn people_are_named_confirmed_and_denied() {
    std::thread::scope(|threads| {
        for kind in BY_TOUCH {
            threads.spawn(move || name_people(kind));
        }
    });
}

/// Six photos of three people, and a model that tells them apart by their colors.
fn with_faces() -> Option<Test> {
    use memories_faces::sample::Colors;
    let write = |photos: &Path| {
        let (red, green) = (|n: u8| [200 + n, 0, 0], |n: u8| [0, 200 + n, 0]);
        let blue = |n: u8| [0, 0, 200 + n];
        let all: [&[[u8; 3]]; 6] = [
            &[red(1), green(1)],
            &[red(2)],
            &[red(3), blue(3)],
            &[green(4)],
            &[green(5), blue(5)],
            &[red(6), green(6), blue(6)],
        ];
        for (i, faces) in all.iter().enumerate() {
            write_faces(&photos.join(format!("{i}.png")), faces);
        }
    };
    let start = |dir: &Path| {
        let models: memories_engine::OpenFaces =
            Arc::new(|_, _, _| Ok((Box::new(Colors), Box::new(Colors))));
        Engine::with_faces(dir.join("data"), GpuImport::Off, models, waker())
    };
    Test::with_photos(SIZE, 6, write, start)
}

pub(crate) fn name_people(kind: PointerKind) {
    use memories_engine::{face_model, FACE_MODELS};
    const FACES: u64 = 1734;
    const FACE_MODEL: u64 = 1769;
    const FORGET_FACES: u64 = 1662;
    const PEOPLE: u64 = 1768;
    const CLOSE: u64 = 5003;
    const BACK: u64 = 1901;
    const TABS: u64 = 1902;
    const NAME: u64 = 1906;
    const YES: u64 = 1907;
    const NO: u64 = 1908;
    const IGNORE: u64 = 1909;
    const LEAVE_OUT: u64 = 1910;
    const TILES: u64 = 2000;
    let Some(mut test) = with_faces() else {
        return;
    };
    assert_eq!(
        face_model(&test.shared.preferences().face_model),
        &FACE_MODELS[0]
    );
    let photos = |t: &Test, name: &str| {
        let person = t.viewer.scene().snapshot.fields.person(name);
        person.map_or(0, |person| person.photos.len())
    };
    let color = |test: &mut Test, tile: u64| {
        test.rest();
        let [x, y] = test.center(TILES + tile);
        // Above the name, and beside the middle.
        let pixels = test.pixels();
        let at = pixels[(y as usize - 20) * SIZE[0] as usize + x as usize];
        let [r, g, b, _] = at.to_le_bytes();
        (0..3).max_by_key(|i| [r, g, b][*i]).unwrap()
    };

    // Off until the user wants it.
    let library = |test: &mut Test, kind| {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.tap_control(kind, SETTINGS);
        test.rest();
        // The tab of the library.
        test.tap_control(kind, 82);
        test.rest();
    };
    const PERSON: u64 = 4327;
    assert!(!test.there(PERSON));
    library(&mut test, kind);
    assert!(!test.there(FACE_MODEL) && !test.there(FORGET_FACES));
    test.tap_control(kind, PEOPLE);
    test.picture("people");
    test.until("the faces", |t| {
        t.viewer.scene().snapshot.photos.faces.len() == 11
    });
    test.rest();
    test.tap_control(kind, FACE_MODEL);
    test.until("the groups", |t| t.there(TILES + 2));
    test.input(Input::Key(Key::Escape));
    test.rest();
    // The same from the button above the photos, which is there from now on.
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.tap_control(kind, PERSON);
    test.until("the groups again", |t| t.there(TILES + 2));
    // Three people without a name, the most frequent ones first.
    assert!(!test.there(TILES + 3) && !test.there(NAME));
    let first = color(&mut test, 0);
    assert_eq!(color(&mut test, 2), 2);
    test.tap_control(kind, TILES);
    assert_eq!(color(&mut test, 3), first, "the same person");
    // One is left out, and the others get a name.
    test.tap_control(kind, TILES + 1);
    test.tap_control(kind, LEAVE_OUT);
    assert!(!test.there(TILES + 3));
    test.tap_control(kind, NAME);
    test.write("Ruby");
    test.input(Input::Key(Key::Enter));
    test.until("Ruby", |t| photos(t, "Ruby") == 3);
    test.rest();
    // The one that was left out is a guess for her now.
    test.tap_control(kind, TABS);
    test.until("the guess", |t| t.there(TILES) && !t.there(TILES + 1));
    test.tap_control(kind, TILES);
    test.until("to check", |t| t.there(YES));
    assert_eq!(color(&mut test, 0), first);
    test.tap_control(kind, YES);
    test.until("all of her", |t| photos(t, "Ruby") == 4);
    test.rest();
    assert!(
        !test.there(YES) && test.there(TILES + 3),
        "nothing to check"
    );
    // One was a mistake.
    test.tap_control(kind, TILES + 2);
    test.tap_control(kind, NO);
    test.until("one less", |t| photos(t, "Ruby") == 3);
    test.input(Input::Key(Key::Undo));
    test.until("undone", |t| photos(t, "Ruby") == 4);
    test.rest();
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(!test.there(BACK), "everyone");

    // Those whom nobody knows are not shown any more.
    test.tap_control(kind, TABS + 1);
    test.until("two", |t| t.there(TILES + 1) && !t.there(TILES + 2));
    test.tap_control(kind, TILES + 1);
    test.tap_control(kind, IGNORE);
    test.until("one", |t| t.there(TILES) && !t.there(TILES + 1));
    test.tap_control(kind, CLOSE);
    test.rest();
    assert!(!test.there(CLOSE));

    // From a photo.
    let scene = test.viewer.scene();
    let both =
        (0..6).find(|i| scene.snapshot.photos.width[scene.layout.photos[*i].row as usize] == 900);
    let at = test.viewer.photo_position(both.unwrap());
    test.menu(kind, at);
    test.tap_control(kind, FACES);
    test.rest();
    assert!(
        test.there(TILES + 1) && !test.there(TILES + 2),
        "one is ignored"
    );
    test.tap_control(kind, TILES + 1);
    test.tap_control(kind, NAME);
    test.write("Gina");
    test.input(Input::Key(Key::Enter));
    test.until("Gina", |t| photos(t, "Gina") == 1);
    test.rest();
    test.tap_control(kind, CLOSE);
    test.rest();

    // Turning it off asks what happens to what was found. First it only turns it off.
    library(&mut test, kind);
    test.tap_control(kind, PEOPLE);
    test.rest();
    assert!(test.viewer.has_question() && test.shared.preferences().people);
    test.picture("off");
    test.tap_control(kind, ROWS + 1);
    test.until("off", |t| !t.shared.preferences().people);
    assert_eq!(test.viewer.scene().snapshot.photos.faces.len(), 11);
    test.input(Input::Key(Key::Escape));
    test.rest();
    // It can still be deleted. A second question follows, whose button has to be held.
    library(&mut test, kind);
    test.tap_control(kind, FORGET_FACES);
    test.rest();
    test.tap_control(kind, ROWS + 1);
    test.rest();
    test.viewer.take_actions();
    let okay = test.center(ROWS + 1);
    test.tap(kind, okay);
    assert!(test.viewer.has_question(), "a tap is not enough");
    test.input(Input::Down(kind, 7, okay));
    for _ in 0..4 * 60 {
        test.frame();
    }
    test.picture("held");
    assert_eq!(test.viewer.take_actions(), []);
    // Letting go begins anew.
    test.input(Input::Up(kind, 7, okay));
    test.rest();
    const IN_BACKUPS: u64 = 3030;
    let backups = kind == Mouse;
    if backups {
        test.tap_control(kind, IN_BACKUPS);
    }
    test.input(Input::Down(kind, 7, okay));
    for _ in 0..6 * 60 {
        test.frame();
    }
    let what = memories_engine::EraseFaces::Everything;
    let expected = Action::EraseFaces(what, backups);
    assert_eq!(test.viewer.take_actions(), [expected]);
    test.input(Input::Up(kind, 7, okay));
    test.rest();
    assert!(!test.viewer.has_question());
}

/// Beside the test above, because both together take minutes on a slow computer.
#[test]
fn a_person_is_shown_year_by_year() {
    BY_TOUCH.into_iter().for_each(show_years);
}

fn show_years(kind: PointerKind) {
    const PEOPLE: u64 = 1768;
    const NAME: u64 = 1906;
    const YEARS: u64 = 1917;
    const BACK: u64 = 1901;
    const TABS: u64 = 1902;
    const TILES: u64 = 2000;
    const PERSON: u64 = 4327;
    const DAY: i64 = 86_400;
    let Some(mut test) = with_faces() else {
        return;
    };
    let test = &mut test;
    test.tap_control(kind, SETTINGS);
    test.rest();
    test.tap_control(kind, SETTINGS_TABS + 2);
    test.rest();
    test.tap_control(kind, PEOPLE);
    test.until("the faces", |t| {
        t.viewer.scene().snapshot.photos.faces.len() == 11
    });
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.tap_control(kind, PERSON);
    test.until("the groups", |t| t.there(TILES + 2));
    test.tap_control(kind, TILES);
    test.rest();
    test.tap_control(kind, NAME);
    test.write("Ruby");
    test.input(Input::Key(Key::Enter));
    test.until("Ruby", |t| {
        let ruby = t.viewer.scene().snapshot.fields.person("Ruby");
        ruby.is_some_and(|ruby| ruby.photos.len() == 4)
    });
    test.rest();
    // From those without a name to those with one.
    test.tap_control(kind, TABS);
    test.rest();
    test.tap_control(kind, TILES);
    test.rest();
    let open = |t: &Test| t.there(YEARS);
    assert!(!open(test), "without dates there are no years");
    let scene = test.viewer.scene();
    let photos = scene.snapshot.fields.person("Ruby").unwrap().photos.clone();
    // 2014, two in 2019, and 2024.
    for (photo, day) in photos.iter().zip([16_100, 17_950, 17_960, 19_800]) {
        let taken = memories_engine::Telling::Taken(Some(day * DAY));
        test.shared.tell(vec![*photo], taken);
    }
    test.until("the years", open);
    test.rest();
    test.tap_control(kind, YEARS);
    test.rest();
    test.picture("years");
    assert!(test.there(TILES + 2) && !test.there(TILES + 3) && !test.there(YEARS));
    // Back to all of the faces, and not to everyone.
    test.tap_control(kind, BACK);
    test.rest();
    assert!(test.there(TILES + 3) && test.there(YEARS));
    test.tap_control(kind, YEARS);
    test.rest();
    test.tap_control(kind, TILES + 1);
    test.until("the photos of 2019", |t| {
        t.viewer.scene().layout.photos.len() == 2
    });
    test.input(Input::Key(Key::Home));
    test.rest();
    test.tap_control(kind, LEAVE_SEARCH);
    test.until("all photos", |t| t.viewer.scene().layout.photos.len() == 6);
    test.rest();
    test.tap_control(kind, PERSON);
    test.rest();
    test.tap_control(kind, TILES);
    test.rest();
    assert!(test.there(YEARS));
}

/// The one in the middle stands for a burst, until the user chooses another one.
#[test]
fn another_shot_stands_for_a_burst() {
    const BURST: u64 = 954;
    const BURST_TOP: u64 = 1735;
    let write = |photos: &Path| {
        for seed in 0..6u64 {
            // The last one is alone, and picked.
            let taken = match seed {
                5 => "2024:06:02 12:00:00".to_owned(),
                _ => format!("2024:06:01 12:00:0{seed}"),
            };
            let file = jpeg(&JpegSpec {
                width: 600,
                height: 400,
                seed,
                exif: Some(Exif {
                    make: "Test",
                    model: "One",
                    taken: &taken,
                    orientation: 1,
                    gps: None,
                    shot: None,
                }),
                ..Default::default()
            });
            std::fs::write(photos.join(format!("{seed}.jpg")), file).unwrap();
        }
    };
    let start = |dir: &Path| Engine::undisturbed(dir.join("data"), GpuImport::Off, None, waker());
    // Two pictures of six photos.
    let Some(mut test) = Test::with_shown(UNSEEN, [6, 2], write, start) else {
        return;
    };
    let burst = |t: &Test| -> (memories_engine::PhotoId, Vec<memories_engine::PhotoId>) {
        let (top, all) = t.viewer.scene().bursts.iter().next().unwrap();
        (*top, all.clone())
    };
    let (top, all) = burst(&test);
    assert_eq!((all.len(), top), (5, all[2]), "the middle");
    let place = |t: &Test, photo| {
        let scene = t.viewer.scene();
        (0..scene.base.len()).find(|i| scene.photo_id(*i) == photo)
    };
    let alone = (0..2)
        .find(|i| test.viewer.scene().photo_id(*i) != top)
        .unwrap();
    let alone = test.viewer.scene().photo_id(alone);
    let at = test.viewer.photo_position(place(&test, alone).unwrap());
    test.menu(Mouse, at);
    test.tap_control(Mouse, 952);
    test.until("picked", |t| t.viewer.scene().marks.contains_key(&alone));
    for (kind, wanted) in [(Mouse, all[4]), (Touch, all[0])] {
        let (top, _) = burst(&test);
        let at = test.viewer.photo_position(place(&test, top).unwrap());
        test.menu(kind, at);
        assert!(!test.there(BURST_TOP), "only among the shots");
        test.viewer.take_actions();
        // The tab has to be there before the engine answers.
        let button = test.center(BURST);
        test.input(Input::Down(kind, 7, button));
        test.input(Input::Up(kind, 7, button));
        test.frame();
        let actions = test.viewer.take_actions();
        let [Action::OpenTab(id, _)] = actions[..] else {
            panic!("no tab: {actions:?}")
        };
        let view = Viewer::with_id(&test.shared, id, SIZE.map(|side| side as f32), 1.0);
        let main = std::mem::replace(&mut test.viewer, view);
        test.windows.push(main);
        test.until("the shots", |t| t.viewer.scene().base.len() == 5);
        test.rest();
        let at = test.viewer.photo_position(place(&test, wanted).unwrap());
        test.menu(kind, at);
        test.tap_control(kind, BURST_TOP);
        test.viewer = test.windows.pop().unwrap();
        test.until("the other one", |t| {
            t.viewer.scene().bursts.contains_key(&wanted)
        });
        test.rest();
        // Only one of them is picked, and nothing changes for other photos.
        let marks = &test.viewer.scene().marks;
        let picked = |id: &memories_engine::PhotoId| {
            marks.get(id).is_some_and(|mark| mark.picked == Some(true))
        };
        assert!(picked(&alone));
        assert_eq!(all.iter().filter(|id| picked(id)).count(), 1);
    }
}

/// Nothing changes until the user has said so.
#[test]
fn the_best_shot_of_a_burst_is_suggested() {
    const BEST_SHOT: u64 = 4397;
    const FOR_BURST: u64 = 3012;
    let write = |photos: &Path| {
        for seed in 0..5u64 {
            let taken = format!("2024:06:01 12:00:0{seed}");
            let file = jpeg(&JpegSpec {
                width: 600,
                height: 400,
                seed,
                // Only the fourth one has its fine details.
                quality: if seed == 3 { 95 } else { 3 },
                exif: Some(Exif {
                    make: "Test",
                    model: "One",
                    taken: &taken,
                    orientation: 1,
                    gps: None,
                    shot: None,
                }),
                ..Default::default()
            });
            std::fs::write(photos.join(format!("{seed}.jpg")), file).unwrap();
        }
    };
    let start = |dir: &Path| Engine::undisturbed(dir.join("data"), GpuImport::Off, None, waker());
    let pixels = match std::env::var_os("MEMORIES_PICTURES") {
        Some(_) => SIZE,
        None => UNSEEN,
    };
    let Some(mut test) = Test::with_shown(pixels, [5, 1], write, start) else {
        return;
    };
    let (top, all) = {
        let (top, all) = test.viewer.scene().bursts.iter().next().unwrap();
        (*top, all.clone())
    };
    assert_eq!(top, all[2], "the middle");
    test.menu(Mouse, test.viewer.photo_position(0));
    test.tap_control(Mouse, BEST_SHOT);
    test.until("the suggestion", |t| {
        t.viewer.target_rect(FOR_BURST).is_some()
    });
    test.rest();
    test.picture("best-shot");
    assert!(test.viewer.scene().marks.is_empty());
    assert!(test.viewer.scene().bursts.contains_key(&top));
    test.tap_control(Mouse, FOR_BURST);
    test.until("the sharp one", |t| {
        t.viewer.scene().bursts.contains_key(&all[3])
    });
}
