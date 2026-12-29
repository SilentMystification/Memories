//! Slow movement of the photo cloud when it is seen from a distance, and the
//! slight tilt of each photo.
//!
//! Every photo has an anchor, its place in the layout, and drifts back and forth
//! around it. Where it is follows from its own number and one clock, so nothing is
//! kept or updated per photo: the graphics card works it out while drawing the
//! whole library, and the processor only for the photos that it has to know, which
//! are those that are drawn one by one. `photos.wgsl` has the same formula.

use crate::camera::Camera;
use memories_engine::{liveliness, tilt, Scene, DRIFT, GROUP_DRIFT, ROCKING, TILT};
use std::collections::HashMap;
use std::f64::consts::TAU;

/// Seconds after which all movement repeats. Each photo goes back and forth a
/// whole number of times until then, so the clock can start over unnoticed.
const PERIOD: f64 = 300.0;
/// Share of the reach along the main direction of a photo, and across it. Together
/// they never reach farther than [`DRIFT`], for which the layout leaves room.
const ALONG: f64 = 0.94;
const ACROSS: f64 = 0.34;
/// Photos of this many logical pixels move at the usual speed. Larger ones are slower, so
/// that what is seen moves less the closer it is. Smaller ones are quicker, or a cloud would
/// seem to stand still, as all in it moves by fewer pixels...
const PHOTO_PX: f64 = 60.0;
const SLOWER: f64 = 1.6;
const QUICKEST: f64 = 2.5;
/// Where photos have fewer pixels than the first, groups are this much quicker as well. That
/// begins at the second.
const CLOUD_PX: [f64; 2] = [16.0, 70.0];
const CLOUDS: f64 = 2.2;
/// ...and between these sizes they come to rest, because one is looked at.
const RESTING_PX: [f64; 2] = [240.0, 520.0];
/// While the drift comes to rest, photos begin to bob: so many logical pixels to every side,
/// at any zoom, and turned by so many radians. They can be aimed at as if they stood still.
const BOB_PX: f64 = 7.0;
const BOB_LEAN: f64 = 0.02;
/// That ends where one photo is larger than the window, as shares of its shorter side.
const ALONE: [f64; 2] = [1.4, 1.8];
/// Seconds in which it begins and ends.
const BOB_STARTS: f64 = 1.2;
/// The farthest that a photo is from its place, in photo units.
pub const FARTHEST: f64 = DRIFT + 2.0 * BOB_PX * 0.83 / RESTING_PX[0];
/// The same for what answers to the user.
const CALM_PX: [f64; 2] = [140.0, 400.0];
/// Groups with a larger radius get slower as well. More so, or everything in the
/// window would seem to move when only a part of a group is in it.
const GROUP_PX: f64 = 160.0;
/// Photos of this many logical pixels are upright...
const UPRIGHT_PX: f64 = 360.0;
/// ...and smaller ones are tilted fully...
const TILTED_PX: f64 = 130.0;
/// ...except where a tilt could only be seen as a rough edge.
const TINY_PX: [f64; 2] = [4.0, 9.0];
/// Seconds to get going again after an interruption, and to come to rest. Nothing ever begins
/// or stops at once, which would catch the eye.
const START: f64 = 1.5;
const STOP: f64 = 0.15;
/// Seconds in which everything gets used to a smaller zoom, so that it does not get quicker
/// all at once. To a larger one much sooner, or it would race past.
const SETTLING: f64 = 0.8;
const CLOSER: f64 = 0.1;
/// Seconds in which photos straighten, and in which they lean again.
const STRAIGHTENS: f64 = 0.15;
const LEANS: f64 = 1.0;
/// Most photos that shake at the same time. The shader has as many places.
pub const MOST_SHAKES: usize = 4;
/// How strongly a photo answers to the mouse above it, a click and a double click.
pub const HOVERED: f64 = 0.12;
pub const CLICKED: f64 = 0.26;
pub const OPENED: f64 = 0.5;
/// Largest angle of a shake in radians, how often it goes back and forth in a
/// second at first, and the seconds in which it fades to a third. It gets slower
/// as well.
const SHAKE: f64 = 0.12;
const SHAKES_PER_SECOND: f64 = 8.0;
const SHAKE_LASTS: f64 = 0.24;
const SLOWS: f64 = 0.4;
/// How much larger a photo gets by a shake, and under the mouse.
const POP: f64 = 0.07;
const RAISED: f64 = 0.025;

