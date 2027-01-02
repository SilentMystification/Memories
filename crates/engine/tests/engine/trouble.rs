//! What happens when the library itself fails.

use super::*;
use memories_engine::{begin_anew, restore_backup};

const CATALOG: &str = "catalog.db";

/// A library with so many photos and a backup of them, closed.
fn library(dir: &Path, count: u64) -> (PathBuf, PathBuf) {
    let (data, photos) = (dir.join("library"), dir.join("photos"));
    std::fs::create_dir(&photos).unwrap();
    for i in 0..count {
        write_tiny_photo(&photos.join(format!("{i}.jpg")), i);
    }
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(count as usize);
    ui.settle();
    ui.engine.back_up();
    ui.until("a backup", |ui| !ui.backups.is_empty());
    (data, photos)
}

/// Overwrites the first page of a table or index, of a library that is closed.
fn damage_page(data: &Path, name: &str) {
    let path = data.join(CATALOG);
    let db = rusqlite::Connection::open(&path).unwrap();
    let checkpoint = "PRAGMA wal_checkpoint(TRUNCATE)";
    db.query_row(checkpoint, [], |_| Ok(())).unwrap();
    let sql = "SELECT rootpage FROM sqlite_schema WHERE name = ?1";
    let page: i64 = db.query_row(sql, [name], |r| r.get(0)).unwrap();
    let size: i64 = db.query_row("PRAGMA page_size", [], |r| r.get(0)).unwrap();
    drop(db);
    let (page, size) = (page as usize, size as usize);
    damage(&path, |bytes| bytes[(page - 1) * size..page * size].fill(7));
}

/// Leaves what a process leaves that dies while it does this.
fn die(data: &Path, step: &str, file: &Path) {
    let note = format!("{step}\0{}", file.display());
    let mut bytes = vec![0; 16];
    bytes[0] = b'S';
    bytes.extend((note.len() as u16).to_le_bytes());
    bytes.extend(note.as_bytes());
    std::fs::write(data.join("running.bin"), bytes).unwrap();
}

#[test]
fn a_damaged_library_offers_the_way_back() {
    let dir = tempfile::tempdir().unwrap();
    let (data, _) = library(dir.path(), 3);

    // All of the photos can still be read.
    let db = rusqlite::Connection::open(data.join(CATALOG)).unwrap();
    let sql = "SELECT name FROM sqlite_schema WHERE type = 'index' AND tbl_name = 'photo'";
    let index: String = db.query_row(sql, [], |r| r.get(0)).unwrap();
    drop(db);
    let whole = std::fs::read(data.join(CATALOG)).unwrap();
    damage_page(&data, &index);
    // So that it is checked soon. Nobody has changed anything yet.
    die(&data, "view", Path::new("none"));
    let mut ui = Ui::start(&data);
    ui.during("the damage is found", |ui| !ui.ways_back.is_empty());
    let way = ui.ways_back[0].clone().unwrap();
    assert!(way.whole);
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
    drop(ui);
    restore_backup(&data, &way.backup.path).unwrap();
    let mut ui = Ui::start(&data);
    ui.until_imported(3);
    ui.settle();
    assert!(ui.ways_back.is_empty());
    drop(ui);

    // None of them can.
    std::fs::write(data.join(CATALOG), &whole).unwrap();
    damage_page(&data, "photo");
    let mut ui = Ui::start(&data);
    ui.during("the damage is found", |ui| !ui.ways_back.is_empty());
    let way = ui.ways_back[0].clone().unwrap();
    assert!(!way.whole);
    drop(ui);
    restore_backup(&data, &way.backup.path).unwrap();
    let mut ui = Ui::start(&data);
    ui.until_imported(3);
}

#[test]
fn an_empty_library_is_not_taken_for_a_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let (data, _) = library(dir.path(), 2);
    let backups = || listing(&data.join("backups")).len();
    let before = backups();
    // Nobody loses a library in the second after its backup.
    for (name, _) in listing(&data.join("backups")) {
        let file = std::fs::File::options().write(true).open(name).unwrap();
        let earlier = std::time::SystemTime::now() - Duration::from_secs(60);
        file.set_modified(earlier).unwrap();
    }
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(data.join(format!("{CATALOG}{end}")));
    }
    std::fs::write(data.join(CATALOG), "").unwrap();
    let mut ui = Ui::start(&data);
    ui.during("the loss is found", |ui| !ui.ways_back.is_empty());
    assert!(ui.ways_back[0].is_some());
    drop(ui);

    // The user wants a new one. Its backups do not push out the others.
    begin_anew(&data).unwrap();
    let photos = dir.path().join("others");
    std::fs::create_dir(&photos).unwrap();
    write_tiny_photo(&photos.join("a.jpg"), 9);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos);
    ui.until_imported(1);
    ui.settle();
    assert!(ui.ways_back.is_empty());
    for count in 1..=7 {
        ui.engine.back_up();
        let all = (before + count).min(before + 5);
        ui.until("a backup", |ui| ui.backups.len() == all);
        ui.backups.clear();
    }
    assert_eq!(backups(), before + 5);
}

