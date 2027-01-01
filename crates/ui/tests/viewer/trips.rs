use super::*;
use memories_engine::{Finest, PhotoId, Telling, Trip, TripPlace};

// From trips.rs, menu.rs and picker.rs.
const CLOSE: u64 = 6500;
const BACK: u64 = 6501;
const NEW: u64 = 6502;
const NO_TRIP: u64 = 6505;
const IN_TRIP: u64 = 6506;
const BESIDE: u64 = 6507;
const ADD_ALL: u64 = 6508;
const APPLY: u64 = 6509;
const LEVELS: u64 = 6510;
const ROWS: u64 = 1 << 50;
const DEVICES: u64 = 1 << 51;
const CONFLICTS: u64 = 1 << 52;
const PARTS: u64 = 1 << 53;
const TILES: u64 = 1 << 54;
const OTHERS: u64 = 1 << 40;
const PHOTO_TO_TRIP: u64 = 6601;
// From notices.rs.
const ADD: u64 = 1 << 33;

const ROME: [f64; 2] = [41.9, 12.5];
const PARIS: [i32; 2] = [48_860_000, 2_350_000];

/// The window lies or stands, and is used with a mouse or a finger.
const WAYS: [([f32; 2], PointerKind, &str); 2] = [
    ([1200.0, 700.0], Mouse, "lying"),
    ([420.0, 860.0], Touch, "standing"),
];

impl Test {
    fn trip(&self) -> Option<(u32, Trip)> {
        let fields = &self.viewer.scene().snapshot.fields;
        let mut values = fields.values.iter();
        values.find_map(|value| Some((value.id, value.trip.clone()?)))
    }

    /// Four photos of a phone, which knows where the first one was taken, and then five of a
    /// camera, one every ten minutes.
    fn with_two_devices() -> Option<Self> {
        let write = |photos: &Path| {
            for i in 0..9u64 {
                let taken = format!("2022:07:01 {:02}:{:02}:00", 10 + i / 6, i % 6 * 10);
                let file = jpeg(&JpegSpec {
                    width: 900,
                    height: 600,
                    seed: i,
                    exif: Some(Exif {
                        make: "Test",
                        model: if i < 4 { "Phone" } else { "Camera" },
                        taken: &taken,
                        orientation: 1,
                        gps: (i == 0).then_some(ROME),
                        shot: None,
                    }),
                    ..Default::default()
                });
                std::fs::write(photos.join(format!("{i}.jpg")), file).unwrap();
            }
        };
        let start =
            |dir: &Path| Engine::undisturbed(dir.join("data"), GpuImport::Off, None, waker());
        let seen = std::env::var_os("MEMORIES_PICTURES").is_some();
        let mut test = Self::with_photos(if seen { SIZE } else { UNSEEN }, 9, write, start)?;
        test.shared.dismiss_notices();
        test.come_to_rest(9);
        Some(test)
    }

    /// Moves the list until a control can be pressed, and presses it.
    fn press(&mut self, (size, kind): ([f32; 2], PointerKind), id: u64) {
        // Where the trip is, whatever is beside it.
        let middle = [size[0] * 0.7, size[1] * 0.8];
        for up in [false, true] {
            for _ in 0..40 {
                let rect = self.viewer.target_rect(id);
                if rect.is_some_and(|rect| rect.h > 47.0) {
                    let at = self.center(id);
                    self.tap(kind, at);
                    return self.rest();
                }
                let notches = if up { 1.0 } else { -1.0 };
                self.input(Input::Wheel(middle, notches));
                self.rest();
            }
        }
        self.picture("lost");
        panic!("control {id} cannot be reached");
    }

    fn taken(&self, photo: PhotoId) -> i64 {
        let photos = &self.viewer.scene().snapshot.photos;
        photos.taken[photos.position(photo).unwrap()]
    }
}

