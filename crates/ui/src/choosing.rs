//! Photos that are chosen together, by drawing around them or tapping them.

use crate::Point;
use memories_engine::{PhotoId, Scene};
use std::collections::HashSet;

#[derive(Default)]
pub struct Choosing {
    /// Fingers and mouse choose now, and do not move the view.
    pub active: bool,
    /// What has been drawn since the finger or button went down.
    pub line: Option<Vec<Point>>,
    photos: HashSet<PhotoId>,
    /// Where they are in the scene, in order. A photo can be in several groups.
    places: Vec<usize>,
}

impl Choosing {
    pub fn stop(&mut self) {
        *self = Self::default();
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
        choosing.stop();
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
