use super::*;

/// From atlas.rs, toolbar.rs, menu.rs and panel.rs in `ui`.
pub(crate) const MAP_CLOSE: u64 = 4400;
pub(crate) const MAP_ALL: u64 = 4401;
pub(crate) const MAP_CLOSER: u64 = 4402;
pub(crate) const MAP_AWAY: u64 = 4403;
pub(crate) const MAP_SHOW: u64 = 4404;
pub(crate) const MAP_SLIDES: u64 = 4405;
pub(crate) const MAP_APPROACH: u64 = 4406;
pub(crate) const MAP_BUTTON: u64 = 4311;
pub(crate) const MAP_SETTING: u64 = 4104;
pub(crate) const MENU_ON_MAP: u64 = 1731;

impl Test {
    /// More photos, each taken at this latitude and longitude.
    pub(crate) fn add_places(&mut self, all: &[[f64; 2]]) {
        let before = self.viewer.scene().base.len();
        // Test pictures differ by a shift of their colors. With a small one, two are the same
        // picture for the program, which shows them as one once it has compared them.
        let shift = |seed: u64| memories_testkit::Rng(seed).below(256) as i64;
        let mut used: Vec<i64> = (0..9).map(shift).collect();
        let mut apart = move |seed: &u64| {
            let new = shift(*seed);
            let near =
                |old: &i64| (new - old).rem_euclid(256).min((old - new).rem_euclid(256)) < 16;
            let free = !used.iter().any(near);
            used.extend(free.then_some(new));
            free
        };
        // Those that are there have the first ones.
        let seeds: Vec<u64> = (2000..)
            .filter(|seed| apart(seed))
            .take(before - 9 + all.len())
            .collect();
        for (i, at) in all.iter().enumerate() {
            // Those of the same minute could be taken for a burst.
            let taken = format!("2022:07:{:02} 10:00:00", i + 1);
            let file = jpeg(&JpegSpec {
                width: 900,
                height: 600,
                seed: seeds[before - 9 + i],
                exif: Some(Exif {
                    make: "Test",
                    model: "One",
                    taken: &taken,
                    orientation: 1,
                    gps: Some(*at),
                    shot: None,
                }),
                ..Default::default()
            });
            let name = format!("placed {}.jpg", before + i);
            std::fs::write(self.photos.join(name), file).unwrap();
        }
        self.input(Input::Key(Key::Rescan));
        let count = before + all.len();
        self.until("photos with places", |t| {
            t.viewer.scene().base.len() == count && t.shared.progress().thumbs_left == 0
        });
        self.quiet();
        self.input(Input::Key(Key::Home));
        self.rest();
    }

    /// The numbers on the map, from left to right, and where they are.
    pub(crate) fn pins(&self) -> Vec<(usize, Point)> {
        let mut all = self.viewer.map_pins().expect("the map");
        all.sort_by(|a, b| a.0.center()[0].total_cmp(&b.0.center()[0]));
        all.iter().map(|(rect, n)| (*n, rect.center())).collect()
    }

    pub(crate) fn counts(&self) -> Vec<usize> {
        self.pins().iter().map(|(count, _)| *count).collect()
    }
}

