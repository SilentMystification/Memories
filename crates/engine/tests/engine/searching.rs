use super::*;

#[test]
fn everything_can_have_keywords() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    photos_of_a_journey(&photos);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(5);
    let country = Criterion::Location(Level::Country);
    group_by(&mut ui, &[country, Criterion::Day]);
    let find = |ui: &Ui, name: &str| {
        let group = ui.scene.labels.iter().position(|label| label == name);
        group
            .map(|group| ui.scene.thing(group as u32).unwrap())
            .unwrap()
    };
    assert_eq!(ui.scene.thing(0), None, "not everything together");
    // A country, a day in a country, and a photo.
    let (germany, day) = (find(&ui, "Germany"), find(&ui, "2024-06-03"));
    ui.engine.tag(germany.clone(), "Home");
    ui.engine.tag(day, "Holiday");
    let last = *ui.scene.snapshot.photos.id.last().unwrap();
    ui.engine.assign(vec![last], fields::KEYWORD, "holiday");
    let words = |ui: &Ui| -> Vec<(u64, String)> {
        let photos = 0..ui.scene.base.len();
        let mut words: Vec<_> = photos
            .flat_map(|i| {
                let id = ui.scene.photo_id(i).0;
                let words = ui.scene.keywords(i).into_iter();
                words.map(move |value| (id, value.name.clone()))
            })
            .collect();
        words.sort();
        words
    };
    ui.until("the keywords", |ui| words(ui).len() == 4);
    let holidays: Vec<_> = words(&ui)
        .into_iter()
        .filter(|w| w.1 == "Holiday")
        .collect();
    assert_eq!(holidays.len(), 2);
    let group = ui
        .scene
        .labels
        .iter()
        .position(|label| label == "Germany")
        .unwrap();
    assert_eq!(ui.scene.keywords_of(group as u32)[0].name, "Home");

    // They are a grouping like others, and what groups stand for does not depend on
    // the grouping of the moment.
    let field = ui.scene.snapshot.fields.keywords().unwrap();
    group_by(&mut ui, &[Criterion::Field(field)]);
    let expected = [("Holiday", 2), ("Home", 2), ("No keyword", 1)];
    assert_eq!(sizes(&ui.scene, 1), expected);

    // All that have one, also those that come later.
    let values = ui.scene.snapshot.fields.values_of(field);
    let home = values.iter().find(|v| v.name == "Home").unwrap().id;
    let view = View {
        title: "Home".into(),
        photos: Vec::new(),
        value: Some(home),
        criteria: Vec::new(),
    };
    ui.engine.open_view(4, view);
    ui.until("the view", |ui| ui.views.contains_key(&4));
    assert_eq!(ui.views[&4].base.len(), 2);
    write_photo_at(&photos.join("new.jpg"), 50, 20, Some(KREUZBERG));
    ui.engine.rescan();
    ui.until("the new photo", |ui| ui.views[&4].base.len() == 3);
    assert_eq!(sizes(&ui.scene, 1)[1], ("Home", 3));

    // Groups of keywords can have keywords, even in a circle.
    let (home_group, holiday) = (find(&ui, "Home"), find(&ui, "Holiday"));
    ui.engine.tag(home_group, "Holiday");
    ui.engine.tag(holiday.clone(), "Home");
    // One of them can be shown before the other.
    let circle = [("Holiday", 5), ("Home", 5)];
    ui.until("the circle", |ui| sizes(&ui.scene, 1)[..2] == circle);
    ui.engine.untag(holiday, home);
    ui.until("no circle", |ui| sizes(&ui.scene, 1)[1] == ("Home", 3));
    ui.engine.untag(germany, home);
    ui.until("no home", |ui| {
        sizes(&ui.scene, 1).iter().all(|s| s.0 != "Home")
    });
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

