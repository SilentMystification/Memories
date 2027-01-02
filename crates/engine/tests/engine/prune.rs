//! Removing duplicates, with a folder in place of the recycle bin of the system.
#![cfg(not(any(target_os = "android", target_os = "ios")))]

use crate::{AT_REST, HANGS};
use memories_engine::{
    Bin, Bring, Brought, Engine, Event, GpuImport, OpenBin, PhotoId, Preferences, Progress,
    Refusal, Removed, Review, Scene, Spread, MAIN_VIEW,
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
        shot: None,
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
    spreads: Vec<Spread>,
    brought: Vec<(Bring, Brought)>,
    problems: Vec<String>,
    paused: Vec<memories_engine::Pause>,
    preferences: Option<Preferences>,
    begun: Vec<Progress>,
    hook: Arc<Mutex<Hook>>,
    without: Option<PathBuf>,
    /// The last question whether everything is done, and the last answer.
    asked: u64,
    done: u64,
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
            spreads: Vec::new(),
            brought: Vec::new(),
            problems: Vec::new(),
            paused: Vec::new(),
            preferences: None,
            begun: Vec::new(),
            hook: Arc::new(Mutex::new(Box::new(|_| Ok(())))),
            without: None,
            asked: 0,
            done: 0,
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

    /// Until all work is done and this is so. What is so for a moment only, while work goes on,
    /// is not enough: how long that lasts differs between computers. See [`Test::during`].
    fn until(&mut self, what: &str, condition: impl Fn(&Self) -> bool) {
        let mut rested: Option<Instant> = None;
        loop {
            self.asked += 1;
            self.engine.tell_when_done(self.asked);
            self.during(what, |t| t.done == t.asked);
            if condition(self) {
                return;
            }
            // Nothing is left to do, so only what comes by itself could change it.
            let since = rested.get_or_insert_with(Instant::now);
            assert!(
                since.elapsed() < AT_REST,
                "it is not so: {what}; {:?}",
                self.progress
            );
            let _ = self.woken.recv_timeout(Duration::from_millis(5));
        }
    }

    /// Until this is so, also in the middle of the work.
    fn during(&mut self, what: &str, condition: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        loop {
            while let Some(event) = self.engine.poll() {
                match event.without_photos() {
                    Event::Scene(MAIN_VIEW, scene) => self.scene = scene,
                    Event::Progress(progress) => {
                        if progress.removing[0] > 0 {
                            self.begun.push(progress.clone());
                        }
                        self.progress = progress;
                    }
                    Event::Review(review) => self.reviews.push(review),
                    Event::Removed(removed) => self.removed.push(removed),
                    Event::Spread(spread) => self.spreads.push(spread),
                    Event::Brought(how, result) => self.brought.push((how, result)),
                    Event::Paused(all) => self.paused = all,
                    Event::Preferences(preferences) => self.preferences = Some(*preferences),
                    Event::Problem(text) | Event::Fatal(text) => self.problems.push(text),
                    Event::Done(number) => self.done = number,
                    _ => {}
                }
            }
            if condition(self) {
                return;
            }
            let waited = start.elapsed() < HANGS;
            let photos = &self.scene.snapshot.photos;
            let state = (self.scene.base.len(), &photos.content, &photos.kinds);
            assert!(waited, "timed out: {what}; {state:?} {:?}", self.progress);
            let _ = self.woken.recv_timeout(Duration::from_millis(50));
        }
    }

    /// Adds folders and waits until this many pictures are shown and all is known.
    fn import(&mut self, folders: &[&str], pictures: usize) {
        for folder in folders {
            self.engine.add_folder(self.path(folder));
        }
        // All of them, and not only the first one.
        self.until("all folders", |t| {
            let of = &t.scene.snapshot.photos.folder;
            let all: std::collections::HashSet<_> = of.iter().collect();
            all.len() == folders.len()
        });
        self.settle(pictures);
    }

    /// Until all that was asked for is done. What has not happened by then does not happen.
    fn finish(&mut self, what: &str) {
        self.until(what, |_| true);
    }

    fn settle(&mut self, pictures: usize) {
        self.until("the import", |t| {
            let photos = &t.scene.snapshot.photos;
            let known = |i: usize| photos.missing[i] || photos.content[i] != 0;
            t.scene.base.len() == pictures
                && t.progress.is_idle()
                && t.progress.background.is_empty()
                && (0..photos.len()).all(known)
        });
    }

    fn review(&mut self) -> Arc<Review> {
        let before = self.reviews.len();
        self.engine.review_duplicates(None);
        // Some ask while a removal is held in the middle.
        self.during("the review", |t| t.reviews.len() > before);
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
    // It goes on once there was news about it.
    let (go, wait) = channel::<()>();
    test.hook(move |_| {
        let _ = wait.recv();
        Ok(())
    });
    let pictures = review.pictures.iter();
    let chosen = pictures.flat_map(|p| p.removals(&p.proposed())).collect();
    test.engine.remove_duplicates(chosen, false);
    test.during("the news", |t| !t.begun.is_empty());
    drop(go);
    let result = test.result();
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
    // A copy with a RAW file can only go once both of these were read: a photo, its RAW
    // file, and the copy without one.
    test.finish("everything is read");
    let review = test.review();
    assert_eq!(review.pictures.len(), 1, "{review:?}");
    let p = &review.pictures[0];
    let read = p.files.iter().all(|v| v.fixed.is_none());
    assert!(p.files.len() == 5 && read, "{review:?}");
    assert_eq!(p.savings(&p.proposed()).0, 3, "{review:?}");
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
    // Which folder was read first is not certain.
    let stick = picture
        .files
        .iter()
        .position(|v| v.path.starts_with(test.path("stick")))
        .unwrap();
    assert!(picture.files[stick]
        .fixed
        .as_ref()
        .unwrap()
        .contains("recycle bin"));
    assert!(picture.toggle(stick, &mut [true, true]).is_err());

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
fn what_is_on_a_disk_that_leaves_is_removed_when_it_is_back() {
    let mut test = Test::new(&[
        ("photos/1.jpg", photo(1, true)),
        ("photos/2.jpg", photo(2, true)),
        ("one/1.jpg", photo(1, true)),
        ("two/2.jpg", photo(2, true)),
    ]);
    test.import(&["photos", "one", "two"], 2);
    let review = test.review();
    let names = ["one", "two"].map(|name| test.path(name));
    let copies = |v: &&memories_engine::Version| names.iter().any(|name| v.path.starts_with(name));
    let files = review.pictures.iter().flat_map(|picture| {
        let keep: Vec<bool> = picture.files.iter().map(|v| !copies(&v)).collect();
        picture.removals(&keep)
    });
    // While the first one goes, the disk of the second one leaves.
    let (two, drawer) = (test.path("two"), test.path("drawer"));
    test.hook(move |file| {
        if !file.starts_with(&two) && two.exists() {
            fs::rename(&two, &drawer).unwrap();
        }
        Ok(())
    });
    let mut files: Vec<_> = files.collect();
    files.sort_by_key(|file| file.photo);
    let second = |t: &Test| t.in_bin();
    test.engine.remove_duplicates(files, true);
    test.finish("the first");
    if test.paused.is_empty() {
        // The one on the second disk was first, so the disk did not leave in between.
        return assert_eq!(second(&test), 2);
    }
    assert!(test.removed.is_empty() && test.paused[0].left == 1);
    assert_eq!(second(&test), 1);
    fs::rename(test.path("drawer"), test.path("two")).unwrap();
    let result = test.result();
    assert_eq!((result.files, result.skipped.len()), (2, 0), "{result:?}");
    assert!(test.has("photos/1.jpg") && test.has("photos/2.jpg"));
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
    first.recv_timeout(HANGS).unwrap();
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
    let mut back: Vec<PathBuf> = fs::read_dir(test.path("bin"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    // Their names begin with their numbers. A folder has no order on Linux.
    back.sort();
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
    test.settle(4);
    assert_eq!(test.in_bin(), 2);
    // The other two go only after the user has said so once more.
    assert_eq!((test.paused[0].left, &test.paused[0].away), (2, &None));
    test.hook(|_| Ok(()));
    test.engine.go_on(test.paused[0].id);
    assert_eq!(test.result().files, 2);
    test.settle(4);
    assert_eq!(test.in_bin(), 4);
    assert!(test.paused.is_empty() && !journal.exists());
    assert!(test
        .scene
        .snapshot
        .folders
        .iter()
        .all(|folder| !folder.offline));
}

impl Test {
    fn spread(&mut self) -> Spread {
        let before = self.spreads.len();
        self.engine.look_outside(self.path("library"));
        self.until("what is outside", |t| t.spreads.len() > before);
        self.spreads.last().unwrap().clone()
    }

    fn consolidate(&mut self, unique: bool) -> Brought {
        let before = self.brought.len();
        self.engine.consolidate(self.path("library"), unique);
        self.until("the move", |t| t.brought.len() > before);
        let (how, result) = self.brought.last().unwrap().clone();
        assert_eq!(how, Bring::Gather);
        result
    }

    /// Names of all files below a folder, sorted.
    fn tree(&self, folder: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut pending = vec![self.path(folder)];
        while let Some(at) = pending.pop() {
            for entry in fs::read_dir(at).into_iter().flatten().flatten() {
                match entry.path().is_dir() {
                    true => pending.push(entry.path()),
                    false => {
                        let path = entry.path();
                        let name = path.strip_prefix(self.dir.path()).unwrap();
                        out.push(name.to_str().unwrap().replace('\\', "/"));
                    }
                }
            }
        }
        out.sort();
        out
    }
}

/// Two folders with one picture in both, a pair of RAW and JPEG, one of MPO and JPEG, and
/// what is in the library already.
fn scattered() -> Vec<(&'static str, Vec<u8>)> {
    let (large, small) = (photo(3, true), photo(3, false));
    let raw = raw::file(raw::Layout::Strip, &small, &large, 1);
    vec![
        ("desk/1.jpg", photo(1, true)),
        ("desk/sub/3.jpg", large.clone()),
        ("desk/sub/3.cr2", raw),
        ("desk/notes.txt", b"mine".to_vec()),
        ("card/copy.jpg", photo(1, true)),
        ("card/5.jpg", photo(5, true)),
        ("card/5.mpo", photo(5, true)),
        ("library/2.jpg", photo(2, true)),
        ("hidden/9.jpg", photo(9, true)),
    ]
}

#[test]
fn everything_moves_into_the_library_and_nothing_is_lost() {
    let files = scattered();
    let mut test = Test::new(&files);
    test.import(&["desk", "card", "library", "hidden"], 5);
    let folder = |t: &Test, name: &str| {
        let folders = t.scene.snapshot.folders.iter();
        let mut found = folders.filter(|folder| folder.path.ends_with(name));
        found.next().map(|folder| folder.id)
    };
    let hidden = folder(&test, "hidden").unwrap();
    test.engine.set_folder_enabled(hidden, false);
    test.settle(4);
    test.engine.assign(test.all_ids(), "Group", "All of them");
    let marked = |t: &Test| {
        let mut values = t.scene.snapshot.fields.values.iter();
        let group = values.find(|value| value.name == "All of them");
        group.map_or(0, |group| group.photos.len())
    };
    test.until("the group", |t| marked(t) == 7);
    let before = test.all_ids();

    let size = |names: &[&str]| -> u64 {
        let known = files.iter().filter(|(name, _)| names.contains(name));
        known.map(|(_, bytes)| bytes.len() as u64).sum()
    };
    let spread = test.spread();
    assert_eq!((spread.folders, spread.offline), (2, 0));
    // On the same disk, only the names change.
    assert_eq!((spread.needed, spread.needed_unique), (0, 0));
    assert!(spread.fits(false) && spread.free.is_some_and(|free| free > 0));
    let outside = [
        "desk/1.jpg",
        "desk/sub/3.jpg",
        "desk/sub/3.cr2",
        "card/copy.jpg",
        "card/5.jpg",
        "card/5.mpo",
    ];
    assert_eq!(spread.bytes, size(&outside));

    let result = test.consolidate(false);
    assert_eq!((result.photos, result.failed), (6, 0), "{result:?}");
    assert_eq!(result.error, None);
    let expected = [
        "library/2.jpg",
        "library/card/5.jpg",
        "library/card/5.mpo",
        "library/card/copy.jpg",
        "library/desk/1.jpg",
        "library/desk/sub/3.cr2",
        "library/desk/sub/3.jpg",
    ];
    assert_eq!(test.tree("library"), expected);
    // What is no photo, and what the user has hidden, stays.
    assert_eq!(test.tree("desk"), ["desk/notes.txt"]);
    assert_eq!(test.tree("hidden"), ["hidden/9.jpg"]);
    assert_eq!(test.in_bin(), 0);

    // They are the same photos as before, with their groups, and the empty folders go.
    test.until("the folders", |t| {
        folder(t, "desk").is_none() && folder(t, "card").is_none()
    });
    test.settle(4);
    assert_eq!(test.all_ids(), before);
    let photos = &test.scene.snapshot.photos;
    assert!((0..photos.len()).all(|i| !photos.missing[i]));
    assert_eq!((marked(&test), before.len()), (7, 7));
    assert_eq!(test.problems, Vec::<String>::new());
    assert_eq!(test.spread().photos, 0, "nothing is left to do");

    test.restart();
    test.settle(4);
    assert_eq!(test.all_ids(), before);
}

#[test]
fn duplicates_go_first_if_the_user_wants_that() {
    let mut test = Test::new(&scattered());
    test.import(&["desk", "card", "library", "hidden"], 5);
    let result = test.consolidate(true);
    assert_eq!(result.failed, 0, "{result:?}");
    let removed = test.removed.last().expect("duplicates were removed");
    assert_eq!((removed.files, removed.skipped.len()), (1, 0));
    assert_eq!(test.in_bin(), 1);
    // One of the two is left, and no pair was taken apart.
    let left = test.tree("library");
    let copies = ["library/desk/1.jpg", "library/card/copy.jpg"];
    let kept = copies
        .iter()
        .filter(|name| left.contains(&name.to_string()));
    assert_eq!(kept.count(), 1, "{left:?}");
    for name in [
        "card/5.jpg",
        "card/5.mpo",
        "desk/sub/3.cr2",
        "desk/sub/3.jpg",
    ] {
        assert!(
            left.contains(&format!("library/{name}")),
            "{name}: {left:?}"
        );
    }
    assert_eq!(left.len(), 7);
    test.settle(5);
}

#[test]
fn stopping_the_removal_of_duplicates_moves_nothing() {
    let mut test = Test::new(&scattered());
    test.import(&["desk", "card", "library", "hidden"], 5);
    let before = test.tree("desk").len() + test.tree("card").len();
    // It is stopped while the first file is on its way, which then stays.
    let (sender, told) = channel();
    let (go, wait) = channel::<()>();
    test.hook(move |_| {
        let _ = sender.send(());
        let _ = wait.recv();
        Err(Refusal::Skip("not now".into()))
    });
    test.engine.consolidate(test.path("library"), true);
    told.recv_timeout(HANGS).unwrap();
    test.engine.stop_removing();
    // Once this is answered, the engine knows of the stop as well.
    test.review();
    drop(go);
    assert!(test.result().stopped);
    test.finish("nothing more is done");
    test.settle(5);
    assert_eq!(test.tree("desk").len() + test.tree("card").len(), before);
    assert!(test.brought.is_empty());
}

/// Files with clashing names in several folders, that are imported, moved, gathered and
/// cleaned up in any order. After each step, everything that there ever was is still there
/// outside of the bin, and has the name of no other file.
fn never_lose(seed: u64, steps: usize) {
    use memories_testkit::Rng;
    use std::collections::{BTreeMap, BTreeSet};
    const FOLDERS: [&str; 4] = ["desk", "desk/sub", "card/DCIM", "library/2024"];
    let mut rng = Rng(seed);
    let mut below = move |n: usize| rng.below(n as u64) as usize;
    let mut pool: Vec<(&str, Vec<u8>)> = (0..6).map(|n| ("jpg", photo(n, n % 2 == 0))).collect();
    let (large, small) = (photo(1, true), photo(1, false));
    pool.push(("cr2", raw::file(raw::Layout::Strip, &small, &large, 1)));
    pool.push(("txt", b"mine".to_vec()));
    let new = |below: &mut dyn FnMut(usize) -> usize| {
        let (end, bytes) = pool[below(pool.len())].clone();
        let folder = FOLDERS[below(FOLDERS.len())];
        let name = ["1", "2", "IMG", "img"][below(4)];
        (format!("{folder}/{name}.{end}"), bytes)
    };
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for _ in 0..7 {
        let (path, bytes) = new(&mut below);
        // Some systems do not tell "IMG" from "img".
        if !files.keys().any(|known| known.eq_ignore_ascii_case(&path)) {
            files.insert(path, bytes);
        }
    }
    let list: Vec<(&str, Vec<u8>)> = files.iter().map(|(p, b)| (&**p, b.clone())).collect();
    let mut test = Test::new(&list);
    for folder in ["desk", "card", "library"] {
        fs::create_dir_all(test.path(folder)).unwrap();
    }
    test.engine.add_folder(test.path("library"));
    let mut ever: BTreeSet<Vec<u8>> = files.into_values().collect();
    let read = |test: &Test, folders: &[&str]| -> BTreeMap<String, Vec<u8>> {
        let names = folders.iter().flat_map(|folder| test.tree(folder));
        names
            .map(|name| (name.clone(), fs::read(test.path(&name)).unwrap()))
            .collect()
    };
    let mut log: Vec<String> = Vec::new();
    for _ in 0..steps {
        // Until nothing happens any more, also nothing that begins a little later.
        let text = format!("quiet, seed {seed}: {log:#?}");
        test.finish(&text);
        test.until(&text, |t| {
            let photos = &t.scene.snapshot.photos;
            let known = |i: usize| photos.missing[i] || photos.content[i] != 0;
            let idle = t.progress.is_idle() && t.progress.background.is_empty();
            idle && (0..photos.len()).all(known)
        });
        test.finish(&text);
        let before = read(&test, &["desk", "card", "library"]);
        match below(9) {
            0 => {
                let folder = ["desk", "card", "desk/sub"][below(3)];
                log.push(format!("add {folder}"));
                test.engine.add_folder(test.path(folder));
            }
            1..=3 => {
                let from = ["desk", "card", "desk/sub"][below(3)];
                let how = [Bring::Copy, Bring::Move, Bring::Camera][below(3)];
                log.push(format!("{how:?} {from}"));
                let done = test.brought.len();
                test.engine
                    .bring(vec![test.path(from)], how, test.path("library"));
                test.until("the files", |t| t.brought.len() > done);
                assert_eq!(test.brought.last().unwrap().1.failed, 0, "{log:?}");
                if how != Bring::Move {
                    let after = read(&test, &["desk", "card", "library"]);
                    let same = |(name, bytes)| after.get(name) == Some(bytes);
                    assert!(before.iter().all(same), "{log:?}");
                }
            }
            4 | 5 => {
                let review = test.review();
                let identical = below(2) == 0;
                let mut files = Vec::new();
                for picture in &review.pictures {
                    let all = picture.removals(&picture.proposed());
                    files.extend(all.into_iter().filter(|_| below(4) > 0));
                }
                log.push(format!(
                    "remove {}, only identical: {identical}",
                    files.len()
                ));
                if !files.is_empty() {
                    test.engine.remove_duplicates(files, identical);
                    test.result();
                }
            }
            6 => {
                let unique = below(2) == 0;
                log.push(format!("gather, without duplicates: {unique}"));
                let result = test.consolidate(unique);
                assert_eq!(result.failed, 0, "{result:?} {log:?}");
            }
            7 => {
                let (path, bytes) = new(&mut below);
                let known = |name: &String| name.eq_ignore_ascii_case(&path);
                if !before.keys().any(known) {
                    log.push(format!("new {path}"));
                    fs::create_dir_all(test.path(&path).parent().unwrap()).unwrap();
                    fs::write(test.path(&path), &bytes).unwrap();
                    ever.insert(bytes);
                    test.engine.rescan();
                }
            }
            _ => {
                log.push("restart".into());
                test.restart();
            }
        }
        let now: BTreeSet<Vec<u8>> = read(&test, &["desk", "card", "library"])
            .into_values()
            .collect();
        let lost = ever.iter().filter(|bytes| !now.contains(*bytes)).count();
        assert_eq!(lost, 0, "seed {seed}: {log:#?}");
        let odd = now.iter().filter(|bytes| !ever.contains(*bytes)).count();
        assert_eq!(odd, 0, "a file with other contents, seed {seed}: {log:#?}");
    }
    assert_eq!(test.problems, Vec::<String>::new(), "{log:?}");
}

/// `MEMORIES_CHAOS=10` tries more.
#[test]
fn whatever_the_user_does_nothing_is_lost() {
    let times = std::env::var("MEMORIES_CHAOS").ok();
    let times: u64 = times.and_then(|times| times.parse().ok()).unwrap_or(1);
    std::thread::scope(|scope| {
        for thread in 0..4 {
            scope.spawn(move || (0..times).for_each(|n| never_lose(1 + thread + 4 * n, 25)));
        }
    });
}
