//! Slow movement of the photo cloud when it is seen from a distance.
//!
//! Every group sways: it turns a little back and forth around its center and
//! carries what is inside along. Turning keeps all distances, so nothing that
//! was apart can overlap, and swaying keeps everything close to its own place.

use crate::camera::Camera;
use memories_engine::Scene;
use std::collections::HashMap;

/// Highest speed at the rim of a group, in logical pixels per second.
const RIM_SPEED: f64 = 5.0;
/// Farthest turn from the resting position in radians, by depth. Groups inside
/// others sway more, because they are smaller.
const REACH: [f64; 4] = [0.04, 0.12, 0.2, 0.25];
/// Fastest sway, in radians of its cycle per second: 15 seconds back and forth.
const FASTEST: f64 = std::f64::consts::TAU / 15.0;
/// Photos of this many logical pixels no longer move...
const STILL_PX: f64 = 70.0;
/// ...and smaller ones move at full speed.
const DISTANT_PX: f64 = 28.0;
/// Seconds to get going again after an interruption.
const START: f64 = 1.5;

/// Where a group is now. Matches `Turn` in photos.wgsl once converted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    /// Current center.
    pub x: f64,
    pub y: f64,
    pub cos: f64,
    pub sin: f64,
}

impl Turn {
    fn apply(&self, x: f64, y: f64) -> [f64; 2] {
        [
            self.x + x * self.cos - y * self.sin,
            self.y + x * self.sin + y * self.cos,
        ]
    }
}

fn reach(depth: u8) -> f64 {
    REACH[(depth as usize).min(REACH.len() - 1)]
}

#[derive(Default)]
pub struct Motion {
    /// Where each group is in its cycle, in radians. It rests at 0.
    phases: Vec<f64>,
    /// Identity of each group across scenes.
    names: Vec<u64>,
    /// Current place of each group.
    pub turns: Vec<Turn>,
    /// 0 when stopped, 1 at full speed.
    pace: f64,
}

impl Motion {
    /// Takes over a new scene. Groups that were there before sway on.
    pub fn set_scene(&mut self, scene: &Scene) {
        let old: HashMap<u64, f64> = self
            .names
            .iter()
            .copied()
            .zip(self.phases.iter().copied())
            .collect();
        let groups = &scene.layout.groups;
        self.names.clear();
        for group in groups {
            let parent = self.names.get(group.parent as usize).copied();
            let mut name = parent.unwrap_or(17) ^ group.key as u64;
            name = name.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            self.names.push(name ^ name >> 29);
        }
        let phase = |name| old.get(name).copied().unwrap_or(0.0);
        self.phases = self.names.iter().map(phase).collect();
        self.place(scene);
    }

    /// Computes `turns` from `phases`. Parents come before what is inside.
    fn place(&mut self, scene: &Scene) {
        self.turns.clear();
        let mut total: Vec<f64> = Vec::with_capacity(self.phases.len());
        let groups = &scene.layout.groups;
        for ((group, phase), name) in groups.iter().zip(&self.phases).zip(&self.names) {
            // Neighbors start in different directions.
            let direction = if name & 1 == 0 { 1.0 } else { -1.0 };
            let own = reach(group.depth) * phase.sin() * direction;
            let (center, before) = match groups.get(group.parent as usize) {
                None => ([group.x, group.y], 0.0),
                Some(parent) => {
                    let turn = &self.turns[group.parent as usize];
                    let center = turn.apply(group.x - parent.x, group.y - parent.y);
                    (center, total[group.parent as usize])
                }
            };
            let angle = before + own;
            total.push(angle);
            let (sin, cos) = angle.sin_cos();
            self.turns.push(Turn {
                x: center[0],
                y: center[1],
                cos,
                sin,
            });
        }
    }