#[test]
fn searching_leaves_all_places_as_they_were() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    photos_of_a_journey(&photos);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 5);
    ui.until_imported(5);
    let before = ui.scene.clone();
    ui.engine.search("berlin or france");
    ui.until("three", |ui| ui.scene.base.len() == 3);
    assert_eq!(ui.scene.search, "berlin or france");
    // By the name of a file, which only the catalog on the disk knows.
    ui.engine.search("file:3.jpg");
    ui.until("one", |ui| ui.scene.base.len() == 1);
    ui.engine.save_search("country:germany", "At home");
    ui.engine.search("\"at home\"");
    ui.until("the group", |ui| ui.scene.base.len() == 2);
    ui.engine.search("");
    ui.until("all", |ui| ui.scene.base.len() == 5);
    assert_eq!(ui.scene.layout.groups, before.layout.groups);
    assert_eq!(ui.scene.layout.photos, before.layout.photos);
    // Not the search, but the group is there after a restart.
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until("the start", |ui| ui.scene.base.len() == 5);
    group_by(&mut ui, &[Criterion::Field(fields::GROUP)]);
    assert_eq!(sizes(&ui.scene, 1), [("At home", 2), ("No group", 3)]);
}

#[test]
fn notes_captions_status_and_the_lens_are_found_again() {
    use memories_engine::Telling;
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    for i in 0..4 {
        write_photo(&photos.join(format!("{i}.jpg")), i * 31 + 1, 1 + i as u32);
    }
    // Another program has written a title into the first one.
    let path = photos.join("0.jpg");
    let file = fs::read(&path).unwrap();
    let xmp = b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta><rdf:RDF><rdf:Description>\
        <dc:title><rdf:Alt><rdf:li>Lighthouse at dusk</rdf:li></rdf:Alt></dc:title>\
        </rdf:Description></rdf:RDF></x:xmpmeta>";
    let length = (xmp.len() as u16 + 2).to_be_bytes();
    let parts = [&file[..2], &[0xFF, 0xE1], &length, xmp, &file[2..]];
    fs::write(&path, parts.concat()).unwrap();
    let before = listing(&photos);

    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(4);
    let all: Vec<PhotoId> = ui.scene.snapshot.photos.id.iter().copied().collect();
    let captions = ui.scene.snapshot.photos.captions.clone();
    let (captioned, text) = captions.iter().next().unwrap();
    assert_eq!((captions.len(), &**text), (1, "Lighthouse at dusk"));
    let free: Vec<PhotoId> = all.iter().copied().filter(|p| p != captioned).collect();

    ui.engine
        .note(vec![free[0]], "  Give this one to Grandma ".into());
    ui.engine.assign(vec![free[1]], "Status", "To edit");
    let names = memories_engine::lens_names();
    let lens = names
        .iter()
        .find(|name| name.starts_with("Canon EF 50mm"))
        .unwrap();
    assert!(memories_engine::lens_names()
        .iter()
        .any(|name| name == lens));
    ui.engine
        .tell(vec![free[2]], Telling::Lens(Some(lens.clone())));
    // It is corrected at once, at the only focal length that it has.
    ui.until("the lens", |ui| {
        let photos = &ui.scene.snapshot.photos;
        ui.lenses == [[1, 0, 0]] && !photos.edit(free[2]).lens.known.is_none()
    });
    let shown = |ui: &Ui| -> Vec<PhotoId> {
        let mut all: Vec<_> = (0..ui.scene.base.len())
            .map(|i| ui.scene.photo_id(i))
            .collect();
        all.sort();
        all
    };
    for (search, expected) in [
        ("grandma", free[0]),
        ("note:give", free[0]),
        ("is:noted", free[0]),
        ("lighthouse", *captioned),
        ("caption:dusk", *captioned),
        ("status:edit", free[1]),
        ("lens:canon", free[2]),
    ] {
        ui.engine.search(search);
        ui.until(search, |ui| {
            ui.scene.search == search && shown(ui) == [expected]
        });
    }
    ui.engine.search("");
    ui.until("all", |ui| ui.scene.base.len() == 4);
    // An empty note is none, and that can be undone.
    let note = |ui: &Ui| ui.scene.snapshot.photos.notes.get(&free[0]).cloned();
    ui.engine.note(vec![free[0]], " ".into());
    ui.until("no note", |ui| note(ui).is_none());
    ui.engine.undo();
    ui.until("the note", |ui| note(ui).is_some());
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until("the next start", |ui| ui.scene.base.len() == 4);
    assert_eq!(note(&ui).as_deref(), Some("Give this one to Grandma"));
    assert_eq!(listing(&photos), before, "nothing is written into files");
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn frequent_searches_are_suggested_and_can_be_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..3 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1 + i as u32);
    }
    let data = dir.path().join("data");
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos);
    ui.until_imported(3);
    let ids = vec![ui.scene.photo_id(0)];
    ui.engine.assign(ids, "Keyword", "Beach");
    ui.until("the keyword", |ui| {
        let fields = &ui.scene.snapshot.fields;
        fields.values.iter().any(|value| value.name == "Beach")
    });
    let suggested = |ui: &mut Ui| -> Vec<(String, u32)> {
        let before = ui.examples.len();
        ui.engine.suggest_searches();
        ui.until("suggestions", |ui| ui.examples.len() > before);
        let found = ui.examples.last().unwrap().iter();
        found.map(|e| (e.text.clone(), e.times)).collect()
    };
    let first = suggested(&mut ui);
    assert!(first.contains(&("Beach".into(), 0)), "{first:?}");
    assert!(first.iter().all(|(_, times)| *times == 0));
    // One of them finds nothing, so it is not suggested.
    for text in [
        "beach mp<99",
        "nowhere",
        "nowhere",
        "is:landscape",
        "is:landscape",
    ] {
        ui.engine.searched(text);
    }
    let expected = [("is:landscape", 2), ("beach mp<99", 1)];
    let expected = expected.map(|(text, times)| (text.to_owned(), times));
    assert_eq!(suggested(&mut ui)[..2], expected);
    // Still after a start.
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until("the library", |ui| ui.scene.base.len() == 3);
    assert_eq!(suggested(&mut ui)[..2], expected);
    // Without the switch nothing is used and nothing is added.
    let mut new = ui.preferences.clone().unwrap();
    new.habits = false;
    ui.engine.set_preferences(new.clone());
    ui.engine.searched("is:portrait");
    assert!(suggested(&mut ui).iter().all(|(_, times)| *times == 0));
    new.habits = true;
    ui.engine.set_preferences(new);
    assert_eq!(suggested(&mut ui)[..2], expected);
    ui.engine.forget_searches(memories_engine::Forget::All);
    assert!(suggested(&mut ui).iter().all(|(_, times)| *times == 0));
}

