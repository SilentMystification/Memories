//! Slow movement of the photo cloud when it is seen from a distance, and the
//! slight tilt of each photo.
//!
//! Every photo has an anchor, its place in the layout, and drifts back and forth
//! around it. Where it is follows from its own number and one clock, so nothing is
//! kept or updated per photo: the graphics card works it out while drawing the
//! whole library, and the processor only for the photos that it has to know, which
//! are those that are drawn one by one. `photos.wgsl` has the same formula.

use crate::camera::Camera;
use memories_engine::{Scene, DRIFT};
use std::f64::consts::TAU;

/// Seconds after which all movement repeats. Each photo goes back and forth a
/// whole number of times until then, so the clock can start over unnoticed.
const PERIOD: f64 = 300.0;
/// Share of the reach along the main direction of a photo, and across it. Together
/// they never reach farther than [`DRIFT`], for which the layout leaves room.
const ALONG: f64 = 0.94;
const ACROSS: f64 = 0.34;
/// Largest tilt in radians, to either side.
const TILT: f64 = 0.16;
/// Photos of this many logical pixels no longer move...
const STILL_PX: f64 = 110.0;
/// ...and smaller ones move at full speed.
const DISTANT_PX: f64 = 50.0;
/// Photos of this many logical pixels are upright...
const UPRIGHT_PX: f64 = 170.0;
/// ...and smaller ones are tilted fully...
const TILTED_PX: f64 = 50.0;
/// ...except where a tilt could only be seen as a rough edge.
const TINY_PX: [f64; 2] = [4.0, 9.0];
/// Seconds to get going again after an interruption.
const START: f64 = 1.5;

/// A number from a few bits of a photo's seed.
fn bits(seed: u32, from: u32, count: u32) -> f64 {
    (seed >> from & ((1 << count) - 1)) as f64
}

/// How far a photo is from its anchor at a time from 0 to 1. The same as `drift` in
/// photos.wgsl.
fn drift(seed: u32, time: f64) -> [f64; 2] {
    // Back and forth in 10 to 23 seconds.
    let cycles = [
        17.0 + 2.0 * bits(seed, 21, 3),
        13.0 + 2.0 * bits(seed, 24, 3),
    ];
    let wave = |cycles: f64, start: f64| ((cycles * time + start / 128.0).fract() * TAU).sin();
    let along = DRIFT * ALONG * wave(cycles[0], bits(seed, 7, 7));
    let across = DRIFT * ACROSS * wave(cycles[1], bits(seed, 14, 7));
    let (sin, cos) = (bits(seed, 0, 7) / 128.0 * TAU).sin_cos();
    [cos * along - sin * across, sin * along + cos * across]
}

/// -1 to 1. The same as `tilt` in photos.wgsl.
fn tilt(seed: u32) -> f64 {
    bits(seed, 27, 5) / 31.0 * 2.0 - 1.0
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Default)]
pub struct Motion {
    /// From 0 to 1, in units of [`PERIOD`]. All photos follow it.
    time: f64,
    /// 0 when stopped, 1 at full speed.
    pace: f64,
    /// How far a photo with the largest tilt is turned now, in radians.
    lean: f64,
}

impl Motion {
    /// Moves on by some seconds. `held` stops the movement, for example while
    /// the user is aiming. Returns whether anything moves.
    pub fn update(&mut self, camera: &Camera, scale: f32, seconds: f64, held: bool) -> bool {
        // A typical photo is 0.83 long, for a diagonal of 1.
        let logical = |zoom: f64| zoom * 0.83 / scale as f64;
        let px = logical(camera.view.zoom);
        // Follows the zoom and nothing else, so photos straighten under the hand.
        let upright = smooth((px - TILTED_PX) / (UPRIGHT_PX - TILTED_PX));
        let tiny = smooth((px - TINY_PX[0]) / (TINY_PX[1] - TINY_PX[0]));
        self.lean = TILT * (1.0 - upright) * tiny;

        let px = px.max(logical(camera.target().zoom));
        let distance = ((STILL_PX - px) / (STILL_PX - DISTANT_PX)).clamp(0.0, 1.0);
        if held || distance == 0.0 {
            self.pace = 0.0;
            return false;
        }
        self.pace = (self.pace + seconds / START).min(1.0);
        self.time = (self.time + self.pace * distance * seconds / PERIOD).fract();
        true
    }

    /// For the shader: the clock and the largest tilt.
    pub fn globals(&self) -> [f32; 2] {
        [self.time, self.lean].map(|v| v as f32)
    }

    /// Current canvas position of a photo.
    pub fn photo(&self, scene: &Scene, index: usize) -> [f64; 2] {
        let photo = &scene.base[index];
        let group = &scene.layout.groups[photo.group as usize];
        let [x, y] = drift(photo.seed, self.time);
        [group.x + photo.x as f64 + x, group.y + photo.y as f64 + y]
    }

