//! Removing duplicates, with a folder in place of the recycle bin of the system.
#![cfg(not(any(target_os = "android", target_os = "ios")))]

use memories_engine::{
    Bin, Engine, Event, GpuImport, OpenBin, PhotoId, Preferences, Progress, Refusal, Removed,
    Review, Scene, MAIN_VIEW,
};
use memories_testkit::exif::Exif;
use memories_testkit::photo::{jpeg, JpegSpec};
use memories_testkit::raw;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn photo(seed: u64, dated: bool) -> Vec<u8> {
    let taken = format!("2024:06:{:02} 12:00:00", seed % 28 + 1);
    let exif = dated.then_some(Exif {
        make: "Test",
        model: "One",
        taken: &taken,
        orientation: 1,
        gps: None,
    });
    jpeg(&JpegSpec {
        width: 300,
        height: 200,
        seed,
        exif,
        ..Default::default()
    })
}

type Hook = Box<dyn FnMut(&Path) -> Result<(), Refusal> + Send>;

/// Moves files into a folder. The hook runs before each one.
struct Folder {
    path: PathBuf,
    hook: Arc<Mutex<Hook>>,
    /// Says why nothing can be moved from below this folder.
    without: Option<PathBuf>,
}

impl Bin for Folder {
    fn takes(&mut self, path: &Path, _: u64) -> Result<(), String> {
        let without = self.without.as_ref();
        match without.is_some_and(|folder| path.starts_with(folder)) {
            true => Err("Network drives have no recycle bin".into()),
            false => Ok(()),
        }
    }

    fn put(&mut self, file: &Path) -> Result<(), Refusal> {
        (self.hook.lock().unwrap())(file)?;
        let count = fs::read_dir(&self.path).unwrap().count();
        let name = file.file_name().unwrap().to_str().unwrap();
        fs::rename(file, self.path.join(format!("{count} {name}"))).unwrap();
        Ok(())
    }
}

struct Test {
    dir: tempfile::TempDir,
    engine: Engine,
    woken: Receiver<()>,
    scene: Arc<Scene>,
    progress: Progress,
    reviews: Vec<Arc<Review>>,
    removed: Vec<Removed>,
    problems: Vec<String>,
    preferences: Option<Preferences>,
    begun: Vec<Progress>,
    hook: Arc<Mutex<Hook>>,
    without: Option<PathBuf>,
}