#[test]
fn a_trip_is_put_together_lying_and_standing() {
    let Some(mut test) = Test::with_two_devices() else {
        return;
    };
    for (size, kind, name) in WAYS {
        let way = (size, kind);
        test.viewer.resize(size, 1.0);
        test.rest();
        let photos = test.viewer.scene().snapshot.photos.clone();
        let mut ids: Vec<PhotoId> = photos.id.to_vec();
        ids.sort_by_key(|photo| test.taken(*photo));

        // The chosen photos go into a new trip, from its menu.
        let first = test.viewer.photo_position(0);
        test.menu(kind, first);
        test.tap_control(kind, PHOTO_TO_TRIP);
        test.input(Input::Text(format!("Italy {name}")));
        test.rest();
        test.input(Input::Key(Key::Enter));
        test.until("the trip", |t| t.trip().is_some());
        test.rest();
        let (value, trip) = test.trip().unwrap();
        assert_eq!(trip.finest, Some(Finest::City), "the usual one");

        test.input(Input::Key(Key::Trips));
        test.rest();
        // The list is beside the trip, or before it.
        test.tap_control(kind, ROWS + value as u64);
        test.rest();
        assert_eq!(test.there(BACK), name == "standing");
        assert_eq!(test.there(NEW), name == "lying");
        let photos = |t: &Test| t.viewer.scene().trip(value).unwrap().photos;
        assert_eq!(photos(&test), 1);
        test.press(way, BESIDE);
        test.press(way, ADD_ALL);
        test.until("all", |t| photos(t) == 9);
        test.rest();
        test.press(way, IN_TRIP);
        test.picture(&format!("trip-{name}"));

        // The camera has the place of the phone. Nothing finer than the user wants.
        let guessed = |t: &Test| t.viewer.scene().snapshot.photos.guessed.len();
        assert_eq!(guessed(&test), 8);
        test.press(way, LEVELS + 3);
        let finest = |t: &Test| t.trip().and_then(|(_, trip)| trip.finest);
        test.until("the country", |t| finest(t) == Some(Finest::Country));
        test.press(way, LEVELS);
        test.until("no guesses", |t| guessed(t) == 0);
        test.input(Input::Key(Key::Undo));
        test.until("one step back", |t| guessed(t) == 8);

        // An hour back and on. The camera has more photos and is the first one.
        let camera = ids[8];
        let before = test.taken(camera);
        test.press(way, DEVICES + 1);
        test.until("an hour later", |t| t.taken(camera) == before + 3600);
        test.press(way, DEVICES);
        test.until("as it was", |t| t.taken(camera) == before);
        // By two photos of the same moment.
        test.press(way, DEVICES + 2);
        assert!(!test.there(APPLY), "nothing is chosen yet");
        test.press(way, TILES);
        test.press(way, TILES + OTHERS);
        test.picture(&format!("match-{name}"));
        let scene = test.viewer.scene();
        let about = scene.trip(value).unwrap();
        let [a, b] = [0, 1].map(|i| about.devices[i].times.unwrap().0);
        test.press(way, APPLY);
        test.until("the same time", |t| t.taken(camera) == before + b - a);
        test.input(Input::Key(Key::Undo));
        test.until("as it was", |t| t.taken(camera) == before);
        test.rest();

        // A part was somewhere else, says the user, and one tap on a clue says where.
        let places = |t: &Test| -> Vec<TripPlace> {
            let parts = t.viewer.scene().trip(value).unwrap().parts;
            parts.iter().map(|part| part.place).collect()
        };
        let part = places(&test)
            .iter()
            .position(|place| matches!(place, TripPlace::Guessed(_)));
        let first = PARTS + 5 * part.unwrap() as u64;
        test.press(way, first + 3);
        test.until("fewer guesses", |t| guessed(t) < 8);
        test.input(Input::Key(Key::Undo));
        test.until("one step back", |t| guessed(t) == 8);
        test.rest();
        test.press(way, first + 1);
        test.input(Input::Text("Paris".into()));
        test.rest();
        test.picture(&format!("place-{name}"));
        test.input(Input::Key(Key::Enter));
        test.until("the town", |t| guessed(t) < 8);
        test.input(Input::Key(Key::Undo));
        test.until("one step back", |t| guessed(t) == 8);

        // Two devices in two places: both can count.
        test.shared.tell(vec![ids[4]], Telling::Place(Some(PARIS)));
        test.until("the conflict", |t| {
            !t.viewer.scene().trip(value).unwrap().conflicts.is_empty()
        });
        test.rest();
        test.picture(&format!("conflict-{name}"));
        test.press(way, CONFLICTS + 2);
        let masters = |t: &Test| t.trip().map(|(_, trip)| trip.masters.len());
        test.until("both count", |t| masters(t) == Some(2));
        test.press(way, CONFLICTS);
        test.until("one counts", |t| masters(t) == Some(1));

        // Photos in the middle are taken out. The program does not ask about those.
        let count = photos(&test);
        test.press(way, PARTS + 5 + 2);
        test.until("fewer", |t| photos(t) < count);
        test.rest();
        let asked = |t: &Test| t.trip().and_then(|(_, trip)| trip.asked);
        assert!(asked(&test).is_some());
        assert!(!test.titles().iter().any(|title| title.contains("fit")));
        test.shared.dismiss_notices();
        test.rest();
        // If they came later, it does once the trips are closed. An answer is enough for good.
        test.tap_control(kind, CLOSE);
        test.rest();
        let come_later = |t: &mut Test| {
            let (_, trip) = t.trip().unwrap();
            t.shared.set_trip(
                value,
                Trip {
                    asked: None,
                    ..trip
                },
            );
            t.until("the question", |t| t.titles().len() == 1);
            t.rest();
        };
        come_later(&mut test);
        let card = test.card();
        test.tap_control(kind, card);
        test.until("no", |t| asked(t).is_some());
        assert!(test.viewer.scene().later.is_empty());
        assert!(photos(&test) < count);
        come_later(&mut test);
        let card = test.card();
        test.tap_control(kind, card + ADD);
        test.until("yes", |t| photos(t) == count && t.titles().is_empty());

        // No trip any more.
        test.shared.dismiss_notices();
        test.input(Input::Key(Key::Trips));
        test.rest();
        test.tap_control(kind, ROWS + value as u64);
        test.rest();
        test.press(way, NO_TRIP);
        test.until("no trip", |t| t.trip().is_none());
        test.rest();
        assert!(test.there(NEW), "the list");
        test.tap_control(kind, CLOSE);
        test.rest();
        assert!(!test.there(NEW));
        test.shared.tell(vec![ids[4]], Telling::Place(None));
        test.shared.dismiss_notices();
    }
}