#[test]
fn photos_are_on_the_map_where_they_were_taken() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let rome = [41.9, 12.5];
    let near = [41.95, 12.55];
    test.add_places(&[rome, rome, near, [40.7, -74.0], [-33.87, 151.2]]);
    test.viewer.resize([800.0, 600.0], 1.0);
    test.input(Input::Key(Key::Map));
    test.until("the places", |t| t.counts() == [1, 3, 1]);
    test.rest();
    // Nothing of the library can be reached behind it.
    assert!(!test.there(SETTINGS));
    for id in [MAP_CLOSE, MAP_ALL, MAP_CLOSER, MAP_AWAY] {
        let rect = test.viewer.target_rect(id).unwrap();
        assert!(rect.w >= 47.9 && rect.h >= 47.9, "{id}: {rect:?}");
    }
    // Land and water look different: the Sahara and the Atlantic.
    let world = test.viewer.map_width();
    let pins = test.pins();
    let green = test.green();
    let at = |latitude: f64, longitude: f64| {
        // From where New York is.
        let project = |latitude: f64, longitude: f64| {
            memories_engine::world::project([latitude, longitude].map(|v| (v * 1e6) as i32))
        };
        let (from, to) = (project(40.7, -74.0), project(latitude, longitude));
        let pixel = |i: usize| pins[0].1[i] as f64 + (to[i] - from[i]) * 800.0 / world;
        green(pixel(0) as i32, pixel(1) as i32)
    };
    let (land, water) = (at(17.0, 24.0), at(-20.0, 75.0));
    assert!((land - water).abs() > 8, "{land} {water}");

    for kind in [Touch, Mouse] {
        // A tap chooses a place, and what can be done with it comes.
        let rome = test.pins()[1].1;
        test.tap(kind, rome);
        assert_eq!(test.viewer.map_chosen().unwrap().len(), 3);
        test.tap_control(kind, MAP_APPROACH);
        test.until("closer", |t| t.counts() == [2, 1]);
        test.rest();
        assert!(test.viewer.map_width() < 0.01);
        assert_eq!(test.viewer.map_chosen().unwrap().len(), 3, "still chosen");
        test.tap_control(kind, MAP_SHOW);
        let actions = test.viewer.take_actions();
        let [Action::OpenTab(_, title)] = &actions[..] else {
            panic!("expected a tab, not {actions:?}");
        };
        assert_eq!(title, "3 photos near Rome");
        test.tap_control(kind, MAP_SLIDES);
        assert!(test.viewer.slide().is_some());
        test.input(Input::Key(Key::Escape));
        test.rest();
        assert!(test.viewer.slide().is_none() && test.viewer.map_pins().is_some());
        test.tap_control(kind, MAP_ALL);
        assert_eq!(test.counts(), [1, 3, 1]);

        // Beside the places, a tap lets go, and dragging moves the map.
        test.tap(kind, [230.0, 330.0]);
        assert!(test.viewer.map_chosen().is_none());
        test.tap_control(kind, MAP_CLOSER);
        let rome = |t: &Test| t.pins().iter().find(|(n, _)| *n == 3).map(|(_, at)| at[0]);
        let before = rome(&test).unwrap();
        // It may glide on for a while afterwards.
        test.drag(kind, [230.0, 330.0], [260.0, 320.0]);
        assert!(rome(&test).is_none_or(|after| after - before > 25.0));
        test.tap_control(kind, MAP_AWAY);
        test.tap_control(kind, MAP_ALL);
        test.double_tap(kind, test.pins()[1].1);
        test.until("closer", |t| t.counts() == [2, 1]);
        test.tap_control(kind, MAP_ALL);
        test.tap(kind, [230.0, 330.0]);
        test.tap_control(kind, MAP_CLOSE);
        assert!(test.viewer.map_pins().is_none() && test.there(SETTINGS));
        test.input(Input::Key(Key::Map));
        test.until("the places", |t| t.counts() == [1, 3, 1]);
        test.rest();
    }
    // The wheel and two fingers.
    let width = test.viewer.map_width();
    test.input(Input::Wheel([400.0, 300.0], 3.0));
    test.rest();
    assert!((width / test.viewer.map_width() - 1.95).abs() < 0.02);
    test.input(Input::Magnify([400.0, 300.0], 0.5));
    test.rest();
    assert!(test.viewer.map_width() > 0.9 * width);

    // With keys: from place to place, closer, and back.
    test.input(Input::Key(Key::Home));
    test.rest();
    test.input(Input::Key(Key::Right));
    assert_eq!(test.viewer.map_chosen().unwrap().len(), 1);
    test.input(Input::Key(Key::Right));
    assert_eq!(test.viewer.map_chosen().unwrap().len(), 3);
    test.input(Input::Key(Key::Enter));
    assert_eq!(test.viewer.take_actions().len(), 1);
    test.input(Input::Key(Key::Escape));
    assert!(test.viewer.map_chosen().is_none());
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(test.viewer.map_pins().is_none());
}

#[test]
fn the_map_opens_at_a_photo_and_follows_the_search() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Map));
    test.rest();
    assert_eq!(test.counts(), [0; 0], "no photo has a location");
    test.input(Input::Key(Key::Escape));
    test.rest();

    test.add_places(&[[41.9, 12.5], [48.85, 2.35], [48.86, 2.35]]);
    let scene = test.viewer.scene();
    let mut all = 0..scene.base.len();
    let index = all.find(|i| scene.has_location(*i)).unwrap();
    let plain = (0..scene.base.len()).find(|i| !scene.has_location(*i));
    let photo = scene.photo_id(index);
    for kind in [Mouse, Touch] {
        test.menu(kind, test.viewer.photo_position(plain.unwrap()));
        assert!(!test.there(MENU_ON_MAP));
        test.input(Input::Key(Key::Escape));
        test.rest();
        test.menu(kind, test.viewer.photo_position(index));
        test.tap_control(kind, MENU_ON_MAP);
        test.until("the place", |t| t.viewer.map_chosen().is_some());
        let chosen = test.viewer.map_chosen().unwrap();
        assert!(chosen.contains(&photo));
        assert!(test.viewer.map_width() < 0.02, "close enough to see where");
        test.rest();
        test.tap_control(kind, MAP_CLOSE);
    }
    // From the settings, and by a button in wide windows.
    test.tap_control(Touch, SETTINGS);
    test.tap_control(Touch, MAP_SETTING);
    test.until("all places", |t| t.counts() == [2, 1]);
    test.rest();
    test.tap_control(Touch, MAP_CLOSE);
    test.viewer.resize([1000.0, 600.0], 1.0);
    test.rest();
    test.tap_control(Mouse, MAP_BUTTON);
    test.until("all places", |t| t.counts() == [2, 1]);
    test.rest();
    test.tap_control(Mouse, MAP_CLOSE);
    // Only what is found is on the map.
    test.input(Input::Key(Key::Search));
    test.input(Input::Text("near:Rome".into()));
    test.until("Rome", |t| t.viewer.scene().base.len() == 1);
    test.input(Input::Key(Key::Enter));
    test.rest();
    test.input(Input::Key(Key::Map));
    test.until("one place", |t| t.counts() == [1]);
}
