//! Limits that a change of the program must not break by accident: time and work for a
//! large library. They are several times what the cloud machine needs while it runs other
//! tests, so only something that grew a lot goes beyond them.
//!
//! For a million photos in the whole program: `large_library` in `docs/development.md`.

#[path = "large/library.rs"]
mod library;

use memories_engine::{Criterion, Engine, Event, GpuImport, PhotoId, Preferences, Scene};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PHOTOS: usize = 200_000;

struct Ui {
    engine: Engine,
    woken: Receiver<()>,
    scene: Arc<Scene>,
    preferences: Preferences,
}

impl Ui {
    /// Waits for a scene, and fails if it takes longer than this many seconds.
    fn within(&mut self, limit: f64, what: &str, done: impl Fn(&Scene) -> bool) {
        let start = Instant::now();
        while !done(&self.scene) {
            let _ = self.woken.recv_timeout(Duration::from_millis(20));
            while let Some(event) = self.engine.poll() {
                match event {
                    Event::Scene(_, scene) => self.scene = scene,
                    Event::Preferences(preferences) => self.preferences = *preferences,
                    Event::Problem(text) | Event::Fatal(text) => panic!("{text}"),
                    _ => {}
                }
            }
            assert!(start.elapsed().as_secs() < 30, "{what} does not end");
        }
        let took = start.elapsed().as_secs_f64();
        println!("{what}: {took:.2} s, at most {limit} s");
        assert!(
            took < limit,
            "{what} took {took:.1} s, and not {limit} s at most"
        );
    }
}

fn has(scene: &Scene, name: &str) -> bool {
    let mut values = scene.snapshot.fields.values.iter();
    values.any(|value| value.name == name)
}

#[test]
fn a_large_library_stays_fast() {
    let dir = tempfile::tempdir().unwrap();
    library::make(PHOTOS, dir.path());
    let (sender, woken) = channel();
    let waker = Arc::new(move || {
        let _ = sender.send(());
    });
    let mut ui = Ui {
        engine: Engine::start(dir.path().into(), GpuImport::Off, waker),
        woken,
        scene: Default::default(),
        preferences: Default::default(),
    };
    // A few of them were taken by chance in the same second with the same camera: bursts.
    ui.within(10.0, "the start", |scene| {
        scene.snapshot.photos.len() == PHOTOS && scene.base.len() > PHOTOS - PHOTOS / 1000
    });
    let all = ui.scene.base.len();

    // Nothing moves, so nothing may be arranged again.
    let some = |nth: usize| -> Vec<PhotoId> {
        let ids = ui.scene.snapshot.photos.id.iter();
        ids.step_by(nth).copied().collect()
    };
    let (tenth, few) = (some(10), some(5000));
    // The first start saves the place of each photo, and what follows waits for it.
    ui.engine.assign(some(PHOTOS), "Keyword", "One");
    ui.within(10.0, "saving all places", |s| has(s, "One"));
    let first = ui.scene.clone();
    ui.engine.assign(tenth, "Keyword", "Many");
    ui.within(2.5, "a keyword for a tenth of the photos", |s| {
        has(s, "Many")
    });
    ui.engine.undo();
    ui.within(2.5, "taking it back", |s| !has(s, "Many"));
    ui.engine.assign(few, "Rating", "★★★★★");
    ui.within(2.5, "some stars", |s| s.marks.len() > first.marks.len());
    assert!(
        Arc::ptr_eq(&first.layout, &ui.scene.layout),
        "arranged again"
    );
    let day = first.thing(2).expect("the first day of the first year");
    ui.engine.tag(day, "A day");
    ui.within(3.0, "a keyword for a day", |s| has(s, "A day"));

    ui.engine.search("2019 stars:3..5");
    ui.within(3.0, "a search", |s| !s.search.is_empty());
    assert!(!ui.scene.base.is_empty() && ui.scene.base.len() < PHOTOS);
    ui.engine.search("");
    ui.within(3.0, "everything again", |s| s.base.len() == all);
    let mut preferences = ui.preferences.clone();
    preferences.criteria = vec![Criterion::Device, Criterion::Month];
    ui.engine.set_preferences(preferences);
    ui.within(8.0, "another grouping", |s| {
        s.criteria.len() == 2 && s.criteria[1] == Criterion::Month
    });
}
