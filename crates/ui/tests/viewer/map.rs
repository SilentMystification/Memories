use super::*;

/// From atlas.rs, toolbar.rs, menu.rs and panel.rs in `ui`.
pub(crate) const MAP_CLOSE: u64 = 4400;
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
fn the_map_opens_at_a_photo_and_follows_the_search() {
    let Some(mut test) = Test::with_files() else {
        return;
    };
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