/// The way of a trip on the map, one photo after the other.
#[test]
fn a_trip_is_told_on_the_map() {
    const STORY: u64 = 4415;
    const NEXT: u64 = 4413;
    const PLAY: u64 = 4412;
    let Some(mut test) = Test::with_files_and_pixels() else {
        return;
    };
    let way = [[41.9, 12.5], [43.77, 11.25], [45.44, 12.33], [45.46, 9.19]];
    test.add_places(&way);
    let scene = test.viewer.scene();
    let placed = (0..scene.base.len()).filter(|i| scene.has_location(*i));
    let mut photos: Vec<_> = placed.map(|i| scene.photo_id(i)).collect();
    let columns = &scene.snapshot.photos;
    photos.sort_by_key(|photo| columns.taken[columns.position(*photo).unwrap()]);
    test.shared.add_to_trip(photos.clone(), "Italy");
    test.until("the trip", |t| t.trip().is_some());
    test.shared.dismiss_notices();
    let value = test.trip().unwrap().0;
    for (kind, size) in [(Mouse, [800.0, 600.0]), (Touch, [420.0, 600.0])] {
        test.viewer.resize(size, 1.0);
        test.input(Input::Key(Key::Trips));
        test.rest();
        if test.there(ROWS + value as u64) {
            test.tap_control(kind, ROWS + value as u64);
            test.rest();
        }
        test.tap_control(kind, STORY);
        test.until("the first stop", |t| {
            t.viewer.told() == Some((0, photos[0]))
        });
        // It goes on by itself.
        test.step = 0.2;
        // Counted in frames, because a slow computer draws only few of them in any time.
        let mut frames = 0;
        while test.viewer.told() == Some((0, photos[0])) {
            test.frame();
            frames += 1;
            assert!(frames < 300, "a minute without the next photo");
        }
        assert_eq!(test.viewer.told(), Some((1, photos[1])));
        test.tap_control(kind, PLAY);
        test.step = 1.0 / 60.0;
        test.rest();
        test.picture(&format!("story-{}", size[0]));
        let now = test.viewer.told();
        test.tap_control(kind, NEXT);
        assert_eq!(test.viewer.told(), Some((2, photos[2])), "after {now:?}");
        test.input(Input::Key(Key::Right));
        test.input(Input::Key(Key::Right));
        assert_eq!(test.viewer.told().unwrap().0, 0, "from the start again");
        test.input(Input::Key(Key::Left));
        assert_eq!(test.viewer.told().unwrap().0, 0, "there is nothing before");
        // Escape leads back to the trip, and a photo to the large view.
        test.input(Input::Key(Key::Escape));
        test.rest();
        assert!(test.there(STORY) && test.viewer.told().is_none());
        test.tap_control(kind, STORY);
        test.input(Input::Key(Key::Enter));
        test.rest();
        let opened = test
            .viewer
            .focused()
            .map(|i| test.viewer.scene().photo_id(i));
        assert_eq!(opened, Some(photos[0]));
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
}