/// How much smaller groups and photos get while they breathe. They never get larger
/// than their place, so nothing can touch.
const GROUP_BREATH: f64 = 0.022;
const BREATH: f64 = 0.028;
/// Seconds in which breathing begins and ends.
const BREATH_STARTS: f64 = 2.0;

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

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How far a group is from its place, as a share of its radius. Slower than photos,
/// back and forth in 16 to 27 seconds.
fn group_drift(name: u64, time: f64) -> [f64; 2] {
    let share = |from: u32| (name >> from & 0xFF) as f64 / 256.0;
    let wave = |cycles: u64, start: f64| ((cycles as f64 * time + start).fract() * TAU).sin();
    let along = GROUP_DRIFT * ALONG * wave(13 + (name >> 24 & 3) * 2, share(0));
    let across = GROUP_DRIFT * ACROSS * wave(11 + (name >> 26 & 3) * 2, share(8));
    let (sin, cos) = (share(16) * TAU).sin_cos();
    [cos * along - sin * across, sin * along + cos * across]
}

/// Size of a photo at a time, from 0 to 1 of the way to its smallest. In and out in
/// 8 to 12 seconds. The same as `breath` in photos.wgsl.
fn breath(seed: u32, time: f64) -> f64 {
    let cycles = 25.0 + bits(seed, 18, 3);
    0.5 - 0.5 * ((cycles * time + bits(seed, 5, 7) / 128.0).fract() * TAU).cos()
}

/// The same for a group.
fn group_breath(name: u64, time: f64) -> f64 {
    let cycles = 23.0 + 2.0 * (name >> 28 & 3) as f64;
    let start = (name >> 32 & 0xFF) as f64 / 256.0;
    0.5 - 0.5 * ((cycles * time + start).fract() * TAU).cos()
}

/// How far a photo leans at a time, from -1 to 1. It slowly rocks around its own
/// tilt. The same as `tilt` in photos.wgsl.
fn leaning(seed: u32, time: f64) -> f64 {
    let cycles = 11.0 + 2.0 * bits(seed, 3, 3);
    let rocking = ((cycles * time + bits(seed, 10, 7) / 128.0).fract() * TAU).sin();
    (1.0 - ROCKING) * tilt(seed) + ROCKING * rocking
}

/// How a photo bobs at a time: sideways, up and down, and its angle, each from -1 to 1. Back
/// and forth in 9 to 20 seconds. The same as `bob` in photos.wgsl.
fn bob(seed: u32, time: f64) -> [f64; 3] {
    let wave = |cycles: f64, start: f64| ((cycles * time + start / 128.0).fract() * TAU).sin();
    [
        0.5 * wave(17.0 + 2.0 * bits(seed, 21, 3), bits(seed, 7, 7)),
        0.8 * wave(21.0 + 2.0 * bits(seed, 24, 3), bits(seed, 14, 7)),
        wave(15.0 + 2.0 * bits(seed, 3, 3), bits(seed, 10, 7)),
    ]
}

fn share(scene: &Scene) -> f64 {
    liveliness(scene.spacing as f64 / 100.0)
}

/// A photo that answers to the user.
#[derive(Clone, Copy)]
struct Shake {
    index: usize,
    strength: f64,
    /// Seconds since it began.
    age: f64,
    /// 1 while the mouse is above, and on its way to 0 or 1 otherwise.
    raised: f64,
}

impl Shake {
    fn left(&self) -> f64 {
        self.strength * (-self.age / SHAKE_LASTS).exp()
    }
}

/// A photo that two fingers turn.
#[derive(Clone, Copy)]
struct Twist {
    index: usize,
    /// In radians, clockwise.
    angle: f64,
    /// How much larger it is drawn, so that it stays in the window.
    size: f64,
    /// Quarters that it goes to by itself. `None` while the fingers are on it.
    goal: Option<i32>,
    /// Seconds since it was let go.
    age: f64,
    /// Quarters by which the photo itself has been turned meanwhile.
    done: i32,
    /// How much of the compass is seen, from 0 to 1.
    compass: f64,
}

/// What the compass over a photo that is turned shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Compass {
    pub index: usize,
    /// Clockwise in radians, from how the photo was before.
    pub angle: f64,
    /// Where it goes when it is let go now, in quarters.
    pub goal: i32,
    /// From 0 to 1.
    pub shown: f64,
}

impl Twist {
    /// The quarters that it goes to when it is let go now.
    fn nearest(&self) -> i32 {
        let quarters = self.angle.abs() / (TAU / 4.0);
        ((quarters + 1.0 - ENOUGH).floor().min(2.0) * self.angle.signum()) as i32
    }
}

