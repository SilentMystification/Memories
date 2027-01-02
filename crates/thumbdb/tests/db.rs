#![allow(clippy::disallowed_methods)]
use memories_core::{PhotoId, ThumbSize};
use memories_testkit::Rng;
use memories_thumbdb::{level_len, stored_sizes, Error, Options, ThumbDb};
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

const PHOTO: (u32, u32) = (600, 400);

fn size(px: u32) -> ThumbSize {
    ThumbSize::new(px).unwrap()
}

/// Recognizable pixels: every version of every photo is different.
fn levels(photo: u64, version: u64, (width, height): (u32, u32)) -> Vec<Vec<u8>> {
    stored_sizes(width, height, size(256))
        .map(|s| {
            let mut rng = Rng(photo << 32 | version << 16 | s.px() as u64);
            (0..level_len(width, height, s))
                .map(|_| rng.next_u64() as u8)
                .collect()
        })
        .collect()
}

fn put(db: &mut ThumbDb, photo: u64, version: u64) {
    let data = levels(photo, version, PHOTO);
    let slices: Vec<&[u8]> = data.iter().map(Vec::as_slice).collect();
    db.put(PhotoId(photo), version, PHOTO, size(256), &slices)
        .unwrap();
}

fn open(dir: &Path) -> ThumbDb {
    ThumbDb::open(dir, Options::default()).unwrap()
}

/// Every size reads back exactly, for the version the database reports.
fn intact(db: &ThumbDb, photo: u64) -> Option<u64> {
    let reader = db.reader();
    let version = reader.info(PhotoId(photo))?.source_key;
    let expected = levels(photo, version, PHOTO);
    for (s, bytes) in stored_sizes(PHOTO.0, PHOTO.1, size(256)).zip(&expected) {
        match reader.read(PhotoId(photo), s) {
            Ok(Some(thumb)) => {
                assert_eq!(thumb.size, s);
                assert!(thumb.bc1 == *bytes, "photo {photo} returned wrong pixels");
            }
            Ok(None) => panic!("listed but not found"),
            Err(Error::Corrupt) => return None,
            Err(error) => panic!("{error}"),
        }
    }
    Some(version)
}

fn copy_dir(from: &Path, to: &Path) {
    let _ = fs::remove_dir_all(to);
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        fs::copy(&path, to.join(path.file_name().unwrap())).unwrap();
    }
}

fn truncate(path: &Path, length: u64) {
    let file = OpenOptions::new().write(true).open(path).unwrap();
    file.set_len(length).unwrap();
}

fn len(path: &Path) -> u64 {
    fs::metadata(path).unwrap().len()
}

fn flip(path: &Path, at: usize) {
    let mut bytes = fs::read(path).unwrap();
    bytes[at] ^= 0x40;
    fs::write(path, bytes).unwrap();
}

fn files(dir: &Path) -> [PathBuf; 3] {
    ["index", "small-00000.pack", "large-00000.pack"].map(|name| dir.join(name))
}

#[test]
fn stores_replaces_and_removes() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(dir.path());
    for photo in 0..5 {
        put(&mut db, photo, 1);
    }
    assert!(db.reader().is_empty(), "visible only after a commit");
    db.commit().unwrap();
    put(&mut db, 2, 2);
    db.remove(PhotoId(3));
    db.commit().unwrap();
    for _ in 0..2 {
        let versions: Vec<_> = (0..6).map(|photo| intact(&db, photo)).collect();
        assert_eq!(versions, [Some(1), Some(1), Some(2), None, Some(1), None]);
        assert_eq!(db.recovery(), Default::default());
        drop(db);
        db = open(dir.path());
    }
    let tiny = db.reader().tiny(PhotoId(2)).unwrap();
    assert_eq!((tiny.width, tiny.height), (8, 5));
    assert!(tiny.bc1 == levels(2, 2, PHOTO)[0]);
}

#[test]
fn small_photos_answer_large_requests() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(dir.path());
    let data = levels(1, 1, (20, 10));
    let slices: Vec<&[u8]> = data.iter().map(Vec::as_slice).collect();
    db.put(PhotoId(1), 1, (20, 10), size(256), &slices).unwrap();
    assert!(matches!(
        db.put(PhotoId(2), 1, PHOTO, size(256), &slices),
        Err(Error::InvalidInput(_))
    ));
    db.commit().unwrap();
    let thumb = db.reader().read(PhotoId(1), size(1024)).unwrap().unwrap();
    assert_eq!((thumb.width, thumb.height), (20, 10));
    drop(db);
    assert_eq!(open(dir.path()).reader().len(), 1);
}

#[test]
fn only_one_process_may_write() {
    let dir = tempfile::tempdir().unwrap();
    let _db = open(dir.path());
    assert!(matches!(
        ThumbDb::open(dir.path(), Options::default()),
        Err(Error::InUse)
    ));
}