    /// Angle by which a photo is turned now, clockwise in radians.
    pub fn angle(&self, scene: &Scene, index: usize) -> f64 {
        self.lean * tilt(scene.base[index].seed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_engine::{BasePhoto, Group, Layout};

    /// Photos in a group whose center is not that of the canvas.
    fn scene() -> Scene {
        let photo = |i: u32| BasePhoto {
            x: i as f32 * 1.2,
            y: 0.0,
            width: 0.8,
            height: 0.6,
            slot: 0,
            tiny_size: 0,
            group: 0,
            seed: i.wrapping_mul(0x9E37_79B9),
        };
        Scene {
            layout: Layout {
                groups: vec![Group {
                    parent: u32::MAX,
                    depth: 0,
                    key: 0,
                    name: 1,
                    x: -8.0,
                    y: 3.0,
                    radius: 20.0,
                    count: 16,
                    photos: 0..16,
                    end: 1,
                }],
                ..Default::default()
            },
            base: (0..16).map(photo).collect(),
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

    fn places(motion: &Motion, scene: &Scene) -> Vec<[f64; 2]> {
        (0..16).map(|i| motion.photo(scene, i)).collect()
    }

    fn distance(p: [f64; 2], q: [f64; 2]) -> f64 {
        (p[0] - q[0]).hypot(p[1] - q[1])
    }

    #[test]
    fn every_photo_drifts_around_its_own_anchor() {
        let (scene, camera) = (scene(), camera());
        let mut motion = Motion::default();
        let anchor = |i: usize| [-8.0 + scene.base[i].x as f64, 3.0];
        let mut farthest = [0f64; 16];
        let mut passes = [0; 16];
        let mut last = places(&motion, &scene);
        let mut sum = [[0f64; 2]; 16];
        let mut steps = Vec::new();
        const FRAMES: usize = 30 * 120;
        for _ in 0..FRAMES {
            assert!(motion.update(&camera, 1.0, 1.0 / 30.0, false));
            let now = places(&motion, &scene);
            for i in 0..16 {
                let away = distance(now[i], anchor(i));
                farthest[i] = farthest[i].max(away);
                passes[i] += (away < 0.04 && distance(last[i], anchor(i)) >= 0.04) as u32;
                (0..2).for_each(|k| sum[i][k] += (now[i][k] - anchor(i)[k]) / FRAMES as f64);
            }
            steps.push([1, 2].map(|i| [now[i][0] - last[i][0], now[i][1] - last[i][1]]));
            last = now;
        }
        for i in 0..16 {
            assert!((0.08..=DRIFT).contains(&farthest[i]), "{i}: {farthest:?}");
            assert!(passes[i] >= 5, "{i} came by {passes:?} times");
            assert!(sum[i][0].hypot(sum[i][1]) < 0.02, "{i} is off its anchor");
        }
        // Neighbors do not move together.
        let same = steps
            .iter()
            .filter(|[a, b]| a[0] * b[0] + a[1] * b[1] > 0.0);
        let share = same.count() as f64 / steps.len() as f64;
        assert!((0.2..0.8).contains(&share), "{share}");
    }

    #[test]
    fn nothing_jumps_when_the_clock_starts_over() {
        for seed in (0..200u32).map(|i| i.wrapping_mul(0x9E37_79B9)) {
            let [before, after] = [1.0 - 1e-9, 0.0].map(|time| drift(seed, time));
            assert!(distance(before, after) < 1e-6);
            // The farthest that the layout has room for.
            let most = (0..1000).map(|i| drift(seed, i as f64 / 1000.0));
            assert!(most.map(|p| p[0].hypot(p[1])).fold(0.0, f64::max) <= DRIFT);
        }
    }

    #[test]
    fn drifts_equally_fast_at_every_frame_rate() {
        let place = |rate: f64| {
            let (scene, camera) = (scene(), camera());
            let mut motion = Motion::default();
            for _ in 0..(6.0 * rate) as u32 {
                motion.update(&camera, 1.0, 1.0 / rate, false);
            }
            motion.photo(&scene, 3)
        };
        let expected = place(1000.0);
        for rate in [10.0, 30.0, 60.0, 144.0, 360.0] {
            let away = distance(place(rate), expected);
            assert!(away < 0.005, "{away} at {rate} frames per second");
        }
    }

    #[test]
    fn stands_still_up_close_and_while_held() {
        let (scene, mut camera) = (scene(), camera());
        let mut motion = Motion::default();
        motion.update(&camera, 1.0, 1.0, false);
        let before = places(&motion, &scene);
        assert!(!motion.update(&camera, 1.0, 0.1, true));
        camera.fly_to(-9.0, 0.0, 0.8, 0.6);
        // At once, so that the flight arrives where the photo is.
        assert!(!motion.update(&camera, 1.0, 0.1, false));
        assert_eq!(places(&motion, &scene), before);
    }

    #[test]
    fn photos_straighten_while_zooming_in() {
        let (scene, mut camera) = (scene(), camera());
        let mut motion = Motion::default();
        let mut lean = |px: f64| {
            camera.view.zoom = px / 0.83;
            motion.update(&camera, 1.0, 0.0, true);
            let angles = (0..16).map(|i| motion.angle(&scene, i));
            angles.collect::<Vec<_>>()
        };
        let far = lean(40.0);
        assert!(far.iter().all(|angle| angle.abs() <= TILT));
        assert!(far.iter().any(|a| *a > 0.05) && far.iter().any(|a| *a < -0.05));
        let mut last = far;
        for px in [60.0, 90.0, 120.0, 150.0] {
            let now = lean(px);
            for (now, last) in now.iter().zip(&last) {
                assert!(now.abs() < last.abs() && now * last > 0.0, "at {px}");
            }
            last = now;
        }
        assert!(lean(180.0).iter().all(|angle| *angle == 0.0));
        assert!(lean(3.0).iter().all(|angle| *angle == 0.0));
    }
}