/// Seconds in which what is left of a turn shrinks to a third.
const TURNS_IN: f64 = 0.06;
/// Seconds in which the compass comes and goes.
const COMPASS: [f64; 2] = [0.1, 0.3];
/// If the photo has not changed by then, it turns back.
const GIVES_UP: f64 = 3.0;
/// From this share of a quarter on, a photo goes on to it when it is let go.
const ENOUGH: f64 = 1.0 / 3.0;

#[derive(Default)]
pub struct Motion {
    shakes: Vec<Shake>,
    twist: Option<Twist>,
    hovered: Option<usize>,
    /// Too large on screen to move under the mouse.
    large: bool,
    /// Shakes are smaller for large photos.
    firm: f64,
    /// Nothing drifts. What answers to the user still does so, in its place.
    pub calm: bool,
    /// The user wants everything to breathe.
    pub breathing: bool,
    /// Runs like `time`, but only for breathing.
    breath_time: f64,
    /// From 0 to 1: how much of the breathing shows.
    depth: f64,
    /// From 0 to 1, in units of [`PERIOD`]. All photos follow it.
    time: f64,
    /// 0 when stopped, 1 at full speed.
    pace: f64,
    /// Logical pixels of a photo to which everything is used by now.
    seen: f64,
    /// How far a photo with the largest tilt is turned now, in radians.
    lean: f64,
    /// The clock of the photos that bob, from 0 to 1 in units of [`PERIOD`].
    bob_time: f64,
    /// How much of it shows, from 0 to 1, and how far that is in photo units.
    bobbing: f64,
    bob_reach: f64,
    /// The seed of the photo that the user looks at. It does not bob.
    still: Option<u32>,
    /// Where the center of every group is now.
    groups: Vec<[f64; 2]>,
    /// Size of every group and all in it, as a share of the usual one.
    scales: Vec<f64>,
    /// The name of every group and its own clocks for drifting and for breathing, as
    /// they are not equally fast.
    clocks: Vec<(u64, [f64; 2])>,
}

impl Motion {
    /// Moves on by some seconds. How far everything can get from its place is fixed,
    /// or it would slide away from the cursor during a zoom. Only the speed follows
    /// the zoom: far out groups are seen to move, and further in photos. `held`
    /// stops the movement. Returns whether anything moves.
    ///
    /// Up close, where all that has come to rest, photos bob a little. All but `focus`, the
    /// one that the user looks at.
    pub fn update(
        &mut self,
        scene: &Scene,
        camera: &Camera,
        scale: f32,
        seconds: f64,
        held: bool,
        focus: Option<usize>,
    ) -> bool {
        // A typical photo is 0.83 long, for a diagonal of 1.
        let logical = |zoom: f64| zoom * 0.83 / scale as f64;
        let px = logical(camera.view.zoom);
        // How fast something may get closer to where it should be.
        let share = |lasts: f64| 1.0 - (-seconds / lasts).exp();
        let going = match held {
            true => -seconds / STOP,
            false => seconds / START,
        };
        self.pace = (self.pace + going).clamp(0.0, 1.0);
        let next = px.max(logical(camera.target().zoom)).max(1e-9);
        let before = self.seen.max(1e-9);
        let lasts = if next < before { SETTLING } else { CLOSER };
        self.seen = match self.seen == 0.0 {
            true => next,
            false => before * (next / before).powf(share(lasts)),
        };
        let upright = smooth((self.seen - TILTED_PX) / (UPRIGHT_PX - TILTED_PX));
        let tiny = smooth((px - TINY_PX[0]) / (TINY_PX[1] - TINY_PX[0]));
        let lean = TILT * (1.0 - upright) * tiny;
        let lasts = if lean < self.lean { STRAIGHTENS } else { LEANS };
        self.lean += (lean - self.lean) * share(lasts);
        let leans = (lean - self.lean).abs() > 1e-4;
        if !leans {
            self.lean = lean;
        }

        // The closer the user looks, the less there is to distract them.
        let calm = smooth((px - CALM_PX[0]) / (CALM_PX[1] - CALM_PX[0]));
        self.firm = (110.0 / px.max(1.0)).min(1.0) * (1.0 - calm);
        self.large = calm == 1.0;

        let changes = self.bob(scene, camera, scale, self.seen, seconds, focus) || leans;

        let px = self.seen;
        let resting = smooth((px - RESTING_PX[0]) / (RESTING_PX[1] - RESTING_PX[0]));
        let still = self.calm && !self.breathing && self.depth == 0.0;
        if self.pace == 0.0 || resting == 1.0 || still {
            // It gets smaller, and then it moves again.
            return !still && next < 0.99 * px || changes;
        }
        let step = smooth(self.pace) * (1.0 - resting) * seconds / PERIOD;
        let goal = self.breathing as u32 as f64;
        let most = seconds / BREATH_STARTS;
        self.depth += (goal - self.depth).clamp(-most, most);
        let photos = step * (PHOTO_PX / px).powf(SLOWER).min(QUICKEST);
        let far = 1.0 - smooth((px - CLOUD_PX[0]) / (CLOUD_PX[1] - CLOUD_PX[0]));
        let step = step * (1.0 + (CLOUDS - 1.0) * far);
        let drifting = !self.calm as u32 as f64;
        self.time = (self.time + photos * drifting).fract();
        self.breath_time = (self.breath_time + photos).fract();
        let zoom = px / 0.83;
        for ((_, clocks), group) in self.clocks.iter_mut().zip(&scene.layout.groups) {
            let slower = (GROUP_PX / (group.radius * zoom).max(1e-9)).min(1.0);
            let step = step * slower * slower.sqrt();
            clocks[0] = (clocks[0] + step * drifting).fract();
            clocks[1] = (clocks[1] + step).fract();
        }
        self.place(scene);
        true
    }