    /// Moves on by some seconds. `held` stops the movement, for example while
    /// the user is aiming. Returns whether anything moves.
    ///
    /// The camera goes along with the group it looks at, so that one stays put.
    pub fn update(
        &mut self,
        scene: &Scene,
        camera: &mut Camera,
        scale: f32,
        seconds: f64,
        held: bool,
    ) -> bool {
        let zoom = camera.view.zoom.max(camera.target().zoom);
        // A typical photo is 0.83 long, for a diagonal of 1.
        let px = zoom * 0.83 / scale as f64;
        let distance = ((STILL_PX - px) / (STILL_PX - DISTANT_PX)).clamp(0.0, 1.0);
        if held || distance == 0.0 || scene.layout.groups.is_empty() {
            self.pace = 0.0;
            return false;
        }
        self.pace = (self.pace + seconds / START).min(1.0);
        let speed = self.pace * distance * seconds;
        for (group, phase) in scene.layout.groups.iter().zip(&mut self.phases) {
            // How far the rim swings to each side.
            let swing = reach(group.depth) * group.radius * zoom / scale as f64;
            let rate = (RIM_SPEED / swing.max(1.0)).min(FASTEST);
            *phase = (*phase + rate * speed) % std::f64::consts::TAU;
        }
        let watched = self.watched(scene, camera);
        let before = self.turns[watched];
        self.place(scene);
        let after = self.turns[watched];
        camera.carry(after.x - before.x, after.y - before.y);
        true
    }

    /// The innermost group around the middle of the window that is large enough
    /// to be what the user looks at.
    fn watched(&self, scene: &Scene, camera: &Camera) -> usize {
        let view = camera.view;
        let mut found = 0;
        let mut index = 0;
        while let Some(group) = scene.layout.groups.get(index) {
            let turn = &self.turns[index];
            let inside = (turn.x - view.x).hypot(turn.y - view.y) <= group.radius;
            let large = group.radius * view.zoom > 0.25 * camera.shortest_side();
            index = if inside && large {
                found = index;
                index + 1
            } else {
                group.end as usize
            };
        }
        found
    }

    /// Identity of a group, which stays the same when the scene is replaced.
    pub fn name(&self, group: u32) -> Option<u64> {
        self.names.get(group as usize).copied()
    }

    pub fn find(&self, name: u64) -> Option<u32> {
        let found = self.names.iter().position(|other| *other == name)?;
        Some(found as u32)
    }