#[test]
fn work_waits_while_the_disk_of_the_library_is_full() {
    let dir = tempfile::tempdir().unwrap();
    let (data, photos) = library(dir.path(), 2);
    let mut ui = Ui::start(&data);
    ui.until_imported(2);
    ui.settle();
    ui.engine.pretend_full(true);
    for i in 10..90 {
        write_tiny_photo(&photos.join(format!("{i}.jpg")), i);
    }
    ui.engine.rescan();
    ui.until("the disk is full", |ui| ui.no_room == [true]);
    // Told once, and nothing counts as broken.
    ui.settle();
    assert_eq!(ui.no_room, [true]);
    assert!(ui.problems.is_empty() && ui.unreadable.is_empty());
    ui.engine.pretend_full(false);
    ui.until("it goes on", |ui| ui.no_room == [true, false]);
    ui.until_imported(82);
    ui.settle();
    assert_eq!(ui.progress.failed, 0);
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

#[test]
fn a_file_that_ends_the_program_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let (data, photos) = (dir.path().join("library"), dir.path().join("photos"));
    std::fs::create_dir(&photos).unwrap();
    for i in 0..2 {
        write_tiny_photo(&photos.join(format!("{i}.jpg")), i);
    }
    drop(Ui::start(&data));
    let bad = photos.join("1.jpg");
    for times in 1..=2 {
        die(&data, "thumbnail", &bad);
        let mut ui = Ui::start(&data);
        ui.until("it is open", |ui| ui.preferences.is_some());
        let expected: &[PathBuf] = if times == 2 {
            std::slice::from_ref(&bad)
        } else {
            &[]
        };
        assert_eq!(ui.left_out, expected);
    }
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos);
    ui.until("the other one is there", |ui| {
        ui.progress.failed == 1 && ui.progress.thumbs_done == 1
    });
    // The user wants it nevertheless.
    ui.engine.rescan();
    ui.until("both are there", |ui| {
        ui.progress.failed == 0 && ui.progress.thumbs_done == 2
    });
}

#[test]
fn work_waits_after_too_many_ends() {
    let dir = tempfile::tempdir().unwrap();
    let (data, photos) = library(dir.path(), 1);
    for times in 1..=3 {
        die(&data, "view", Path::new("none"));
        let mut ui = Ui::start(&data);
        ui.until("it is open", |ui| ui.preferences.is_some());
        if times < 3 {
            // It ends as if it had crashed: what it notes of that is kept.
            let suspects = std::fs::read(data.join("suspects.txt")).unwrap();
            drop(ui);
            std::fs::write(data.join("suspects.txt"), suspects).unwrap();
            continue;
        }
        write_tiny_photo(&photos.join("new.jpg"), 7);
        ui.settle();
        assert!(ui.careful && ui.scene.base.len() == 1, "nothing begins");
        ui.engine.rescan();
        ui.until_imported(2);
        assert!(!ui.careful);
    }
}

#[test]
fn a_decoder_that_crashes_ends_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let (data, photos) = (dir.path().join("library"), dir.path().join("photos"));
    for i in 0..6 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1);
    }
    const END: &[u8] = b"a_decoder_that_crashes_ends_nothing_else";
    Engine::pretend_crashes(END);
    let bad = photos.join("3.jpg");
    let mut file = fs::read(&bad).unwrap();
    file.extend(END);
    fs::write(&bad, &file).unwrap();
    // Nobody tries it again, also when it is opened, and the others are as always.
    let open_all = |ui: &mut Ui| {
        ui.until_imported(6);
        ui.settle();
        for photo in ui.scene.snapshot.photos.id.to_vec() {
            ui.engine.want(vec![want(photo, Source::Original(300))]);
            ui.settle();
        }
        (ui.originals.len(), ui.left_out.clone())
    };
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    assert_eq!(open_all(&mut ui), (5, vec![bad.clone()]), "told once");
    assert_eq!(ui.scene.snapshot.photos.len(), 6);
    drop(ui);

    // Not even after the next start, until it is another file.
    let mut ui = Ui::start(&data);
    assert_eq!(open_all(&mut ui), (5, Vec::new()));
    drop(ui);
    fs::write(&bad, &file[..file.len() - END.len()]).unwrap();
    let mut ui = Ui::start(&data);
    assert_eq!(open_all(&mut ui), (6, Vec::new()));
}