    /// Moves the photos on that bob. Returns whether any does.
    fn bob(
        &mut self,
        scene: &Scene,
        camera: &Camera,
        scale: f32,
        px: f64,
        seconds: f64,
        focus: Option<usize>,
    ) -> bool {
        let focus = focus.and_then(|index| Some(scene.base.get(index)?.seed));
        let within = |[from, to]: [f64; 2], at: f64| smooth((at - from) / (to - from));
        let window = camera.shortest_side() / scale as f64;
        let near = within(RESTING_PX, px) * (1.0 - within(ALONE, px / window.max(1.0)));
        // One that is alone in its window is looked at.
        let stops = self.calm || scene.base.len() < 2 || self.still != focus;
        let goal = if stops { 0.0 } else { near };
        let most = seconds / BOB_STARTS;
        self.bobbing += (goal - self.bobbing).clamp(-most, most);
        if self.bobbing == 0.0 {
            // Only now, so that nothing jumps.
            self.still = focus;
        }
        self.bob_reach = smooth(self.bobbing) * BOB_PX * 0.83 / px;
        self.bob_time = (self.bob_time + smooth(self.pace) * seconds / PERIOD).fract();
        self.bobbing > 0.0 || (near > 0.0 && stops && !self.calm && scene.base.len() > 1)
    }

    /// How far a photo is from its place because it bobs, and its angle.
    fn bobbed(&self, seed: u32) -> [f64; 3] {
        if self.bobbing == 0.0 || self.still == Some(seed) {
            return [0.0; 3];
        }
        let [x, y, angle] = bob(seed, self.bob_time);
        let lean = BOB_LEAN * smooth(self.bobbing);
        [x * self.bob_reach, y * self.bob_reach, angle * lean]
    }

    /// For the shader: the clock of the photos that bob, how far they get and how much they
    /// lean, and the seed of the one that does not, if there is one.
    pub fn bobs(&self) -> ([f32; 4], [u32; 4]) {
        let lean = BOB_LEAN * smooth(self.bobbing);
        let bob = [self.bob_time, self.bob_reach, lean, 0.0].map(|v| v as f32);
        let still = [self.still.unwrap_or(0), self.still.is_some() as u32, 0, 0];
        (bob, still)
    }

    /// Lets a photo shake for a moment.
    pub fn shake(&mut self, index: usize, strength: f64) {
        let known = self.shakes.iter().position(|shake| shake.index == index);
        let raised = known.map_or(0.0, |known| self.shakes.remove(known).raised);
        if self.shakes.len() == MOST_SHAKES {
            self.shakes.remove(0);
        }
        self.shakes.push(Shake {
            index,
            strength,
            age: 0.0,
            raised,
        });
    }

    /// The photo under the mouse. It shakes a little when it is reached by a mouse
    /// that has `moved`, and not when a zoom brings it there.
    pub fn hover(&mut self, index: Option<usize>, moved: bool) {
        if self.hovered != index {
            self.hovered = index;
            if let Some(index) = index.filter(|_| moved && !self.large) {
                self.shake(index, HOVERED);
            }
        }
    }

    pub fn hovered(&self) -> Option<usize> {
        self.hovered
    }