impl Test {
    /// With these files, below `photos`.
    fn new(files: &[(&str, Vec<u8>)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("bin")).unwrap();
        for (path, bytes) in files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let mut test = Self {
            dir,
            engine: Engine::idle(),
            woken: channel().1,
            scene: Default::default(),
            progress: Default::default(),
            reviews: Vec::new(),
            removed: Vec::new(),
            problems: Vec::new(),
            preferences: None,
            begun: Vec::new(),
            hook: Arc::new(Mutex::new(Box::new(|_| Ok(())))),
            without: None,
        };
        test.restart();
        test
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn restart(&mut self) {
        // The library can be open only once.
        self.engine = Engine::idle();
        let (sender, woken) = channel();
        let waker = Arc::new(move || {
            let _ = sender.send(());
        });
        let (path, hook, without) = (self.path("bin"), self.hook.clone(), self.without.clone());
        let bin: OpenBin = Arc::new(move || {
            Ok(Box::new(Folder {
                path: path.clone(),
                hook: hook.clone(),
                without: without.clone(),
            }))
        });
        self.engine = Engine::with_bin(self.path("data"), GpuImport::Off, bin, waker);
        self.woken = woken;
        self.scene = Default::default();
        self.progress = Default::default();
    }

    fn hook(&self, hook: impl FnMut(&Path) -> Result<(), Refusal> + Send + 'static) {
        *self.hook.lock().unwrap() = Box::new(hook);
    }

    fn until(&mut self, what: &str, condition: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        loop {
            while let Some(event) = self.engine.poll() {
                match event {
                    Event::Scene(MAIN_VIEW, scene) => self.scene = scene,
                    Event::Progress(progress) => {
                        if progress.removing[0] > 0 {
                            self.begun.push(progress.clone());
                        }
                        self.progress = progress;
                    }
                    Event::Review(review) => self.reviews.push(review),
                    Event::Removed(removed) => self.removed.push(removed),
                    Event::Preferences(preferences) => self.preferences = Some(preferences),
                    Event::Problem(text) | Event::Fatal(text) => self.problems.push(text),
                    _ => {}
                }
            }
            if condition(self) {
                return;
            }
            let waited = start.elapsed() < Duration::from_secs(60);
            let state = (self.scene.base.len(), &self.scene.snapshot.photos.content);
            assert!(waited, "timed out: {what}; {state:?} {:?}", self.progress);
            let _ = self.woken.recv_timeout(Duration::from_millis(50));
        }
    }

    /// Adds folders and waits until this many pictures are shown and all is known.
    fn import(&mut self, folders: &[&str], pictures: usize) {
        for folder in folders {
            self.engine.add_folder(self.path(folder));
        }
        self.settle(pictures);
    }

    fn settle(&mut self, pictures: usize) {
        self.until("the import", |t| {
            let photos = &t.scene.snapshot.photos;
            let known = |i: usize| photos.missing[i] || photos.content[i] != 0;
            t.scene.base.len() == pictures
                && t.progress.is_idle()
                && t.progress.background.is_none()
                && (0..photos.len()).all(known)
        });
    }

    fn review(&mut self) -> Arc<Review> {
        let before = self.reviews.len();
        self.engine.review_duplicates(None);
        self.until("the review", |t| t.reviews.len() > before);
        self.reviews.last().unwrap().clone()
    }

    /// Removes all that is proposed.
    fn remove(&mut self, review: &Review) -> Removed {
        let pictures = review.pictures.iter();
        let files = pictures.flat_map(|p| p.removals(&p.proposed())).collect();
        self.engine.remove_duplicates(files, false);
        self.result()
    }

    fn result(&mut self) -> Removed {
        let before = self.removed.len();
        self.until("the removal", |t| t.removed.len() > before);
        self.removed.last().unwrap().clone()
    }

    fn in_bin(&self) -> usize {
        fs::read_dir(self.path("bin")).unwrap().count()
    }

    fn has(&self, name: &str) -> bool {
        self.path(name).exists()
    }

    /// Names of the values of the only picture.
    fn values(&self) -> Vec<String> {
        let values = self.scene.values(0).into_iter();
        let mut names: Vec<String> = values.map(|value| value.name.clone()).collect();
        names.sort();
        names
    }

    fn all_ids(&self) -> Vec<PhotoId> {
        self.scene.snapshot.photos.id.iter().copied().collect()
    }
}

#[test]
fn a_folder_of_copies_goes_and_its_pictures_stay() {
    let mut files = Vec::new();
    let names: Vec<[String; 2]> = (0..6)
        .map(|i| ["photos", "backup"].map(|folder| format!("{folder}/{i}.jpg")))
        .collect();
    for (i, pair) in names.iter().enumerate() {
        files.extend(pair.iter().map(|name| (&**name, photo(i as u64 + 1, true))));
    }
    files.push(("photos/alone.jpg", photo(20, true)));
    let mut test = Test::new(&files);
    test.import(&["photos", "backup"], 7);
    test.engine.find_duplicates();
    test.until("the duplicates", |t| t.scene.duplicates);

    let review = test.review();
    assert_eq!(review.pictures.len(), 6);
    let bytes: u64 = files[..12]
        .iter()
        .step_by(2)
        .map(|(_, b)| b.len() as u64)
        .sum();
    // Long enough for news about it.
    test.hook(|_| {
        std::thread::sleep(Duration::from_millis(150));
        Ok(())
    });
    let result = test.remove(&review);
    let expected = Removed {
        files: 6,
        bytes,
        ..Default::default()
    };
    assert_eq!(result, expected);
    assert_eq!(test.in_bin(), 6);
    assert!(test
        .begun
        .iter()
        .any(|p| !p.is_idle() && p.removing[1] == 6));

    // All pictures are still shown, now once each. No folder counts as not connected.
    test.settle(7);
    assert!(!test.scene.duplicates, "none are left");
    assert!(test.scene.copies.iter().all(|copies| *copies == 1));
    assert!(test
        .scene
        .snapshot
        .folders
        .iter()
        .all(|folder| !folder.offline));
    assert_eq!(test.review().pictures, []);
    for pair in &names {
        let left = pair.iter().filter(|name| test.has(name)).count();
        assert_eq!(left, 1, "{pair:?}");
    }
    assert_eq!(test.problems, Vec::<String>::new());

    // It is the same after a start.
    test.restart();
    test.settle(7);
    assert!(test
        .scene
        .snapshot
        .folders
        .iter()
        .all(|folder| !folder.offline));
}

#[test]
fn raw_files_and_those_for_3d_are_kept() {
    let (large, small) = (photo(3, true), photo(3, false));
    let raw = raw::file(raw::Layout::Strip, &small, &large, 1);
    let other = raw::file(raw::Layout::Cr3, &small, &large, 1);
    let mut test = Test::new(&[
        ("photos/a/1.jpg", large.clone()),
        ("photos/a/1.cr2", raw.clone()),
        ("photos/a/1.mpo", large.clone()),
        // A complete copy, one without its RAW file, and one with another.
        ("photos/b/1.jpg", large.clone()),
        ("photos/b/1.cr2", raw),
        ("photos/c/1.jpg", large.clone()),
        ("photos/d/1.jpg", large),
        ("photos/d/1.cr2", other),
    ]);
    test.engine.add_folder(test.path("photos"));
    // RAW files are read last.
    test.until("the files", |t| t.scene.base.len() == 1);
    let start = Instant::now();
    let review = loop {
        let review = test.review();
        let read = |p: &memories_engine::Picture| p.files.iter().all(|v| v.fixed.is_none());
        let all = |p: &memories_engine::Picture| p.files.len() == 5 && read(p);
        if review.pictures.len() == 1 && all(&review.pictures[0]) {
            break review;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "{review:?}");
        std::thread::sleep(Duration::from_millis(100));
    };
    let result = test.remove(&review);
    assert_eq!((result.files, result.skipped.len()), (3, 0), "{result:?}");
    let left = |ends: &str| {
        let names = ["a", "b", "c", "d"].map(|folder| format!("photos/{folder}/1.{ends}"));
        names.iter().filter(|name| test.has(name)).count()
    };
    assert_eq!([left("jpg"), left("cr2"), left("mpo")], [2, 2, 1]);
    assert!(test.has("photos/d/1.jpg") && test.has("photos/d/1.cr2"));
    test.settle(1);
}

#[test]
fn what_the_user_has_given_stays_with_the_picture() {
    let mut test = Test::new(&[
        ("photos/1.jpg", photo(1, true)),
        ("backup/1.jpg", photo(1, true)),
    ]);
    test.import(&["photos", "backup"], 1);
    let review = test.review();
    let picture = &review.pictures[0];

    // Before the copy was known, only the other file could get something.
    let shown = test.scene.photo_id(0);
    let photos = test.all_ids();
    test.engine.assign(vec![shown], "Group", "Trip");
    test.engine.assign(vec![shown], "Stars", "4");
    test.until("the values", |t| t.values().len() == 2);
    // A keyword for the folder of the file that goes.
    let mut preferences = test.preferences.clone().unwrap();
    preferences.criteria = vec![memories_engine::Criterion::Folder];
    test.engine.set_preferences(preferences);
    test.until("the folders", |t| t.scene.labels.len() == 2);
    let thing = test.scene.thing(1).unwrap();
    test.engine.tag(thing, "Beach");
    test.until("the keyword", |t| t.values().len() == 3);
    let (values, before) = (test.values(), test.scene.layout.photos.clone());

    // The one that is shown goes.
    let mut keep = vec![true; 2];
    let at = picture.files.iter().position(|v| v.photo == shown).unwrap();
    picture.toggle(at, &mut keep).unwrap();

    test.engine.remove_duplicates(picture.removals(&keep), true);
    assert_eq!(test.result().files, 1);
    test.until("the other file", |t| {
        t.scene.base.len() == 1 && t.scene.photo_id(0) != shown && t.progress.is_idle()
    });
    assert_eq!(test.values(), values);
    let other = test.scene.photo_id(0);
    assert!(photos.contains(&other));
    let fields = &test.scene.snapshot.fields;
    let own = fields.values.iter().filter(|v| v.photos.contains(&other));
    assert_eq!(own.count(), 3);
    assert_eq!(before.len(), test.scene.layout.photos.len());
}

#[test]
fn the_picture_stays_where_it_was() {
    let names: Vec<String> = (0..6).map(|i| format!("photos/{i}.jpg")).collect();
    let mut files: Vec<(&str, Vec<u8>)> = Vec::new();
    for (i, name) in names.iter().enumerate() {
        files.push((name, photo(i as u64 + 1, true)));
    }
    files.push(("backup/4.jpg", photo(5, true)));
    let mut test = Test::new(&files);
    test.import(&["photos", "backup"], 6);
    let review = test.review();
    let picture = &review.pictures[0];
    let shown = picture.files[0].photo;
    let at = |t: &Test, photo: PhotoId| {
        let i = (0..6).find(|&i| t.scene.photo_id(i) == photo).unwrap();
        (t.scene.base[i].x, t.scene.base[i].y)
    };
    let before = at(&test, shown);
    let mut keep = vec![true; 2];
    picture.toggle(0, &mut keep).unwrap();
    test.engine.remove_duplicates(picture.removals(&keep), true);
    assert_eq!(test.result().files, 1);
    let other = picture.files[1].photo;
    test.until("the other file", |t| {
        t.scene.base.len() == 6 && (0..6).any(|i| t.scene.photo_id(i) == other)
    });
    let after = at(&test, other);
    // Each photo is a little beside the middle of its place. A photo is about 1 wide.
    let moved = (after.0 - before.0).hypot(after.1 - before.1);
    assert!(moved < 0.1, "{before:?} {after:?}");
}

#[test]
fn a_file_that_changes_after_the_review_stays() {
    let mut test = Test::new(&[
        ("photos/1.jpg", photo(1, true)),
        ("backup/1.jpg", photo(1, true)),
        ("photos/2.jpg", photo(2, true)),
        ("backup/2.jpg", photo(2, true)),
    ]);
    test.import(&["photos", "backup"], 2);
    let review = test.review();
    // One that would go, and one that would stay.
    let path = |picture: usize, goes: bool| {
        let picture = &review.pictures[picture];
        let keep = picture.proposed();
        let at = keep.iter().position(|keep| *keep != goes).unwrap();
        picture.files[at].path.clone()
    };
    for (file, seed) in [(path(0, true), 7), (path(1, false), 8)] {
        fs::write(file, photo(seed, true)).unwrap();
    }
    let result = test.remove(&review);
    assert_eq!((result.files, result.skipped.len()), (0, 2), "{result:?}");
    assert_eq!(test.in_bin(), 0);
}

#[test]
fn copies_that_were_converted_go_only_beside_a_good_one() {
    let large = photo(5, true);
    let image = memories_codec::image::decode(&large)
        .unwrap()
        .shrunk(150, 100);
    let mut small = Vec::new();
    let mut encoder = png::Encoder::new(&mut small, 150, 100);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&image.rgb).unwrap();
    writer.finish().unwrap();
    let mut test = Test::new(&[("photos/1.jpg", large), ("photos/copy.png", small)]);
    // They are found to be the same in the background.
    test.import(&["photos"], 1);
    test.engine.find_duplicates();
    test.until("the duplicates", |t| t.scene.duplicates);
    let review = test.review();
    let picture = &review.pictures[0];
    let gone = picture.removals(&picture.proposed());
    // Not among the identical ones.
    test.engine.remove_duplicates(gone.clone(), true);
    let result = test.result();
    assert_eq!((result.files, result.skipped.len()), (0, 1));
    test.engine.remove_duplicates(gone, false);
    assert_eq!(test.result().files, 1);
    assert!(test.has("photos/1.jpg") && !test.has("photos/copy.png"));
}

