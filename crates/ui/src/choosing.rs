//! Photos that are chosen together, by drawing around them or tapping them.

use crate::Point;
use memories_engine::{PhotoId, Scene};
use std::collections::HashSet;

/// How photos are chosen while one drags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Way {
    /// A line around them.
    Around,
    /// A rectangle over them.
    #[default]
    Rectangle,
    /// Painting over them.
    Brush,
    /// Whole groups, by tapping them. Dragging moves the view.
    Groups,
}

impl Way {
    pub const ALL: [Self; 4] = [Self::Around, Self::Rectangle, Self::Brush, Self::Groups];

    /// For the settings of the library.
    pub fn name(self) -> &'static str {
        match self {
            Self::Around => "around",
            Self::Rectangle => "rectangle",
            Self::Brush => "brush",
            Self::Groups => "groups",
        }
    }

    pub fn from_name(name: &str) -> Self {
        let known = Self::ALL.into_iter().find(|way| way.name() == name);
        known.unwrap_or_default()
    }

    /// What to do, for the user.
    pub fn text(self) -> &'static str {
        match self {
            Self::Around => "Draw around photos, or tap them",
            Self::Rectangle => "Drag over photos, or tap them",
            Self::Brush => "Paint over photos, or tap them",
            Self::Groups => "Tap groups",
        }
    }
}

/// Half the width of what one paints with, in logical pixels.
pub const BRUSH: f32 = 22.0;

#[derive(Default)]
pub struct Choosing {
    /// Fingers and mouse choose now, and do not move the view.
    pub active: bool,
    pub way: Way,
    /// Photos are taken away from those that are chosen, for those without a keyboard.
    pub minus: bool,
    /// What has been drawn since the finger or button went down. Of a rectangle, two corners.
    pub line: Option<Vec<Point>>,
    /// Up to where the brush has chosen what is under it.
    pub painted: usize,
    /// The photo that was clicked last, where a range begins.
    pub last: Option<PhotoId>,
    photos: HashSet<PhotoId>,
    /// Where they are in the scene, in order. A photo can be in several groups.
    places: Vec<usize>,
}

impl Choosing {
    pub fn stop(&mut self) {
        // The way is that of the last time again.
        *self = Self {
            way: self.way,
            ..Self::default()
        };
    }

    /// There is something to say about it.
    pub fn is_on(&self) -> bool {
        self.active || !self.photos.is_empty()
    }

    pub fn len(&self) -> usize {
        self.photos.len()
    }

    pub fn is_empty(&self) -> bool {
        self.photos.is_empty()
    }

    pub fn contains(&self, photo: PhotoId) -> bool {
        self.photos.contains(&photo)
    }

    pub fn photos(&self) -> Vec<PhotoId> {
        self.photos.iter().copied().collect()
    }

    pub fn places(&self) -> &[usize] {
        &self.places
    }

    pub fn toggle(&mut self, photo: PhotoId, scene: &Scene) {
        if !self.photos.remove(&photo) {
            self.photos.insert(photo);
        }
        self.renew(scene);
    }

    pub fn add(&mut self, photos: impl Iterator<Item = PhotoId>, scene: &Scene) {
        self.photos.extend(photos);
        self.renew(scene);
    }

    pub fn remove(&mut self, photos: impl Iterator<Item = PhotoId>, scene: &Scene) {
        photos.for_each(|photo| {
            self.photos.remove(&photo);
        });
        self.renew(scene);
    }

    pub fn clear(&mut self) {
        self.photos.clear();
        self.places.clear();
    }

    /// All others that the scene shows.
    pub fn invert(&mut self, scene: &Scene) {
        let all = (0..scene.layout.photos.len()).map(|place| scene.photo_id(place));
        self.photos = all.filter(|photo| !self.photos.contains(photo)).collect();
        self.renew(scene);
    }

    /// Finds them in a scene. Those that it does not show are no longer chosen, because
    /// nobody should change photos without seeing them.
    pub fn renew(&mut self, scene: &Scene) {
        self.places.clear();
        if self.photos.is_empty() {
            return;
        }
        // By row, which is much faster than looking for each photo of the scene.
        let all = &scene.snapshot.photos;
        let mut chosen = vec![false; all.len()];
        let rows = self.photos.iter().filter_map(|photo| all.position(*photo));
        rows.for_each(|row| chosen[row] = true);
        let placed = scene.layout.photos.iter().enumerate();
        let shown = placed.filter(|(_, photo)| chosen[photo.row as usize]);
        self.places.extend(shown.map(|(place, _)| place));
        self.photos = self.places.iter().map(|i| scene.photo_id(*i)).collect();
    }
}

/// The area inside a line, in small squares. Asking for a point takes the same time
/// however long the line is.
pub struct Lasso {
    columns: usize,
    inside: Vec<bool>,
}