    /// Returns whether a photo still shakes. The one under the mouse stays a little
    /// larger, which needs no new pictures.
    pub fn update_shakes(&mut self, seconds: f64) -> bool {
        let step = seconds / 0.12;
        for shake in &mut self.shakes {
            shake.age += seconds;
            let goal = (self.hovered == Some(shake.index) && !self.large) as u32 as f64;
            shake.raised += (goal - shake.raised).clamp(-step, step);
        }
        self.shakes
            .retain(|shake| shake.left() > 0.01 || shake.raised > 0.0);
        let steady = |shake: &Shake| {
            let under = self.hovered == Some(shake.index) && !self.large;
            shake.left() <= 0.01 && shake.raised == 1.0 && under
        };
        !self.shakes.iter().all(steady)
    }

    /// The photo that two fingers turn, or that still moves because of it.
    pub fn twisted(&self) -> Option<(usize, f64)> {
        self.twist.map(|twist| (twist.index, twist.angle))
    }

    /// Whether fingers are on it.
    pub fn is_twisting(&self) -> bool {
        self.twist.is_some_and(|twist| twist.goal.is_none())
    }

    /// One that is still on its way has to arrive first. Returns whether it begins.
    pub fn begin_twist(&mut self, index: usize) -> bool {
        // Only the compass is left of it.
        let over = |twist: &mut Twist| twist.goal == Some(0) && twist.angle == 0.0;
        self.twist.take_if(over);
        let begins = self.twist.is_none();
        self.twist.get_or_insert(Twist {
            index,
            angle: 0.0,
            size: 1.0,
            goal: None,
            age: 0.0,
            done: 0,
            compass: 0.0,
        });
        begins
    }

    pub fn compass(&self) -> Option<Compass> {
        let twist = self.twist?;
        Some(Compass {
            index: twist.index,
            angle: twist.angle + twist.done as f64 * TAU / 4.0,
            goal: twist.goal.unwrap_or_else(|| twist.nearest()) + twist.done,
            shown: twist.compass,
        })
    }

    pub fn twist_by(&mut self, angle: f64) {
        if let Some(twist) = self.twist.as_mut().filter(|twist| twist.goal.is_none()) {
            twist.angle += angle;
        }
    }

    pub fn size_twist(&mut self, size: f64) {
        if let Some(twist) = &mut self.twist {
            twist.size = size;
        }
    }

    /// The fingers are gone. Returns the photo and by how many quarters it has to be turned.
    pub fn end_twist(&mut self) -> Option<(usize, i32)> {
        let twist = self.twist.as_mut().filter(|twist| twist.goal.is_none())?;
        let goal = twist.nearest();
        twist.goal = Some(goal);
        Some((twist.index, goal))
    }

    /// The photo goes back to how it was.
    pub fn drop_twist(&mut self) {
        if let Some(twist) = &mut self.twist {
            twist.goal.get_or_insert(0);
        }
    }

    /// The photo itself is turned by so many quarters now, which looks the same.
    pub fn hand_over(&mut self, quarters: i32) {
        if let Some(twist) = &mut self.twist {
            twist.angle -= quarters as f64 * TAU / 4.0;
            twist.goal = twist.goal.map(|goal| goal - quarters);
            twist.done += quarters;
        }
    }

    /// Returns whether a photo turns by itself.
    pub fn update_twist(&mut self, seconds: f64) -> bool {
        let Some(twist) = &mut self.twist else {
            return false;
        };
        let Some(goal) = twist.goal else {
            twist.compass = (twist.compass + seconds / COMPASS[0]).min(1.0);
            return twist.compass < 1.0;
        };
        twist.compass = (twist.compass - seconds / COMPASS[1]).max(0.0);
        twist.age += seconds;
        if twist.age > GIVES_UP {
            twist.goal = Some(0);
        }
        let left = goal as f64 * TAU / 4.0 - twist.angle;
        twist.angle += left * (1.0 - (-seconds / TURNS_IN).exp());
        if goal == 0 && left.abs() < 0.002 {
            twist.angle = 0.0;
            if twist.compass == 0.0 {
                self.twist = None;
            }
        }
        true
    }

    /// Photos have other numbers in a new scene.
    pub fn renumber(&mut self, find: impl Fn(usize) -> Option<usize>) {
        self.twist = self.twist.and_then(|twist| {
            let index = find(twist.index)?;
            Some(Twist { index, ..twist })
        });
        self.hovered = self.hovered.and_then(&find);
        self.shakes.retain_mut(|shake| match find(shake.index) {
            None => false,
            Some(index) => {
                shake.index = index;
                true
            }
        });
    }