#[test]
fn a_drive_that_is_not_connected_or_has_no_bin_loses_nothing() {
    let mut test = Test::new(&[
        ("photos/1.jpg", photo(1, true)),
        ("stick/1.jpg", photo(1, true)),
    ]);
    test.import(&["photos", "stick"], 1);
    let before = test.review();
    let all = |review: &Review| review.pictures[0].removals(&[false, false]);

    test.without = Some(test.path("stick"));
    test.restart();
    test.settle(1);
    let review = test.review();
    let picture = &review.pictures[0];
    let stick = picture
        .files
        .iter()
        .find(|v| v.path.starts_with(test.path("stick")));
    assert!(stick
        .unwrap()
        .fixed
        .as_ref()
        .unwrap()
        .contains("recycle bin"));
    assert!(picture.toggle(1, &mut [true, true]).is_err());

    // Not connected: neither goes, whatever the user interface says.
    fs::rename(test.path("stick"), test.path("away")).unwrap();
    test.engine.rescan();
    test.until("the news", |t| {
        t.scene.snapshot.folders.iter().any(|f| f.offline)
    });
    test.engine.remove_duplicates(all(&before), false);
    let result = test.result();
    assert_eq!((result.files, result.skipped.len()), (0, 2), "{result:?}");
    assert!(test.has("photos/1.jpg") && test.has("away/1.jpg"));
    let review = test.review();
    assert_eq!(review.pictures[0].proposed(), [true, true]);
}