#[test]
fn people_are_found_named_merged_and_separated() {
    use memories_engine::{AboutFaces, FaceModelNews, People, Step, PEOPLE_FIELD};
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    let (red, green, blue) = (
        |n: u8| [200 + n, 0, 0],
        |n: u8| [0, 200 + n, 0],
        |n: u8| [0, 0, 200 + n],
    );
    write_people(&photos.join("0.png"), &[red(1), green(1)]);
    write_people(&photos.join("1.png"), &[red(2)]);
    write_people(&photos.join("2.png"), &[red(3), blue(3)]);
    write_people(&photos.join("3.png"), &[green(4)]);
    write_people(&photos.join("4.png"), &[green(5), blue(5)]);
    write_people(&photos.join("5.png"), &[red(6), green(6), blue(6)]);

    let data = dir.path().join("data");
    let there = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let start = || {
        let there = there.clone();
        let models: memories_engine::OpenFaces =
            Arc::new(
                move |_, _, _| match there.load(std::sync::atomic::Ordering::Relaxed) {
                    true => Ok((
                        Box::new(memories_faces::sample::Colors),
                        Box::new(memories_faces::sample::Colors),
                    )),
                    false => Err("not there".into()),
                },
            );
        let (sender, woken) = channel();
        let waker = Arc::new(move || {
            let _ = sender.send(());
        });
        let engine = Engine::with_faces(data.clone(), GpuImport::Off, models, waker);
        Ui::with_engine(engine, woken)
    };
    let mut ui = start();
    ui.engine.add_folder(photos.clone());
    ui.until_imported(6);
    // Nothing happens unless the user wants it.
    let mut new = ui.preferences.clone().unwrap();
    assert!(!new.people);
    ui.engine.guess_people();
    std::thread::sleep(Duration::from_millis(200));
    ui.until("nothing", |_| true);
    assert!(ui.scene.snapshot.photos.faces.is_empty() && ui.people.is_none());
    // Without its file, the model has to be fetched first.
    new.people = true;
    ui.engine.set_preferences(new.clone());
    ui.until("the model", |ui| !ui.face_model.is_empty());
    assert_eq!(ui.face_model, [FaceModelNews::Missing]);
    there.store(true, std::sync::atomic::Ordering::Relaxed);
    new.people = false;
    ui.engine.set_preferences(new.clone());
    new.people = true;
    ui.engine.set_preferences(new.clone());
    ui.until("everyone", |ui| {
        ui.people.as_ref().is_some_and(|people| people.looked == 6)
    });
    assert_eq!(ui.face_model.last(), Some(&FaceModelNews::Ready));

    // Three people whom nobody has named.
    let unknown = |ui: &Ui| -> Vec<usize> {
        let guesses = &ui.people.as_ref().unwrap().guesses;
        guesses.unknown.iter().map(Vec::len).collect()
    };
    assert_eq!(unknown(&ui), [4, 4, 3]);
    ui.until("the faces", |ui| ui.scene.snapshot.photos.faces.len() == 11);
    let faces = |ui: &Ui, photo: usize| -> Vec<u32> {
        let id = ui.scene.photo_id(photo);
        let all = ui.scene.snapshot.photos.faces.iter();
        let mut own: Vec<_> = all.filter(|(_, face)| face.photo == id).collect();
        own.sort_by_key(|(_, face)| face.found.rect[0]);
        own.into_iter().map(|(id, _)| *id).collect()
    };
    let index = |ui: &Ui, name: usize| {
        // Photos have the numbers of their files, which are read in that order.
        let mut ids: Vec<PhotoId> = (0..6).map(|i| ui.scene.photo_id(i)).collect();
        ids.sort_unstable();
        (0..6).find(|i| ui.scene.photo_id(*i) == ids[name]).unwrap()
    };
    let first = index(&ui, 0);
    let [r0, g0] = faces(&ui, first)[..] else {
        panic!("two faces")
    };
    ui.people = None;
    ui.engine
        .tell_faces(vec![r0], AboutFaces::Are("Ruby".into()));
    ui.until("the guesses", |ui| ui.people.is_some());
    let person = |ui: &Ui, name: &str| {
        let value = ui.scene.snapshot.fields.person(name);
        value.map(|value| (value.id, value.photos.len()))
    };
    ui.until("Ruby", |ui| person(ui, "Ruby").is_some());
    let (ruby, count) = person(&ui, "Ruby").unwrap();
    assert_eq!(count, 1, "only what the user has said");
    let maybe = ui.people.as_ref().unwrap().guesses.maybe[&ruby].clone();
    assert_eq!((maybe.len(), unknown(&ui)), (3, vec![4, 3]));

    // One is said not to be her, the others are, and Gina gets a name.
    let mine: Vec<u32> = maybe.iter().map(|(face, _)| *face).collect();
    ui.engine
        .tell_faces(vec![mine[0]], AboutFaces::AreNot(ruby));
    ui.engine
        .tell_faces(mine[1..].to_vec(), AboutFaces::Are("Ruby".into()));
    ui.engine
        .tell_faces(vec![g0], AboutFaces::Are("Gina".into()));
    ui.until("both", |ui| {
        person(ui, "Ruby").is_some_and(|(_, n)| n == 3) && person(ui, "Gina").is_some()
    });
    let (gina, _) = person(&ui, "Gina").unwrap();
    let field = ui.scene.snapshot.fields.value(gina).unwrap().field;
    let name = &ui.scene.snapshot.fields.field(field).unwrap().name;
    assert_eq!(name, PEOPLE_FIELD, "a group like others");
    ui.people = None;
    ui.engine.guess_people();
    ui.until("the guesses", |ui| ui.people.is_some());
    let guesses = ui.people.as_ref().unwrap().guesses.clone();
    let again = guesses.maybe.get(&ruby).into_iter().flatten();
    assert!(again.into_iter().all(|(face, _)| *face != mine[0]));

    // A face was somebody else. The photo leaves the group with it, and undo takes it back.
    ui.engine.tell_faces(vec![r0], AboutFaces::Unknown);
    ui.until("one less", |ui| {
        person(ui, "Ruby").is_some_and(|(_, n)| n == 2)
    });
    ui.engine.undo();
    ui.until("as before", |ui| {
        person(ui, "Ruby").is_some_and(|(_, n)| n == 3)
    });
    let who = |ui: &Ui, face: u32| {
        let snapshot = &ui.scene.snapshot;
        People::new(&snapshot.fields).of(&snapshot.photos.faces[&face])
    };
    assert_eq!(who(&ui, r0), Some(ruby));

    // Two people become one and are separated again. Their faces go along.
    ui.engine.change_merges(vec![Step::Merge(gina, ruby)]);
    ui.until("one person", |ui| person(ui, "Gina").is_none());
    assert_eq!((who(&ui, r0), who(&ui, g0)), (Some(ruby), Some(ruby)));
    ui.engine.change_merges(vec![Step::Separate(gina)]);
    ui.until("two people", |ui| person(ui, "Gina").is_some());
    assert_eq!((who(&ui, r0), who(&ui, g0)), (Some(ruby), Some(gina)));

    // All of it is there after a start. The numbers can get lost and are made again.
    drop(ui);
    fs::remove_file(data.join("faces.db")).unwrap();
    let mut ui = start();
    ui.until("everyone", |ui| {
        ui.people.as_ref().is_some_and(|people| people.looked == 6)
    });
    assert_eq!((who(&ui, r0), who(&ui, g0)), (Some(ruby), Some(gina)));
    let guesses = &ui.people.as_ref().unwrap().guesses;
    assert!(guesses.maybe.contains_key(&gina));

    // All photos once more. What was said stays.
    ui.people = None;
    ui.engine.recognize_again();
    ui.until("everyone again", |ui| {
        ui.people.as_ref().is_some_and(|people| people.looked == 6)
    });
    assert_eq!((who(&ui, r0), who(&ui, g0)), (Some(ruby), Some(gina)));

    ui.engine.forget_faces();
    ui.until("nothing", |ui| ui.scene.snapshot.photos.faces.is_empty());
    assert!(person(&ui, "Ruby").is_some(), "the group stays");
}