    /// Extra angle of a photo and how much larger it is drawn.
    fn shaken(&self, index: usize) -> (f64, f64) {
        let (angle, size) = self.shaking(index);
        match self.twist.filter(|twist| twist.index == index) {
            Some(twist) => (angle + twist.angle, size * twist.size),
            None => (angle, size),
        }
    }

    fn shaking(&self, index: usize) -> (f64, f64) {
        let Some(shake) = self.shakes.iter().find(|shake| shake.index == index) else {
            return (0.0, 1.0);
        };
        let turns = SHAKES_PER_SECOND * SLOWS * (1.0 - (-shake.age / SLOWS).exp());
        let angle = SHAKE * shake.left() * (turns * TAU).sin();
        let grown = POP * shake.left() + RAISED * smooth(shake.raised);
        (angle * self.firm, 1.0 + grown * self.firm)
    }

    /// Size of a photo as a share of the usual one.
    pub fn swell(&self, scene: &Scene, index: usize) -> f64 {
        let photo = &scene.base[index];
        let own = 1.0 - BREATH * self.depth * breath(photo.seed, self.breath_time);
        self.shaken(index).1 * own * self.scale(photo.group as usize)
    }

    /// Size of a group, and of the distances in it, as a share of the usual one.
    pub fn scale(&self, group: usize) -> f64 {
        self.scales[group]
    }

    /// For the shader: the number of each shaking photo counted from 1, its extra
    /// angle and its size.
    pub fn shakes(&self) -> [[f32; 4]; MOST_SHAKES] {
        let mut out = [[0.0; 4]; MOST_SHAKES];
        let twisted = self.twist.map(|twist| twist.index);
        let others = self.shakes.iter().map(|shake| shake.index);
        let others = others.filter(|index| twisted != Some(*index));
        for (out, index) in out.iter_mut().zip(twisted.into_iter().chain(others)) {
            let (angle, size) = self.shaken(index);
            *out = [(index + 1) as f32, angle as f32, size as f32, 0.0];
        }
        out
    }

    /// Works out where groups are. For a new scene, and whenever the clock has moved.
    pub fn place(&mut self, scene: &Scene) {
        let groups = &scene.layout.groups;
        let mut names = self.clocks.iter().map(|(name, _)| *name);
        if !names.by_ref().eq(groups.iter().map(|group| group.name)) {
            // Groups that were there before go on from where they are.
            let old: HashMap<u64, [f64; 2]> = self.clocks.drain(..).collect();
            let clock = |name: u64| (name, old.get(&name).copied().unwrap_or_default());
            self.clocks = groups.iter().map(|group| clock(group.name)).collect();
        }
        self.groups.clear();
        self.scales.clear();
        for (group, (_, clocks)) in groups.iter().zip(&self.clocks) {
            // Parents come first. A group takes along all that is in it.
            let parent = group.parent as usize;
            let (scale, [x, y]) = match self.groups.get(parent) {
                Some(now) => {
                    let place = &scene.layout.groups[parent];
                    let scale = self.scales[parent];
                    let away = [group.x - place.x, group.y - place.y].map(|v| v * scale);
                    (scale, [now[0] + away[0], now[1] + away[1]])
                }
                None => (1.0, [group.x, group.y]),
            };
            // The outermost one is as large as the window.
            let part = if group.depth == 0 { 0.2 } else { 1.0 };
            let drift = group_drift(group.name, clocks[0]);
            let [dx, dy] = drift.map(|v| v * group.radius * scale * part);
            self.groups.push([x + dx, y + dy]);
            let breath = GROUP_BREATH * part * self.depth * group_breath(group.name, clocks[1]);
            self.scales.push(scale * (1.0 - breath));
        }
    }

    /// Current center of a group.
    pub fn group(&self, index: usize) -> [f64; 2] {
        self.groups[index]
    }

    /// For the shader: the clock, the largest tilt, and the share of the usual
    /// drift.
    pub fn globals(&self, scene: &Scene) -> [f32; 3] {
        let lively = share(scene);
        [self.time, self.lean * lively, lively].map(|v| v as f32)
    }

    /// For the shader: the clock of breathing, and how much smaller photos get.
    pub fn breath(&self) -> [f32; 2] {
        [self.breath_time, BREATH * self.depth].map(|v| v as f32)
    }

    /// Where a photo would be on the canvas if it did not drift, for those out of sight.
    pub fn anchor(&self, scene: &Scene, index: usize) -> [f64; 2] {
        let photo = &scene.base[index];
        let group = photo.group as usize;
        let ([x, y], scale) = (self.group(group), self.scale(group));
        [x + photo.x as f64 * scale, y + photo.y as f64 * scale]
    }

