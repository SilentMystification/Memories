use memories_catalog::FileRecord;
use memories_core::PhotoId;
use memories_ingest::{compare, scan, Changes, FoundFile};
use std::fs;
use std::path::Path;

fn write(root: &Path, path: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, b"x").unwrap();
}

fn known(files: &[FoundFile]) -> Vec<FileRecord> {
    let record = |(i, file): (usize, &FoundFile)| FileRecord {
        id: PhotoId(i as u64),
        path: file.path.clone(),
        raw_path: file.raw_path.clone(),
        file_size: file.file_size,
        modified: file.modified,
        missing: false,
    };
    files.iter().enumerate().map(record).collect()
}

#[test]
fn finds_photos_and_pairs_raw_files() {
    let dir = tempfile::tempdir().unwrap();
    for path in [
        "b/IMG_2.JPG",
        "b/IMG_2.CR2",
        "b/IMG_3.cr3",
        "a.png",
        "b/deep/er/c.jpeg",
        "notes.txt",
        "._a.jpg",
        ".trash/x.jpg",
        "c/IMG_2.nef",
    ] {
        write(dir.path(), path);
    }
    let result = scan(dir.path(), &|| false);
    let files: Vec<_> = result
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.raw_path.as_deref()))
        .collect();
    assert_eq!(
        files,
        [
            ("a.png", None),
            ("b/IMG_2.JPG", Some("b/IMG_2.CR2")),
            ("b/deep/er/c.jpeg", None)
        ]
    );
    assert_eq!(result.lone_raw, 2);
    assert!(result.unreadable.is_empty());
}

#[test]
fn reports_only_changes() {
    let dir = tempfile::tempdir().unwrap();
    for path in ["a.jpg", "b.jpg", "c.jpg", "d.jpg"] {
        write(dir.path(), path);
    }
    let first = scan(dir.path(), &|| false);
    let mut records = known(&first.files);
    assert_eq!(compare(first, &records), Changes::default());

    fs::remove_file(dir.path().join("b.jpg")).unwrap();
    fs::write(dir.path().join("c.jpg"), b"longer").unwrap();
    records[3].missing = true;
    write(dir.path(), "new.jpg");
    let changes = compare(scan(dir.path(), &|| false), &records);
    let updated: Vec<_> = changes.updated.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(updated, ["c.jpg", "new.jpg"]);
    assert_eq!(changes.gone, records[1..2]);
    assert_eq!(changes.returned, records[3..]);
    assert!(!changes.offline);
}

#[test]
fn a_disconnected_drive_loses_nothing() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "drive/a.jpg");
    let root = dir.path().join("drive");
    let records = known(&scan(&root, &|| false).files);
    let offline = Changes {
        offline: true,
        ..Default::default()
    };
    // The mount point is left behind empty, then disappears as well.
    fs::remove_file(root.join("a.jpg")).unwrap();
    assert_eq!(compare(scan(&root, &|| false), &records), offline);
    fs::remove_dir(&root).unwrap();
    assert_eq!(compare(scan(&root, &|| false), &records), offline);
}

#[test]
fn unreadable_directories_keep_their_photos() {
    let mut result = memories_ingest::Scan {
        unreadable: vec!["locked".into()],
        ..Default::default()
    };
    let file = |path: &str| FoundFile {
        path: path.into(),
        raw_path: None,
        file_size: 1,
        modified: 1,
    };
    let records = known(&[file("a.jpg"), file("locked/b.jpg"), file("locked2/c.jpg")]);
    result.files = vec![file("a.jpg")];
    assert_eq!(compare(result, &records).gone, records[2..]);
}
