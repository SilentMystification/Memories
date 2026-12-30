//! Random things that a user does, taken back and done again. Everything must be exactly as
//! it was each time. `MEMORIES_CHAOS=10` tries more.

use crate::{AT_REST, HANGS};
use memories_catalog::Fact;
use memories_engine::{
    fields, AboutFaces, Clock, Edit, EditChange, Engine, Event, Face, Fields, Flip, GpuImport,
    Light, OpenFaces, PhotoId, Preferences, Scene, Step, Telling, Thing, MAIN_VIEW,
};
use memories_faces::sample::Colors;
use memories_testkit::exif::Exif;
use memories_testkit::photo::{jpeg, JpegSpec};
use memories_testkit::Rng;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PHOTOS: usize = 7;

struct User {
    engine: Engine,
    woken: Receiver<()>,
    scene: Arc<Scene>,
    history: [Option<String>; 2],
    /// How often it has taken something back or done it again. It also tells what can be
    /// undone when the memory of the computer gets short.
    stepped: usize,
    preferences: Preferences,
    random: Rng,
    looked: u32,
    /// The last question whether everything is done, and the last answer.
    asked: u64,
    done: u64,
}

/// Everything that can be taken back.
#[derive(Clone, Debug, PartialEq)]
struct State {
    fields: Fields,
    edits: Vec<(PhotoId, Edit)>,
    facts: BTreeMap<PhotoId, Fact>,
    notes: Vec<(PhotoId, String)>,
    faces: BTreeMap<u32, Face>,
    clocks: Vec<Clock>,
    taken: Vec<i64>,
    preferences: Preferences,
}

impl User {
    fn poll(&mut self) {
        while let Some(event) = self.engine.poll() {
            match event.without_photos() {
                Event::Scene(MAIN_VIEW, scene) => self.scene = scene,
                Event::History { undo, redo, done } => {
                    self.history = [undo, redo];
                    self.stepped += done.is_some() as usize;
                }
                Event::Preferences(preferences) => self.preferences = *preferences,
                Event::People(people) => self.looked = people.looked,
                Event::Fatal(text) => panic!("{text}"),
                Event::Done(number) => self.done = number,
                _ => {}
            }
        }
    }