    /// Current canvas position of a photo.
    pub fn photo(&self, scene: &Scene, index: usize) -> [f64; 2] {
        let photo = &scene.base[index];
        let [group_x, group_y] = self.group(photo.group as usize);
        let [x, y] = drift(photo.seed, self.time).map(|v| v * share(scene));
        let [aside, up, _] = self.bobbed(photo.seed);
        let (x, y) = (x + aside, y + up);
        let scale = self.scale(photo.group as usize);
        [
            group_x + (photo.x as f64 + x) * scale,
            group_y + (photo.y as f64 + y) * scale,
        ]
    }

    /// Angle by which a photo is turned now, clockwise in radians.
    pub fn angle(&self, scene: &Scene, index: usize) -> f64 {
        let seed = scene.base[index].seed;
        let tilted = self.lean * share(scene) * leaning(seed, self.time);
        tilted + self.bobbed(seed)[2] + self.shaken(index).0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::photos::{photo_at, visible_photos};
    use memories_engine::{BasePhoto, Group, Layout, Near};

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
            spacing: 100,
            layout: std::sync::Arc::new(Layout {
                groups: vec![Group {
                    parent: u32::MAX,
                    depth: 0,
                    key: 0,
                    name: 1,
                    x: -8.0,
                    y: 3.0,
                    alone: false,
                    radius: 20.0,
                    count: 16,
                    photos: 0..16,
                    end: 1,
                }],
                ..Default::default()
            }),
            base: std::sync::Arc::new((0..16).map(photo).collect()),
            ..Default::default()
        }
    }

    fn placed(scene: &Scene) -> Motion {
        let mut motion = Motion::default();
        motion.place(scene);
        motion
    }

    fn camera() -> Camera {
        let mut camera = Camera::new([800.0, 600.0]);
        camera.extent = 20.0;
        camera.show_all();
        camera.jump();
        camera
    }

    fn places(motion: &Motion, scene: &Scene) -> Vec<[f64; 2]> {
        // Relative to their group, which moves as well.
        let [x, y] = motion.group(0);
        let photo = |i| motion.photo(scene, i);
        let photos = (0..16).map(photo);
        photos.map(|p| [p[0] - x - 8.0, p[1] - y + 3.0]).collect()
    }

    fn distance(p: [f64; 2], q: [f64; 2]) -> f64 {
        (p[0] - q[0]).hypot(p[1] - q[1])
    }

    #[test]
    fn of_a_crowded_group_only_what_is_near_the_window_is_looked_at() {
        let mut scene = scene();
        let side = 100;
        let count = side * side;
        let layout = std::sync::Arc::make_mut(&mut scene.layout);
        (layout.groups[0].photos, layout.groups[0].radius) = (0..count, 100.0);
        let first = scene.base[0];
        let photo = |i: u32| BasePhoto {
            x: (i % side) as f32 * 1.2 - 60.0,
            y: (i / side) as f32 * 1.2 - 60.0,
            seed: i.wrapping_mul(0x9E37_79B9),
            ..first
        };
        scene.base = std::sync::Arc::new((0..count).map(photo).collect());

        let motion = placed(&scene);
        let size = [800.0, 600.0];
        let mut camera = camera();
        camera.extent = 100.0;
        camera.show_all();
        camera.jump();
        camera.zoom_now([400.0, 300.0], 20.0);
        // Without knowing where they are, all of the group are looked at.
        let all = visible_photos(&scene, &motion, &camera, size, 0.0);
        assert_eq!(all.len(), count as usize);
        scene.near = std::sync::Arc::new(Near::of(&scene.layout, &scene.base));
        let near = visible_photos(&scene, &motion, &camera, size, 0.0);
        assert!(near.len() < all.len() / 10, "{}", near.len());
        let mut inside = 0;
        for i in all {
            let [x, y] = motion.photo(&scene, i);
            let [x, y] = camera.to_window(x, y);
            if (0.0..800.0).contains(&x) && (0.0..600.0).contains(&y) {
                assert!(near.contains(&i), "{i} is in the window");
                let at = camera.to_canvas([x, y]);
                assert_eq!(photo_at(&scene, &motion, at), Some(i));
                inside += 1;
            }
        }
        assert!(inside > 0);
    }

    #[test]
    fn every_photo_drifts_around_its_own_anchor() {
        let (scene, camera) = (scene(), camera());
        let mut motion = placed(&scene);
        let anchor = |i: usize| [-8.0 + scene.base[i].x as f64, 3.0];
        let mut farthest = [0f64; 16];
        let mut passes = [0; 16];
        let mut last = places(&motion, &scene);
        let mut sum = [[0f64; 2]; 16];
        let mut steps = Vec::new();
        const FRAMES: usize = 30 * 120;
        for _ in 0..FRAMES {
            assert!(motion.update(&scene, &camera, 1.0, 1.0 / 30.0, false, None));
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
            let mut motion = placed(&scene);
            for _ in 0..(6.0 * rate) as u32 {
                motion.update(&scene, &camera, 1.0, 1.0 / rate, false, None);
            }
            motion.photo(&scene, 3)
        };
        let expected = place(1000.0);
        for rate in [10.0, 30.0, 60.0, 144.0, 360.0] {
            let away = distance(place(rate), expected);
            // Small photos go some units in this time.
            assert!(away < 0.012, "{away} at {rate} frames per second");
        }
    }

    #[test]
    fn stands_still_up_close_and_while_held() {
        let (scene, mut camera) = (scene(), camera());
        let mut motion = placed(&scene);
        motion.update(&scene, &camera, 1.0, 1.0, false, None);
        // It comes to rest in a moment, and not at once.
        let mut steps = 0;
        while motion.update(&scene, &camera, 1.0, 1.0 / 60.0, true, None) {
            steps += 1;
            assert!(steps < 600);
        }
        assert!(steps > 5);
        let before = places(&motion, &scene);
        assert!(!motion.update(&scene, &camera, 1.0, 0.1, true, None));
        camera.fly_to(-9.0, 0.0, 0.8, 0.6);
        // Before it has got going again, the user is there.
        for _ in 0..60 {
            motion.update(&scene, &camera, 1.0, 1.0 / 60.0, false, None);
        }
        let now = places(&motion, &scene);
        assert!((0..16).all(|i| distance(now[i], before[i]) < 0.01));
    }

    #[test]
    fn nothing_gets_quicker_all_at_once() {
        let (scene, mut camera) = (scene(), camera());
        let mut motion = placed(&scene);
        let mut last: Option<[f64; 2]> = None;
        let mut before = ([0.0; 2], 0.0);
        let mut most = [0f64; 2];
        // Up close, and then out with some turns of the wheel, and in again.
        let zooms = [
            (0..240, 1.0),
            (240..500, 0.8),
            (500..800, 1.0),
            (800..860, 1.2),
        ];
        camera.zoom_now([400.0, 300.0], 1e6);
        for frame in 0..860 {
            let (_, factor) = zooms
                .iter()
                .find(|(when, _)| when.contains(&frame))
                .unwrap();
            if frame % 6 == 0 && (*factor > 1.0 || camera.view.zoom * 0.83 > 15.0) {
                camera.zoom_to([400.0, 300.0], *factor);
            }
            camera.update(1.0 / 60.0);
            motion.update(&scene, &camera, 1.0, 1.0 / 60.0, false, None);
            let zoom = camera.view.zoom;
            let now = (motion.photo(&scene, 5), motion.angle(&scene, 5));
            // Pixels and radians in a second.
            let way = [0, 1].map(|i| (now.0[i] - before.0[i]) * zoom * 60.0);
            let speed = [way[0].hypot(way[1]), (now.1 - before.1).abs() * 60.0];
            if let Some(last) = last {
                most[0] = most[0].max((speed[0] - last[0]).abs());
                most[1] = most[1].max((speed[1] - last[1]).abs());
            }
            last = (frame > 0).then_some(speed);
            before = now;
        }
        assert!(most[0] < 3.0 && most[1] < 0.03, "{most:?}");
    }

    #[test]
    fn the_nearest_photo_is_found_without_looking_at_all() {
        let scene = scene();
        let motion = placed(&scene);
        let radius = scene.layout.groups[0].radius * 1.5;
        for step in 0..400 {
            let angle = step as f64 * 2.4;
            let far = radius * (step as f64 / 400.0).sqrt();
            let at = [far * angle.cos(), far * angle.sin()];
            let distance = |i: usize| {
                let [x, y] = motion.photo(&scene, i);
                (x - at[0]).hypot(y - at[1])
            };
            let all = 0..scene.base.len();
            let least = all.map(distance).fold(f64::INFINITY, f64::min);
            let found = crate::photos::nearest_photo(&scene, &motion, at).unwrap();
            assert!((distance(found) - least).abs() < 1e-9, "{at:?}");
        }
    }
}