impl Lasso {
    const CELL: f32 = 3.0;

    /// Closes the line between its ends.
    pub fn new(line: &[Point], size: [f32; 2]) -> Self {
        let [columns, rows] = size.map(|side| (side / Self::CELL).ceil().max(1.0) as usize);
        let mut inside = vec![false; columns * rows];
        for row in 0..rows {
            let y = (row as f32 + 0.5) * Self::CELL;
            // Where the line crosses this height.
            let next = line.iter().cycle().skip(1);
            let mut crossings: Vec<f32> = line
                .iter()
                .zip(next)
                .filter(|(a, b)| (a[1] <= y) != (b[1] <= y))
                .map(|(a, b)| a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]))
                .collect();
            crossings.sort_by(f32::total_cmp);
            for pair in crossings.as_chunks::<2>().0 {
                let cell = |x: f32| ((x / Self::CELL).round().max(0.0) as usize).min(columns);
                inside[row * columns..][cell(pair[0])..cell(pair[1])].fill(true);
            }
        }
        Self { columns, inside }
    }

    pub fn contains(&self, [x, y]: Point) -> bool {
        if x < 0.0 || y < 0.0 {
            return false;
        }
        let (column, row) = ((x / Self::CELL) as usize, (y / Self::CELL) as usize);
        column < self.columns && self.inside.get(row * self.columns + column) == Some(&true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_has_an_inside() {
        // Two spikes, of which the space between them is outside.
        let line = [
            [10.0, 90.0],
            [30.0, 10.0],
            [50.0, 80.0],
            [70.0, 10.0],
            [90.0, 90.0],
        ];
        let lasso = Lasso::new(&line, [100.0, 100.0]);
        for at in [[30.0, 50.0], [70.0, 50.0], [50.0, 86.0]] {
            assert!(lasso.contains(at), "{at:?}");
        }
        for at in [
            [50.0, 40.0],
            [5.0, 50.0],
            [50.0, 97.0],
            [-1.0, 50.0],
            [500.0, 50.0],
        ] {
            assert!(!lasso.contains(at), "{at:?}");
        }
        assert!(!Lasso::new(&[], [0.0; 2]).contains([0.0; 2]));
        // Also far outside of the window.
        let all = [[-1e6, -1e6], [1e6, -1e6], [1e6, 1e6], [-1e6, 1e6]];
        assert!(Lasso::new(&all, [100.0, 100.0]).contains([99.0, 1.0]));
    }

    fn scene(count: u32) -> Scene {
        let mut scene = Scene::default();
        let photos = memories_engine::Columns {
            id: (1..=count as u64).map(PhotoId).collect(),
            ..Default::default()
        };
        scene.snapshot.photos = std::sync::Arc::new(photos);
        let placed = |row| memories_engine::Placed {
            row,
            x: 0.0,
            y: 0.0,
        };
        std::sync::Arc::make_mut(&mut scene.layout).photos = (0..count).map(placed).collect();
        scene
    }

    #[test]
    fn photos_that_are_no_longer_shown_are_not_chosen() {
        let mut scene = scene(5);
        // The second one is in two groups.
        let twice = scene.layout.photos[1];
        std::sync::Arc::make_mut(&mut scene.layout)
            .photos
            .push(twice);
        let mut choosing = Choosing::default();
        choosing.add([2, 4].map(PhotoId).into_iter(), &scene);
        assert_eq!((choosing.len(), choosing.places()), (2, &[1, 3, 5][..]));
        choosing.toggle(PhotoId(5), &scene);
        choosing.toggle(PhotoId(4), &scene);
        assert_eq!(choosing.places(), [1, 4, 5]);
        std::sync::Arc::make_mut(&mut scene.layout)
            .photos
            .truncate(3);
        choosing.renew(&scene);
        assert_eq!(choosing.photos(), [PhotoId(2)]);
        choosing.invert(&scene);
        assert_eq!(choosing.photos().len(), 2);
        choosing.remove([1, 9].map(PhotoId).into_iter(), &scene);
        assert_eq!(choosing.photos(), [PhotoId(3)]);
        choosing.way = Way::Brush;
        choosing.stop();
        assert_eq!(choosing.way, Way::Brush, "as the last time");
        assert!(!choosing.is_on() && choosing.places().is_empty());
    }

    /// Run with: cargo test --release -p memories-ui -- --ignored --nocapture
    #[test]
    #[ignore = "measurement"]
    fn measure_a_million_photos() {
        let scene = scene(1_000_000);
        for count in [10, 1_000_000] {
            let mut choosing = Choosing::default();
            choosing.add((1..=count).map(PhotoId), &scene);
            let start = std::time::Instant::now();
            choosing.renew(&scene);
            println!("{count} chosen, a new scene: {:?}", start.elapsed());
        }
    }
}