#[test]
fn fills_several_packs_and_reads_many() {
    let dir = tempfile::tempdir().unwrap();
    let options = Options {
        pack_bytes: 100_000,
        buffer_bytes: 70_000,
    };
    let mut db = ThumbDb::open(dir.path(), options).unwrap();
    for photo in 0..40 {
        put(&mut db, photo, 1);
    }
    db.commit().unwrap();
    assert!(dir.path().join("large-00005.pack").exists());
    drop(db);
    let db = open(dir.path());
    let mut wanted = Vec::new();
    for photo in (0..41).rev() {
        wanted.extend([8, 64, 256].map(|px| (PhotoId(photo), size(px))));
    }
    for ((photo, s), result) in wanted.iter().zip(db.reader().read_many(&wanted)) {
        let thumb = result.unwrap();
        assert_eq!(thumb.is_none(), photo.0 == 40);
        if let Some(thumb) = thumb {
            let index = s.px().ilog2() as usize - 3;
            assert!(thumb.bc1 == levels(photo.0, 1, PHOTO)[index]);
        }
    }
}

/// Killed mid-write: the first commit survives any truncation of what the
/// second one wrote, and the database accepts new photos afterwards.
#[test]
fn recovers_from_a_write_cut_short_anywhere() {
    let base = tempfile::tempdir().unwrap();
    let (original, broken) = (base.path().join("a"), base.path().join("b"));
    let mut db = open(&original);
    (0..3).for_each(|photo| put(&mut db, photo, 1));
    db.commit().unwrap();
    let before = files(&original).map(|f| len(&f));
    put(&mut db, 1, 2);
    put(&mut db, 7, 1);
    db.commit().unwrap();
    let after = files(&original).map(|f| len(&f));
    drop(db);

    // Writes happen in this order: small pack, large pack, index.
    let mut cuts = Vec::new();
    for length in (before[0]..after[0]).step_by(5) {
        cuts.push([length, after[1], after[2]]);
    }
    for length in (before[2]..=after[2]).step_by(4999) {
        cuts.push([before[0], after[1], length]);
    }
    for length in (before[1]..=after[1]).step_by(997) {
        cuts.push([before[0], length, before[2]]);
    }
    for cut in cuts {
        copy_dir(&original, &broken);
        for (file, length) in files(&broken).iter().zip(cut) {
            truncate(file, length);
        }
        let mut db = open(&broken);
        for photo in [0, 2] {
            assert_eq!(intact(&db, photo), Some(1), "{cut:?}");
        }
        assert!(intact(&db, 1).is_some(), "{cut:?}");
        put(&mut db, 9, 1);
        db.commit().unwrap();
        drop(db);
        let db = open(&broken);
        assert_eq!(db.recovery(), Default::default(), "repaired once: {cut:?}");
        assert_eq!(intact(&db, 9), Some(1));
        assert_eq!(intact(&db, 0), Some(1));
    }
}

/// An index may reach the disk without its pixels if the drive lies about
/// flushing. Such photos are reported missing.
#[test]
fn drops_entries_whose_pixels_are_gone() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(dir.path());
    (0..4).for_each(|photo| put(&mut db, photo, 1));
    db.commit().unwrap();
    drop(db);
    let [_, small, large] = files(dir.path());
    truncate(&large, len(&large) - 1);
    let db = open(dir.path());
    assert_eq!(db.recovery().missing_pixels, 1);
    assert_eq!(db.reader().len(), 3);
    drop(db);
    fs::remove_file(small).unwrap();
    assert!(open(dir.path()).reader().is_empty());
}

#[test]
fn damage_is_reported_and_contained() {
    let base = tempfile::tempdir().unwrap();
    let (original, broken) = (base.path().join("a"), base.path().join("b"));
    let mut db = open(&original);
    (0..6).for_each(|photo| put(&mut db, photo, 1));
    db.commit().unwrap();
    drop(db);
    let mut rng = Rng(5);
    for file in 0..3 {
        for _ in 0..60 {
            copy_dir(&original, &broken);
            let path = &files(&broken)[file];
            flip(path, rng.below(len(path)) as usize);
            let db = open(&broken);
            // `intact` panics on wrong pixels, so damage is always noticed.
            let good = (0..6).filter(|&p| intact(&db, p).is_some()).count();
            assert!(good >= 5, "one flipped bit cost {} photos", 6 - good);
        }
    }
}

#[test]
fn rebuilds_a_lost_index() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(dir.path());
    (0..5).for_each(|photo| put(&mut db, photo, 1));
    put(&mut db, 2, 2);
    db.commit().unwrap();
    drop(db);
    fs::remove_file(dir.path().join("index")).unwrap();
    let mut db = open(dir.path());
    assert!(db.recovery().rebuilt);
    let versions: Vec<_> = (0..5).map(|photo| intact(&db, photo)).collect();
    assert_eq!(versions, [Some(1), Some(1), Some(2), Some(1), Some(1)]);
    assert!(db.reader().tiny(PhotoId(2)).unwrap().bc1 == levels(2, 2, PHOTO)[0]);
    put(&mut db, 2, 3);
    db.commit().unwrap();
    drop(db);
    assert_eq!(intact(&open(dir.path()), 2), Some(3));
}

