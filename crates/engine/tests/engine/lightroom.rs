use super::*;

#[test]
fn a_lightroom_catalog_is_imported_once() {
    let dir = tempfile::tempdir().unwrap();
    let (path, sample) = lightroom(dir.path());
    drop(sample);
    let before = listing(dir.path());
    let data = tempfile::tempdir().unwrap();
    let mut ui = Ui::start(data.path());
    ui.engine.import_lightroom(path.clone(), false);
    ui.until("Lightroom", |ui| !ui.lightroom.is_empty());
    let done = Lightroom::Done {
        first: true,
        photos: 2,
        changed: 2,
        unknown: 1,
        absent: vec!["/no/such/disk".into()],
    };
    assert_eq!(ui.lightroom, [done]);
    ui.until("the layout", |ui| {
        ui.scene.base.len() == 3
            && ui
                .scene
                .snapshot
                .fields
                .values
                .iter()
                .any(|v| v.name == "Dog")
    });
    find_all(&mut ui);
    assert_eq!(
        said(&ui, "a.jpg"),
        ["Blue", "Dog", "Italy", "Picked", "★★★★"]
    );
    assert_eq!(said(&ui, "b.jpg"), ["Rejected"]);
    assert!(said(&ui, "c.jpg").is_empty());
    assert_eq!(
        listing(dir.path()),
        before,
        "nothing of the user is touched"
    );
    assert!(ui.linked.is_empty());

    // It is one action, and can be undone.
    assert_eq!(ui.history[0].as_deref(), Some("2 photos from Lightroom"));
    ui.engine.undo();
    ui.until("no keyword", |ui| {
        ui.scene
            .snapshot
            .fields
            .values
            .iter()
            .all(|v| v.name != "Dog")
    });
    assert!(said(&ui, "a.jpg").is_empty());
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

#[test]
fn a_linked_lightroom_catalog_is_followed() {
    let dir = tempfile::tempdir().unwrap();
    let (path, sample) = lightroom(dir.path());
    drop(sample);
    let data = tempfile::tempdir().unwrap();
    let lock = dir.path().join("Lightroom Catalog.lrcat.lock");
    fs::write(&lock, "").unwrap();
    let mut ui = Ui::start(data.path());
    ui.engine.import_lightroom(path.clone(), true);
    ui.until("the question", |ui| ui.lightroom == [Lightroom::Waiting]);
    assert!(ui.scene.snapshot.photos.id.is_empty());
    fs::remove_file(&lock).unwrap();
    // The next look would be in half a minute, or after a start.
    drop(ui);
    let mut ui = Ui::start(data.path());
    ui.until("Lightroom", |ui| !ui.lightroom.is_empty());
    ui.until("the link", |ui| {
        ui.linked.len() == 1 && ui.linked[0].1 == path
    });
    ui.until_imported(3);
    find_all(&mut ui);
    assert_eq!(said(&ui, "a.jpg").len(), 5);
    // Here the user is right.
    let id = *ui
        .located
        .iter()
        .find(|(_, at)| at.ends_with("b.jpg"))
        .unwrap()
        .0;
    ui.engine.assign(vec![id], "Rating", "★");
    ui.until("a star", |ui| said(ui, "b.jpg") == ["Rejected", "★"]);
    drop(ui);

    // Things change there, and a photo is new.
    write_photo(&dir.path().join("Pictures/d.jpg"), 4, 1);
    let sample = Sample::new(&path);
    sample.set(10, "rating = 2, pick = 0");
    sample.set(11, "rating = 3");
    sample.loses_keyword(10, 1);
    sample.photo(13, 1, "", "d", "jpg", "rating = 5");
    drop(sample);
    let mut ui = Ui::start(data.path());
    ui.until("the changes", |ui| !ui.lightroom.is_empty());
    let Lightroom::Done {
        first: false,
        photos: 3,
        changed: 2,
        ..
    } = ui.lightroom[0]
    else {
        panic!("{:?}", ui.lightroom)
    };
    ui.until_imported(4);
    find_all(&mut ui);
    ui.until("the stars", |ui| said(ui, "d.jpg") == ["★★★★★"]);
    assert_eq!(said(&ui, "a.jpg"), ["Blue", "Italy", "★★"]);
    assert_eq!(said(&ui, "b.jpg"), ["Rejected", "★"]);

    // A photo that Lightroom knew before it was here.
    ui.engine.unlink(ui.linked[0].0);
    ui.until("no link", |ui| ui.linked.is_empty());
    assert_eq!(said(&ui, "a.jpg"), ["Blue", "Italy", "★★"]);
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

#[test]
fn something_else_than_a_lightroom_catalog_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("no.lrcat");
    fs::write(&path, "nothing that anybody could read as a database").unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.import_lightroom(path, true);
    ui.until("a problem", |ui| ui.problems.len() == 1);
    assert!(
        ui.problems[0].contains("not a catalog of Lightroom"),
        "{:?}",
        ui.problems
    );
    ui.engine
        .import_lightroom(dir.path().join("none.lrcat"), false);
    ui.until("another", |ui| {
        ui.problems.len() == 2 && ui.linked.is_empty()
    });
}