    /// Current canvas position of a photo.
    pub fn photo(&self, scene: &Scene, index: usize) -> [f64; 2] {
        let photo = &scene.base[index];
        self.turns[photo.group as usize].apply(photo.x as f64, photo.y as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_engine::{BasePhoto, Group, Layout};

    /// Two groups inside the root, with two photos each.
    fn scene() -> Scene {
        let group = |parent, depth, key, x, radius, photos, end| Group {
            parent,
            depth,
            key,
            x,
            y: 0.0,
            radius,
            count: 2,
            photos,
            end,
        };
        let photo = |x, group| BasePhoto {
            x,
            y: 0.0,
            width: 0.8,
            height: 0.6,
            slot: 0,
            tiny_size: 0,
            group,
            padding: 0,
        };
        Scene {
            layout: Layout {
                groups: vec![
                    group(u32::MAX, 0, 0, 0.0, 20.0, 0..4, 3),
                    group(0, 1, 1, -8.0, 5.0, 0..2, 2),
                    group(0, 1, 2, 8.0, 5.0, 2..4, 3),
                ],
                ..Default::default()
            },
            base: vec![photo(-1.0, 1), photo(1.0, 1), photo(-1.0, 2), photo(2.0, 2)],
            ..Default::default()
        }
    }

    fn camera() -> Camera {
        let mut camera = Camera::new([800.0, 600.0]);
        camera.extent = 20.0;
        camera.show_all();
        camera.jump();
        camera
    }

    #[test]
    fn everything_sways_around_its_place() {
        let (scene, mut camera) = (scene(), camera());
        let mut motion = Motion::default();
        motion.set_scene(&scene);
        let place = |motion: &Motion| -> Vec<[f64; 2]> {
            (0..4).map(|i| motion.photo(&scene, i)).collect()
        };
        let before = place(&motion);
        assert_eq!(before, [[-9.0, 0.0], [-7.0, 0.0], [7.0, 0.0], [10.0, 0.0]]);
        let distance = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]);
        let mut farthest = [0f64; 4];
        let mut returns = [0; 4];
        let mut last = [0f64; 4];
        for _ in 0..30 * 120 {
            assert!(motion.update(&scene, &mut camera, 1.0, 1.0 / 30.0, false));
            for (i, (now, home)) in place(&motion).iter().zip(&before).enumerate() {
                let away = distance(*now, *home);
                farthest[i] = farthest[i].max(away);
                returns[i] += (away < 0.05 && last[i] >= 0.05) as u32;
                last[i] = away;
            }
        }
        for (i, away) in farthest.iter().enumerate() {
            // Photo 1 is the least: it is close to the centers of both groups.
            assert!((0.1..1.0).contains(away), "photo {i} went {away} away");
        }
        assert!(
            returns.iter().all(|n| *n >= 1),
            "back home {returns:?} times"
        );
        let after = place(&motion);
        assert!((distance(after[0], after[1]) - 2.0).abs() < 1e-9);
        assert!((distance(after[2], after[3]) - 3.0).abs() < 1e-9);
        let centers = [&motion.turns[1], &motion.turns[2]].map(|t| [t.x, t.y]);
        assert!((distance(centers[0], centers[1]) - 16.0).abs() < 1e-9);

        // A new scene with the same groups continues where this one is.
        motion.set_scene(&scene);
        assert_eq!(place(&motion), after);
    }

    #[test]
    fn sways_equally_fast_at_every_frame_rate() {
        let place = |rate: f64| {
            let (scene, mut camera) = (scene(), camera());
            let mut motion = Motion::default();
            motion.set_scene(&scene);
            for _ in 0..(6.0 * rate) as u32 {
                motion.update(&scene, &mut camera, 1.0, 1.0 / rate, false);
            }
            motion.photo(&scene, 0)
        };
        let expected = place(1000.0);
        for rate in [10.0, 30.0, 60.0, 144.0, 360.0] {
            let [x, y] = place(rate);
            let away = (x - expected[0]).hypot(y - expected[1]);
            assert!(away < 0.03, "{away} at {rate} frames per second");
        }
    }

    #[test]
    fn stands_still_up_close_and_while_held() {
        let (scene, mut camera) = (scene(), camera());
        let mut motion = Motion::default();
        motion.set_scene(&scene);
        assert!(!motion.update(&scene, &mut camera, 1.0, 0.1, true));
        camera.fly_to(-9.0, 0.0, 0.8, 0.6);
        // At once, so that the flight arrives where the photo is.
        assert!(!motion.update(&scene, &mut camera, 1.0, 0.1, false));
        assert_eq!(motion.photo(&scene, 0), [-9.0, 0.0]);
    }

    #[test]
    fn the_group_in_view_stays_in_place() {
        let (scene, mut camera) = (scene(), camera());
        let mut motion = Motion::default();
        motion.set_scene(&scene);
        camera.fly_to(8.0, 0.0, 12.0, 12.0);
        camera.jump();
        let window = |motion: &Motion, camera: &Camera| {
            camera.to_window(motion.turns[2].x, motion.turns[2].y)
        };
        let before = window(&motion, &camera);
        let photo = motion.photo(&scene, 3);
        for _ in 0..600 {
            motion.update(&scene, &mut camera, 1.0, 1.0 / 30.0, false);
        }
        let after = window(&motion, &camera);
        assert!((after[0] - before[0]).hypot(after[1] - before[1]) < 0.1);
        assert_ne!(motion.photo(&scene, 3), photo);
    }
}