#[test]
fn garbage_files_never_panic() {
    let dir = tempfile::tempdir().unwrap();
    let mut rng = Rng(3);
    for round in 0..100 {
        for file in files(dir.path()) {
            let bytes: Vec<u8> = (0..rng.below(500)).map(|_| rng.next_u64() as u8).collect();
            fs::write(file, bytes).unwrap();
        }
        let mut db = open(dir.path());
        put(&mut db, round, 1);
        db.commit().unwrap();
        assert_eq!(intact(&db, round), Some(1));
    }
}

#[test]
fn on_a_hard_disk_and_with_many_readers_all_get_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(dir.path());
    for photo in 0..60 {
        put(&mut db, photo, 1);
    }
    db.commit().unwrap();
    let wanted: Vec<_> = (0..60)
        .rev()
        .step_by(7)
        .map(|id| (PhotoId(id), size(64)))
        .collect();
    let read = || {
        db.reader()
            .read_many(&wanted)
            .into_iter()
            .map(|thumb| thumb.unwrap().unwrap())
    };
    let before: Vec<_> = read().collect();
    db.reader().on_hard_disk();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| assert!(read().eq(before.iter().cloned())));
        }
    });
}

/// Windows forgets a file that is opened for direct access while nobody else has it.
fn empty_cache(dir: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
        fs::read_dir(dir).unwrap().flatten().all(|entry| {
            let mut options = fs::File::options();
            let options = options.read(true).custom_flags(FILE_FLAG_NO_BUFFERING);
            options.open(entry.path()).is_ok()
        })
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        fs::write("/proc/sys/vm/drop_caches", "3").is_ok()
    }
}

/// Reads 128 px thumbnails of random photos, as zooming into a cloud does.
/// Emptying the file cache needs root on Linux; on macOS results are too good.
///
/// Run with: cargo test --release -p memories-thumbdb -- --ignored --nocapture
#[test]
#[ignore = "measurement"]
fn measure_parallel_reads() {
    const PHOTOS: u64 = 20_000;
    const READS: usize = 6_000;
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(dir.path());
    let (photo, max) = ((6000, 4000), size(512));
    let images: Vec<Vec<u8>> = stored_sizes(photo.0, photo.1, max)
        .map(|s| vec![7; level_len(photo.0, photo.1, s)])
        .collect();
    let slices: Vec<&[u8]> = images.iter().map(Vec::as_slice).collect();
    let start = std::time::Instant::now();
    for id in 0..PHOTOS {
        db.put(PhotoId(id), 1, photo, max, &slices).unwrap();
    }
    db.commit().unwrap();
    let bytes = PHOTOS as usize * images.iter().map(Vec::len).sum::<usize>();
    let speed = bytes as f64 / 1e6 / start.elapsed().as_secs_f64();
    println!("write: {speed:.0} MB/s");
    drop(db);
    let mut rng = Rng(1);
    for (threads, batch) in [(2, 128), (8, 32), (16, 16), (16, 64), (32, 8), (32, 32)] {
        let cold = empty_cache(dir.path());
        let db = open(dir.path());
        let wanted: Vec<_> = (0..READS)
            .map(|_| (PhotoId(rng.below(PHOTOS)), size(128)))
            .collect();
        let queue = std::sync::Mutex::new(wanted.chunks(batch));
        let start = std::time::Instant::now();
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| loop {
                    let Some(batch) = queue.lock().unwrap().next() else {
                        break;
                    };
                    let results = db.reader().read_many(batch);
                    assert!(results.iter().all(|r| matches!(r, Ok(Some(_)))));
                });
            }
        });
        let ms = start.elapsed().as_secs_f64() * 1e3;
        println!("{threads:2} threads, batches of {batch:3}: {ms:6.1} ms, cold cache: {cold}");
    }
}

#[test]
fn one_in_memory_shares_nothing_that_is_written_later() {
    let mut first = ThumbDb::in_memory(None);
    put(&mut first, 1, 1);
    first.commit().unwrap();
    let mut second = ThumbDb::in_memory(Some(&first.reader()));
    put(&mut second, 1, 2);
    put(&mut second, 2, 1);
    second.commit().unwrap();
    put(&mut first, 3, 1);
    first.commit().unwrap();
    let versions = |db: &ThumbDb| [1, 2, 3].map(|photo| intact(db, photo));
    assert_eq!(versions(&first), [Some(1), None, Some(1)]);
    assert_eq!(versions(&second), [Some(2), Some(1), None]);
}