fn four() -> Vec<(&'static str, Vec<u8>)> {
    let names = [
        ["photos/1.jpg", "backup/1.jpg"],
        ["photos/2.jpg", "backup/2.jpg"],
        ["photos/3.jpg", "backup/3.jpg"],
        ["photos/4.jpg", "backup/4.jpg"],
    ];
    let pairs = names.into_iter().enumerate();
    pairs
        .flat_map(|(i, pair)| pair.map(|name| (name, photo(i as u64 + 1, true))))
        .collect()
}

#[test]
fn a_failure_in_the_middle_is_told_and_harms_nothing() {
    let mut test = Test::new(&four());
    test.import(&["photos", "backup"], 4);
    let review = test.review();
    // The second one is in use. The fourth one would be deleted for good.
    let mut count = 0;
    test.hook(move |path| {
        count += 1;
        match count {
            2 => Err(Refusal::Skip(format!("{} is in use", path.display()))),
            4 => Err(Refusal::Stop("deleted for good".into())),
            _ => Ok(()),
        }
    });
    let result = test.remove(&review);
    assert_eq!((result.files, result.skipped.len()), (2, 1));
    assert_eq!(result.error.as_deref(), Some("deleted for good"));
    assert_eq!(test.in_bin(), 2);
    test.settle(4);
    assert_eq!(test.review().pictures.len(), 2);
}