    /// Until all work is done and this is so. What is so for a moment only, while work goes on,
    /// is not enough: how long that lasts differs between computers. See [`User::during`].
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
            assert!(since.elapsed() < AT_REST, "it is not so: {what}");
            let _ = self.woken.recv_timeout(Duration::from_millis(5));
        }
    }

    /// Until this is so, also in the middle of the work.
    fn during(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        loop {
            self.poll();
            if done(self) {
                return;
            }
            let _ = self.woken.recv_timeout(Duration::from_millis(20));
            assert!(start.elapsed() < HANGS, "timed out: {what}");
        }
    }

    fn state(&self) -> State {
        let snapshot = &self.scene.snapshot;
        let photos = &snapshot.photos;
        State {
            fields: (*snapshot.fields).clone(),
            edits: photos
                .edited
                .iter()
                .map(|(id, own)| (*id, own.edit))
                .collect(),
            facts: (*photos.facts).clone(),
            notes: photos
                .notes
                .iter()
                .map(|(id, text)| (*id, text.to_string()))
                .collect(),
            faces: (*photos.faces).clone(),
            clocks: snapshot.clocks.to_vec(),
            taken: photos.taken.to_vec(),
            preferences: self.preferences.clone(),
        }
    }

    /// The state once everything is done, because the scene comes later than the news about
    /// what can be undone.
    fn settled(&mut self, what: &str) -> State {
        self.asked += 1;
        self.engine.tell_when_done(self.asked);
        self.until(what, |user| user.done == user.asked);
        self.state()
    }

    fn is_like(&mut self, state: &State, what: &str) {
        let now = self.settled(what);
        for (now, then) in now.fields.values.iter().zip(&state.fields.values) {
            assert_eq!(now, then, "{what}");
        }
        assert_eq!(now, *state, "{what}");
    }

    fn below(&mut self, n: usize) -> usize {
        self.random.below(n as u64) as usize
    }

    fn one<T: Clone>(&mut self, all: &[T]) -> Option<T> {
        (!all.is_empty()).then(|| all[self.below(all.len())].clone())
    }

    fn some<T: Clone + PartialEq>(&mut self, all: &[T]) -> Vec<T> {
        let mut out: Vec<T> = Vec::new();
        for _ in 0..1 + self.below(4) {
            out.extend(self.one(all).filter(|one| !out.contains(one)));
        }
        out
    }

    /// Something that is known by now or not any more, since the scene may be older.
    fn act(&mut self) {
        let scene = self.scene.clone();
        let snapshot = &scene.snapshot;
        let ids = snapshot.photos.id.to_vec();
        let photos = self.some(&ids);
        let photo = photos[0];
        let values: Vec<u32> = snapshot
            .fields
            .values
            .iter()
            .map(|value| value.id)
            .collect();
        let value = self.one(&values).unwrap();
        let faces: Vec<u32> = snapshot.photos.faces.keys().copied().collect();
        let name = self
            .one(&["Rome", "Italy", "rome", "Anna", "Trip/Rome"])
            .unwrap();
        let on = self.below(2) == 0;
        match self.below(22) {
            0..=2 => {
                let field = self.one(&["Group", "Person", "Status", "Group"]).unwrap();
                self.engine.assign(photos, field, name);
            }
            3 => {
                let stars = self.one(&["★", "★★★", "★★★★★"]).unwrap();
                self.engine.assign(photos, "Rating", stars);
            }
            4 => self.engine.unassign(photos, value),
            5 => self.engine.clear(photos, fields::RATING),
            6 => {
                let change = match self.below(4) {
                    0 => EditChange::Turn(on),
                    1 => EditChange::Flip(Flip::Sideways),
                    2 => EditChange::Reset,
                    _ => EditChange::Light(Light {
                        contrast: self.below(3) as i8 * 10,
                        ..Default::default()
                    }),
                };
                self.engine.edit(photos, change);
            }
            7 => {
                let text = self.one(&["", "A note", "Another"]).unwrap();
                self.engine.note(photos, text.into());
            }
            8 | 9 => {
                let telling = match self.below(3) {
                    0 => Telling::Camera(on.then(|| name.into())),
                    1 => Telling::Lens(on.then(|| name.into())),
                    _ => Telling::Taken(on.then(|| 1_000_000 * self.below(5) as i64)),
                };
                self.engine.tell(photos, telling);
            }
            10 | 11 => self.engine.tag(Thing::Search(name.to_lowercase()), "Sun"),
            12 => self.engine.untag(Thing::Search(name.to_lowercase()), value),
            13 => self.engine.nest(value, on.then_some(name)),
            14 => {
                let color = self.below(6) as u8;
                self.engine.color_group(value, color);
            }
            15 => self.engine.rename_value(value, name, on),
            16 => {
                let shift = self.below(100_000) as i64 - 50_000;
                let row = snapshot.photos.position(photo).unwrap();
                let taken = snapshot.photos.taken[row].saturating_add(shift);
                self.engine.correct_clock(photo, taken, on);
            }
            17 => {
                let device = self.below(3) as u32 + 1;
                self.engine.reset_clock(device);
            }
            18 => self.engine.remove_value(value),
            19 => {
                let mut new = self.preferences.clone();
                new.spacing = 90 + self.below(30) as u8;
                new.bursts = on;
                self.engine.set_preferences(new.clone());
                self.preferences = new;
            }
            20 => {
                let faces = self.some(&faces);
                let about = match self.below(4) {
                    0 => AboutFaces::Unknown,
                    1 => AboutFaces::Ignore,
                    2 => AboutFaces::AreNot(value),
                    _ => AboutFaces::Are(name.into()),
                };
                self.engine.tell_faces(faces, about);
            }
            _ => {
                // Those that something was merged into are the most interesting.
                let merged = |value: &&memories_engine::Value| !value.unions.is_empty();
                let merged = snapshot.fields.values.iter().filter(merged);
                let inner: Vec<u32> = merged.flat_map(|v| v.unions.iter().map(|u| u.id)).collect();
                let Some(inner) = self.one(&inner) else {
                    return;
                };
                let step = if on {
                    Step::Separate(inner)
                } else {
                    Step::Lead(inner)
                };
                self.engine.change_merges(vec![step]);
                // It makes a backup first, so it comes after what is done next.
                self.settled("the merges");
            }
        }
    }

    /// Something that nobody else does, so that everything before it is done when it is.
    fn mark(&mut self, number: usize) -> String {
        let photo = self.scene.photo_id(0);
        let name = format!("Mark {number}");
        let action = format!("{name} for one photo");
        self.engine.assign(vec![photo], "Mark", &name);
        self.until("the mark", |user| {
            let mut values = user.scene.snapshot.fields.values.iter();
            values.any(|value| value.name == name) && user.history[0].as_ref() == Some(&action)
        });
        action
    }

    fn step(&mut self, undo: bool) {
        let stepped = self.stepped;
        match undo {
            true => self.engine.undo(),
            false => self.engine.redo(),
        }
        self.during("a step", |user| user.stepped > stepped);
    }
}

