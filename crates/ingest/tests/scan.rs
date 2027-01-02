#![allow(clippy::disallowed_methods)]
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
        raw: file.raw.clone(),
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
        "b/IMG_2.MOV",
        "b/IMG_3.Mp4",
        "b/IMG_3.cr3",
        "a.png",
        "b/deep/er/c.jpeg",
        "notes.txt",
        "._a.jpg",
        ".trash/x.jpg",
        "$RECYCLE.BIN/S-1-5-21/$R1234.jpg",
        "c/IMG_2.nef",
    ] {
        write(dir.path(), path);
    }
    write(dir.path(), "b/film.RMVB");
    write(dir.path(), "b/deep/film.rmvb");
    write(dir.path(), "b/._x.kra");
    // For programmers.
    write(dir.path(), "b/go.mod");
    let result = scan(dir.path(), &|| false);
    assert_eq!(result.ignored, [("RMVB".to_owned(), 2)].into());
    let files: Vec<_> = result
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.raw.as_ref().map(|raw| raw.path.as_str())))
        .collect();
    assert_eq!(
        files,
        [
            ("a.png", None),
            ("b/IMG_2.JPG", Some("b/IMG_2.CR2")),
            // A video by itself, and no owner of the RAW file.
            ("b/IMG_2.MOV", None),
            ("b/IMG_3.Mp4", None),
            ("b/IMG_3.cr3", None),
            ("b/deep/er/c.jpeg", None),
            ("c/IMG_2.nef", None)
        ]
    );
    let raw: Vec<bool> = result.files.iter().map(|f| f.is_raw).collect();
    assert_eq!(raw, [false, false, false, false, true, false, true]);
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
    assert_eq!(compare(first, &records, &[]), Changes::default());

    fs::remove_file(dir.path().join("b.jpg")).unwrap();
    fs::write(dir.path().join("c.jpg"), b"longer").unwrap();
    records[3].missing = true;
    write(dir.path(), "new.jpg");
    let changes = compare(scan(dir.path(), &|| false), &records, &[]);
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
    assert_eq!(compare(scan(&root, &|| false), &records, &[]), offline);
    fs::remove_dir(&root).unwrap();
    assert_eq!(compare(scan(&root, &|| false), &records, &[]), offline);
}

#[test]
fn unreadable_directories_keep_their_photos() {
    let mut result = memories_ingest::Scan {
        unreadable: vec!["locked".into()],
        ..Default::default()
    };
    let file = |path: &str| FoundFile {
        path: path.into(),
        raw: None,
        file_size: 1,
        modified: 1,
        is_raw: false,
    };
    let records = known(&[file("a.jpg"), file("locked/b.jpg"), file("locked2/c.jpg")]);
    result.files = vec![file("a.jpg")];
    assert_eq!(compare(result, &records, &[]).gone, records[2..]);

    // The same for a single file that the disk fails to say anything about.
    let result = memories_ingest::Scan {
        unreadable: vec!["a.jpg".into()],
        files: vec![file("locked/b.jpg"), file("locked2/c.jpg")],
        ..Default::default()
    };
    let changes = compare(result, &records, &[]);
    assert!(changes.gone.is_empty() && !changes.offline);
}

#[test]
fn a_raw_file_is_a_photo_only_without_its_jpeg() {
    let dir = tempfile::tempdir().unwrap();
    for path in ["a.jpg", "a.nef", "raw/b.nef"] {
        write(dir.path(), path);
    }
    let first = scan(dir.path(), &|| false);
    assert_eq!(first.files.len(), 2);
    let records = known(&first.files[..1]);
    let own = first.files[0].raw.clone().unwrap();
    // The other RAW file was recognized as that of photo 77 in another folder.
    let other = memories_catalog::RawFile {
        path: "raw/b.nef".into(),
        file_size: first.files[1].file_size,
        modified: first.files[1].modified,
    };
    let attached = [(PhotoId(0), own), (PhotoId(77), other)];
    assert_eq!(compare(first, &records, &attached), Changes::default());
    let alone = compare(scan(dir.path(), &|| false), &records, &attached[..1]);
    assert_eq!(alone.updated[0].path, "raw/b.nef");

    fs::remove_file(dir.path().join("a.jpg")).unwrap();
    let changes = compare(scan(dir.path(), &|| false), &records, &attached);
    let updated: Vec<_> = changes.updated.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(updated, ["a.nef"], "now it is all there is of the photo");
    assert_eq!(changes.gone, records);
}

#[test]
fn a_raw_file_belongs_to_the_usual_picture_in_any_order() {
    let names = ["1.mpo", "1.dng", "1.jpg", "1.png", "1.cr2"];
    for first in 0..names.len() {
        let dir = tempfile::tempdir().unwrap();
        // Many disks list files in the order in which they were made.
        for i in 0..names.len() {
            write(dir.path(), names[(first + i) % names.len()]);
        }
        let found = scan(dir.path(), &|| false).files;
        let found: Vec<_> = found
            .iter()
            .map(|f| (f.path.as_str(), f.raw.as_ref().map(|raw| raw.path.as_str())))
            .collect();
        let expected = [
            // Of two RAW files, none is lost.
            ("1.dng", None),
            ("1.jpg", Some("1.cr2")),
            ("1.mpo", None),
            ("1.png", None),
        ];
        assert_eq!(found, expected);
    }
}

/// Opening one of these would wait until somebody writes into it.
#[cfg(unix)]
#[test]
fn only_real_files_are_photos() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.jpg");
    std::fs::create_dir(dir.path().join("folder.jpg")).unwrap();
    std::os::unix::fs::symlink("a.jpg", dir.path().join("link.jpg")).unwrap();
    let pipe = dir.path().join("pipe.jpg");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    std::os::unix::fs::symlink("pipe.jpg", dir.path().join("to_pipe.jpg")).unwrap();
    let found = scan(dir.path(), &|| false).files;
    let mut names: Vec<&str> = found.iter().map(|file| &*file.path).collect();
    names.sort_unstable();
    assert_eq!(names, ["a.jpg", "link.jpg"]);
}

#[test]
fn only_files_of_camcorders_are_videos_of_their_type() {
    let all = [
        "MOV001.MOD",
        "mov00a.mod",
        "go.mod",
        "Song.MOD",
        ".mod",
        "é.mod",
    ];
    let found = all.map(memories_ingest::is_photo);
    assert_eq!(found, [true, true, false, false, false, false]);
}