#[test]
fn it_can_be_stopped() {
    let mut test = Test::new(&four());
    test.import(&["photos", "backup"], 4);
    let review = test.review();
    let (begun, first) = channel();
    let (go_on, wait) = channel::<()>();
    test.hook(move |_| {
        let _ = begun.send(());
        let _ = wait.recv();
        Ok(())
    });
    let files = review
        .pictures
        .iter()
        .flat_map(|p| p.removals(&p.proposed()));
    test.engine.remove_duplicates(files.collect(), true);
    first.recv_timeout(Duration::from_secs(30)).unwrap();
    test.engine.stop_removing();
    // Commands are taken in their order.
    test.review_begun();
    drop(go_on);
    let result = test.result();
    assert!(result.stopped);
    assert_eq!((result.files, test.in_bin()), (1, 1));
    test.settle(4);
}

impl Test {
    fn review_begun(&mut self) {
        let _ = self.review();
    }
}

#[test]
fn after_a_crash_nothing_is_moved_without_asking() {
    let mut test = Test::new(&four());
    test.import(&["photos", "backup"], 4);
    let review = test.review();
    let journal = test.path("data/unfinished.txt");
    let kept = test.path("kept.txt");
    let from = journal.clone();
    test.hook(move |_| {
        // What a crash would leave behind.
        let _ = fs::copy(&from, &kept);
        Ok(())
    });
    // Two of the four, although all were asked for.
    let files: Vec<_> = review
        .pictures
        .iter()
        .map(|p| p.removals(&p.proposed()))
        .collect();
    test.engine.remove_duplicates(files.concat(), true);
    assert_eq!(test.result().files, 4);
    assert!(!journal.exists(), "nothing is left to do");
    test.engine = Engine::idle();
    let back: Vec<PathBuf> = fs::read_dir(test.path("bin"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    for (file, picture) in back.iter().zip(&review.pictures).skip(2) {
        let keep = picture.proposed();
        let gone = keep.iter().position(|keep| !keep).unwrap();
        fs::rename(file, &picture.files[gone].path).unwrap();
    }
    fs::copy(test.path("kept.txt"), &journal).unwrap();
    test.hook(|_| panic!("nothing may be moved"));
    test.restart();
    let result = test.result();
    assert!(result.interrupted);
    assert_eq!(result.files, 2);
    assert!(!journal.exists());
    test.settle(4);
    assert_eq!(test.in_bin(), 2);
    assert!(test
        .scene
        .snapshot
        .folders
        .iter()
        .all(|folder| !folder.offline));
}