fn write_photos(photos: &Path) {
    for seed in 0..PHOTOS as u64 {
        let file = jpeg(&JpegSpec {
            width: 60,
            height: 40,
            seed,
            exif: Some(Exif {
                make: "Test",
                model: ["One", "Two"][seed as usize % 2],
                taken: &format!("2024:06:0{} 12:00:00", 1 + seed),
                orientation: 1,
                gps: None,
                shot: None,
            }),
            ..Default::default()
        });
        std::fs::write(photos.join(format!("{seed}.jpg")), file).unwrap();
    }
}

fn run(seed: u64, rounds: usize) {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    std::fs::create_dir(&photos).unwrap();
    write_photos(&photos);
    let (sender, woken) = channel();
    let waker = Arc::new(move || {
        let _ = sender.send(());
    });
    let models: OpenFaces = Arc::new(|_, _, _| Ok((Box::new(Colors), Box::new(Colors))));
    let data = dir.path().join("data");
    let engine = Engine::with_faces(data, GpuImport::Off, models, waker);
    let mut user = User {
        engine,
        woken,
        scene: Default::default(),
        history: Default::default(),
        stepped: 0,
        preferences: Default::default(),
        random: Rng(seed),
        looked: 0,
        asked: 0,
        done: 0,
    };
    user.engine.add_folder(photos);
    user.until("the photos", |user| user.scene.base.len() == PHOTOS);
    let mut new = user.preferences.clone();
    new.people = true;
    user.engine.set_preferences(new.clone());
    user.preferences = new;
    user.until("the faces", |user| {
        user.looked == PHOTOS as u32 && user.scene.snapshot.photos.faces.len() == PHOTOS
    });
    let mut done = 0;
    for round in 0..rounds {
        let what = format!("round {round} of seed {seed}");
        let first = user.mark(2 * round);
        let before = user.settled(&what);
        for i in 0..12 {
            user.act();
            // Most of them know what the ones before did.
            if i % 4 != 3 {
                let _ = user.woken.recv_timeout(Duration::from_millis(15));
                user.poll();
            }
        }
        user.mark(2 * round + 1);
        let after = user.settled(&what);
        let mut steps = Vec::new();
        // No step is made twice, so there cannot be more than were done.
        const MOST: usize = 1000;
        while user.history[0].as_ref() != Some(&first) {
            assert!(steps.len() < MOST, "it never comes back: {what}");
            steps.push(user.history[0].clone().unwrap());
            user.step(true);
        }
        user.is_like(&before, &format!("undone, {what}: {steps:?}"));
        done += steps.len();
        for _ in 0..steps.len() {
            user.step(false);
        }
        assert!(user.history[1].is_none(), "{what}");
        user.is_like(&after, &format!("done again, {what}: {steps:?}"));
        assert_eq!(after.fields.fault(), None, "{what}");
    }
    assert!(done > 5 * rounds, "only {done} steps");
}

#[test]
fn everything_can_be_taken_back_and_done_again() {
    let times = std::env::var("MEMORIES_CHAOS").ok();
    let times: usize = times.and_then(|times| times.parse().ok()).unwrap_or(1);
    std::thread::scope(|scope| {
        for seed in 1..=3 {
            scope.spawn(move || run(seed, 8 * times));
        }
    });
}