#[test]
fn text_in_photos_is_read_and_found() {
    use memories_reading::sample::{Colors, WORDS};
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    let (red, green, blue, gray) = ([220, 0, 0], [0, 220, 0], [0, 0, 220], [90, 90, 90]);
    write_people(&photos.join("0.png"), &[red, green]);
    write_people(&photos.join("1.png"), &[gray]);
    write_people(&photos.join("2.png"), &[gray, blue]);
    write_people(&photos.join("3.png"), &[gray, gray, red]);
    let data = dir.path().join("data");
    let there = Arc::new(AtomicBool::new(false));
    let start = || {
        let there = there.clone();
        let reader: memories_engine::OpenReader = Arc::new(move |_| match there.load(Relaxed) {
            true => Ok(Box::new(Colors)),
            false => Err("not there".into()),
        });
        let (sender, woken) = channel();
        let waker = Arc::new(move || {
            let _ = sender.send(());
        });
        Ui::with_engine(Engine::with_reader(data.clone(), reader, waker), woken)
    };
    let mut ui = start();
    ui.engine.add_folder(photos.clone());
    ui.until_imported(4);
    let mut new = ui.preferences.clone().unwrap();
    assert!(!new.texts, "only if the user wants it");
    std::thread::sleep(Duration::from_millis(200));
    ui.until("nothing", |_| true);
    assert_eq!(ui.scene.words.read, 0);
    assert!(!data.join("texts.db").exists());

    new.texts = true;
    ui.engine.set_preferences(new.clone());
    ui.until("the model", |ui| {
        let why = memories_engine::FaceModelNews::Failed("not there".into());
        ui.text_model.last() == Some(&why)
    });
    there.store(true, Relaxed);
    new.texts = false;
    ui.engine.set_preferences(new.clone());
    new.texts = true;
    ui.engine.set_preferences(new.clone());
    ui.until("everything", |ui| ui.scene.words.read == 4);
    assert_eq!(ui.scene.words.pages.len(), 3);

    let find = |ui: &mut Ui, text: &str, count: usize| {
        ui.engine.search(text);
        let text = text.to_owned();
        ui.until(&text.clone(), move |ui| {
            ui.scene.search == text && ui.scene.base.len() == count
        });
    };
    for (text, count) in [
        ("hotel", 2),
        ("text:hotel", 2),
        ("text:ラーメン", 1),
        ("says:\"grand hotel\" text:本日", 1),
        ("is:written", 3),
        ("-is:written", 1),
        ("note:hotel", 0),
        // A small mistake.
        ("text:invoise", 1),
        ("text:nothing", 0),
    ] {
        find(&mut ui, text, count);
    }
    find(&mut ui, "text:hotel", 2);
    let wide = (0..2).find(|i| ui.scene.photo_size(*i).0 == 600).unwrap();
    let at = ui.scene.written_at(ui.scene.photo_id(wide));
    assert_eq!(at.len(), 1, "only the line with the word");
    // The third of three squares.
    let [[left, top], [right, _], ..] = at[0];
    for (is, wanted) in [(left, 0.7), (right, 0.967), (top, 0.4)] {
        assert!((is - wanted).abs() < 0.01, "{at:?}");
    }
    let page = ui.scene.words.pages[&ui.scene.photo_id(wide)].clone();
    assert_eq!(page.text(), WORDS[0]);
    find(&mut ui, "", 4);

    // A file that changes is read again, and a new one as well.
    std::thread::sleep(Duration::from_millis(20));
    write_people(&photos.join("1.png"), &[blue]);
    write_people(&photos.join("4.png"), &[blue, gray]);
    ui.engine.rescan();
    ui.until("both", |ui| {
        ui.scene.words.read == 5 && ui.scene.words.pages.len() == 5
    });

    // It is there after a start, also if no more is read.
    ui.engine.recognize_again();
    ui.until("nothing is read", |ui| ui.scene.words.read == 0);
    ui.until("all is read again", |ui| ui.scene.words.read == 5);
    new.texts = false;
    ui.engine.set_preferences(new);
    ui.until("off", |ui| ui.preferences.is_some());
    drop(ui);
    let mut ui = start();
    ui.until("what was read", |ui| ui.scene.words.read == 5);
    find(&mut ui, "text:invoice", 3);
    ui.engine.recognize_again();
    std::thread::sleep(Duration::from_millis(200));
    ui.until("nothing", |ui| ui.scene.words.read == 5);

    ui.engine.forget_texts();
    ui.until("nothing", |ui| ui.scene.words.read == 0);
    find(&mut ui, "text:invoice", 0);
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn photos_are_found_by_what_they_show() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    let (red, blue, gray) = ([220, 0, 0], [0, 0, 220], [90, 90, 90]);
    write_people(&photos.join("0.png"), &[red]);
    write_people(&photos.join("1.png"), &[gray]);
    write_people(&photos.join("2.png"), &[blue, red]);
    let data = dir.path().join("data");
    let start = || {
        let looker: memories_engine::OpenLooker = Arc::new(|_, _| Ok(Box::new(Colored)));
        let (sender, woken) = channel();
        let waker = Arc::new(move || {
            let _ = sender.send(());
        });
        Ui::with_engine(Engine::with_looker(data.clone(), looker, waker), woken)
    };
    let mut ui = start();
    ui.engine.add_folder(photos.clone());
    ui.until_imported(3);
    let mut new = ui.preferences.clone().unwrap();
    assert!(!new.looks, "only if the user wants it");
    new.looks = true;
    ui.engine.set_preferences(new.clone());
    ui.until("no model yet", |ui| {
        ui.look_model.last() == Some(&memories_engine::FaceModelNews::Missing)
    });
    assert!(!data.join("sights.db").exists());
    // Its files only have to be there for a model of a test.
    for part in memories_engine::LOOK_MODELS[0].parts {
        let folder = data.join("models");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(part.file), "").unwrap();
    }
    new.looks = false;
    ui.engine.set_preferences(new.clone());
    new.looks = true;
    ui.engine.set_preferences(new.clone());
    ui.until("everything", |ui| ui.scene.words.looks.seen() == 3);

    let find = |ui: &mut Ui, text: &str, count: usize| {
        ui.engine.search(text);
        let text = text.to_owned();
        ui.until(&text.clone(), move |ui| {
            ui.scene.search == text && ui.scene.base.len() == count
        });
    };
    find(&mut ui, "shows:red", 2);
    find(&mut ui, "shows:blue", 1);
    find(&mut ui, "shows:red -shows:blue", 1);

    // It is there after a start, and can be thrown away.
    drop(ui);
    let mut ui = start();
    ui.until("what was seen", |ui| ui.scene.words.looks.seen() == 3);
    find(&mut ui, "shows:red", 2);
    ui.engine.forget_looks();
    ui.until("nothing", |ui| ui.scene.words.looks.seen() == 0);
    find(&mut ui, "shows:red", 0);
    assert_eq!(ui.problems, Vec::<String>::new());
}
