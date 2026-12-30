//! Turns fingers, mouse and trackpad into the same few gestures.

use crate::Point;
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerKind {
    Mouse,
    Touch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Plus,
    Minus,
    /// The photo that is looked at fills the window.
    Fit,
    Home,
    Escape,
    /// Back to where going back began, as the button of the mouse for it says.
    Forward,
    Enter,
    /// Plays or pauses a video, and is the same as Enter otherwise.
    Space,
    /// `true` with shift, which goes backwards.
    Tab(bool),
    /// Opens the menu of the photo in the middle.
    Menu,
    Settings,
    AddFolder,
    /// Asks for a folder, and whether its photos are shown, copied or moved.
    Import,
    /// Shows whose faces were found, if the user wants faces to be recognized.
    People,
    Rescan,
    FindDuplicates,
    /// Goes through duplicates to remove some.
    Remove,
    Fullscreen,
    /// Shows or hides the debug overlay.
    Debug,
    /// Records the speed, or ends that.
    Profile,
    /// Fills the window with any of the photos.
    Random,
    /// Back to the random photo before.
    RandomBack,
    /// Removes the last letter.
    Backspace,
    /// Removes the last word.
    EraseWord,
    /// Copies the text that is being typed, and takes it away.
    Cut,
    /// Adds the open photo to a group.
    AddToGroup,
    /// Shows the keywords of the open photo.
    Keywords,
    /// The other eye of a picture for 3D, then both.
    Eyes,
    /// Looks at it from further left, or right with `true`.
    Tilt(bool),
    Search,
    Undo,
    Redo,
    /// Renames the group under the mouse, or that of the selected photo.
    Rename,
    /// Shows all shortcuts.
    Help,
    /// Choose several photos, or end that.
    Select,
    /// Choose all photos, or those that are not chosen.
    SelectAll,
    Invert,
    /// Shows or hides the bar with all months.
    Timeline,
    /// From the cloud to the grid, or back.
    Grid,
    /// Photos have the colors of their labels, or of their groups.
    GroupColors,
    /// Shows the list of all groups.
    Groups,
    /// Shows the trips.
    Trips,
    /// Turns a photo by a quarter, clockwise with `true`.
    Turn(bool),
    /// Begins or ends a slideshow.
    Slides,
    /// Shows where photos were taken.
    Map,
    /// Goes through photos quickly to pick, reject and group them.
    Sort,
    /// Opens the editor.
    Edit,
    /// Copies the files of photos, to paste them elsewhere.
    CopyFile,
    /// Copies them as JPEG files.
    CopyJpeg,
    /// Gives other photos the changes that were copied in the menu.
    PasteEdit,
    /// Shows the open photo as it is in its file, and back.
    Original,
    /// Picks a photo, or rejects it.
    Flag(bool),
    /// `true` goes backwards.
    NextTab(bool),
    CloseTab,
    /// Stars from 0 to 5, then colors from 6.
    Digit(u8),
}

/// From the window system. Positions are physical pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Down(PointerKind, u64, Point),
    Move(PointerKind, u64, Point),
    Up(PointerKind, u64, Point),
    /// The system took the pointer away, or the window lost focus.
    Cancel,
    /// The system took this finger away, unless it was lifted before.
    Lost(u64),
    /// Mouse wheel, in notches. Up is positive.
    Wheel(Point, f32),
    /// Two fingers sliding on a trackpad, in pixels.
    Scroll(f32, f32),
    /// Pinching on a trackpad. Above 1 means larger.
    Magnify(Point, f32),
    /// Two fingers turning on a trackpad, clockwise in radians, until they are lifted.
    Twist(f32),
    TwistEnd,
    /// Right mouse button. Does the same as a long press.
    Secondary(Point),
    /// Middle mouse button: until it is let go, the mouse moves the view and nothing else.
    Grab(Point),
    Release,
    Key(Key),
    /// Which of these keys are held down from now on. The second one is Command on a Mac.
    Modifiers {
        shift: bool,
        control: bool,
    },
    /// Whether Alt is held down, or Option on a Mac: the mouse turns the open photo then.
    TurnKey(bool),
    /// Letters, while [`crate::Viewer::wants_text`] is true.
    Text(String),
    /// From the clipboard, after [`crate::Action::Paste`].
    Paste(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gesture {
    /// A pointer went down on the canvas.
    Touch,
    Pan(f32, f32),
    /// Center and factor.
    Zoom(Point, f32),
    /// How far two fingers have turned around their middle, clockwise in radians.
    Twist(Point, f32),
    /// Pixels per second when the last finger left.
    Fling(f32, f32),
    Tap(Point),
    DoubleTap(Point),
    LongPress(Point),
}

#[derive(Clone, Copy, Debug)]
struct Pointer {
    id: u64,
    at: Point,
}

/// Seconds.
pub const DOUBLE_TAP: f64 = 0.3;
const LONG_PRESS: f64 = 0.5;
/// How far back the speed of a flick is measured.
const FLICK: f64 = 0.08;
/// Movement that still counts as a tap, in logical pixels.
const SLOP_TOUCH: f32 = 12.0;
const SLOP_MOUSE: f32 = 4.0;
/// Fingers closer to their middle turn by a lot when they tremble. In logical pixels.
const TWISTS_FROM: f32 = 24.0;

/// Keeps what of a moving pointer is needed to tell how fast it is when let go.
pub fn follow(trail: &mut Vec<(f64, Point)>, at: Point, now: f64) {
    trail.push((now, at));
    trail.retain(|(time, _)| now - time <= FLICK);
}

/// Pixels per second with which it was let go, if that was a flick.
pub fn flick(trail: &[(f64, Point)], now: f64) -> Option<[f32; 2]> {
    let (&(from, a), &(to, b)) = trail.first().zip(trail.last())?;
    // A finger that rested before lifting did not flick.
    if to - from < 0.01 || now - to > FLICK {
        return None;
    }
    let seconds = (to - from) as f32;
    let speed = [(b[0] - a[0]) / seconds, (b[1] - a[1]) / seconds];
    (speed[0].hypot(speed[1]) > 60.0).then_some(speed)
}

#[derive(Default)]
pub struct Recognizer {
    pointers: Vec<Pointer>,
    pub scale: f32,
    start: Point,
    started: f64,
    slop: f32,
    /// Moved too far, used two fingers, or already reported a long press.
    not_a_tap: bool,
    /// Reported a long press. The finger does nothing more until it is lifted,
    /// because it never rests completely.
    held: bool,
    last_tap: Option<(f64, Point)>,
    /// Recent positions of the center of all pointers.
    trail: Vec<(f64, Point)>,
}

fn distance(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

impl Recognizer {
    /// `scale` is the number of physical pixels per logical pixel.
    pub fn new(scale: f32) -> Self {
        Self {
            scale,
            ..Default::default()
        }
    }

    pub fn is_active(&self) -> bool {
        !self.pointers.is_empty()
    }

    /// Fingers, or buttons of the mouse.
    pub fn count(&self) -> usize {
        self.pointers.len()
    }

    pub fn knows(&self, id: u64) -> bool {
        self.pointers.iter().any(|p| p.id == id)
    }

    /// In which direction each pointer is from there, in radians.
    fn directions(&self, [x, y]: Point) -> Vec<f32> {
        let direction = |p: &Pointer| (p.at[1] - y).atan2(p.at[0] - x);
        self.pointers.iter().map(direction).collect()
    }

    /// Center of all pointers and their mean distance from it.
    fn spread(&self) -> (Point, f32) {
        let n = self.pointers.len().max(1) as f32;
        let sum = |i: usize| self.pointers.iter().map(|p| p.at[i]).sum::<f32>() / n;
        let center = [sum(0), sum(1)];
        let radius = self
            .pointers
            .iter()
            .map(|p| distance(p.at, center))
            .sum::<f32>()
            / n;
        (center, radius)
    }

    pub fn down(&mut self, kind: PointerKind, id: u64, at: Point, now: f64) -> Gesture {
        self.pointers.retain(|p| p.id != id);
        if self.pointers.is_empty() {
            self.start = at;
            self.started = now;
            self.not_a_tap = false;
            self.held = false;
            self.slop = self.scale.max(1.0)
                * match kind {
                    PointerKind::Touch => SLOP_TOUCH,
                    PointerKind::Mouse => SLOP_MOUSE,
                };
        } else {
            self.not_a_tap = true;
            self.held = false;
        }
        self.pointers.push(Pointer { id, at });
        // The center jumps when a finger is added, which is not a movement.
        self.trail.clear();
        Gesture::Touch
    }

    pub fn moved(&mut self, id: u64, at: Point, now: f64) -> Vec<Gesture> {
        let Some(i) = self.pointers.iter().position(|p| p.id == id) else {
            return Vec::new();
        };
        let (old_center, old_radius) = self.spread();
        if !self.not_a_tap {
            if distance(at, self.start) <= self.slop {
                return Vec::new();
            }
            self.not_a_tap = true;
        }
        let before = self.directions(old_center);
        // The first movement past the slop is reported from the start, so the
        // canvas stays under the finger.
        self.pointers[i].at = at;
        if self.held {
            return Vec::new();
        }
        let (center, radius) = self.spread();
        follow(&mut self.trail, center, now);
        let mut out = vec![Gesture::Pan(
            center[0] - old_center[0],
            center[1] - old_center[1],
        )];
        if self.pointers.len() > 1 && old_radius > 1.0 && radius > 1.0 {
            out.push(Gesture::Zoom(center, radius / old_radius));
        }
        if self.pointers.len() > 1 && old_radius.min(radius) > TWISTS_FROM * self.scale.max(1.0) {
            let after = self.directions(center);
            let apart = after.iter().zip(&before).map(|(to, from)| to - from);
            // The short way around.
            let turns = apart.map(|by| (by + PI).rem_euclid(TAU) - PI);
            let turn = turns.sum::<f32>() / self.pointers.len() as f32;
            if turn.abs() > 1e-4 {
                out.push(Gesture::Twist(center, turn));
            }
        }
        out
    }

    pub fn up(&mut self, id: u64, at: Point, now: f64) -> Option<Gesture> {
        // It was long enough, but no frame came in time to say so.
        if let Some(late) = self.tick(now) {
            self.pointers.retain(|p| p.id != id);
            return Some(late);
        }
        let i = self.pointers.iter().position(|p| p.id == id)?;
        self.pointers.remove(i);
        let trail = std::mem::take(&mut self.trail);
        if !self.pointers.is_empty() {
            return None;
        }
        if !self.not_a_tap {
            let double = self.last_tap.take().is_some_and(|(time, place)| {
                now - time <= DOUBLE_TAP && distance(place, at) <= 3.0 * self.slop
            });
            if double {
                return Some(Gesture::DoubleTap(at));
            }
            self.last_tap = Some((now, at));
            return Some(Gesture::Tap(at));
        }
        flick(&trail, now).map(|[x, y]| Gesture::Fling(x, y))
    }

    pub fn cancel(&mut self) {
        self.pointers.clear();
        self.trail.clear();
        self.last_tap = None;
    }

    /// Call every frame. Reports a long press while the finger is still down.
    pub fn tick(&mut self, now: f64) -> Option<Gesture> {
        let pressing = self.pointers.len() == 1 && !self.not_a_tap;
        if !pressing || now - self.started < LONG_PRESS {
            return None;
        }
        (self.not_a_tap, self.held) = (true, true);
        Some(Gesture::LongPress(self.start))
    }

    /// A long press may still happen, so frames are needed.
    pub fn is_waiting(&self) -> bool {
        self.pointers.len() == 1 && !self.not_a_tap
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PointerKind::{Mouse, Touch};

    #[test]
    fn taps() {
        let mut r = Recognizer::default();
        r.down(Touch, 1, [100.0, 100.0], 0.0);
        assert_eq!(r.moved(1, [106.0, 103.0], 0.05), []);
        let tap = Some(Gesture::Tap([106.0, 103.0]));
        assert_eq!(r.up(1, [106.0, 103.0], 0.1), tap);
        r.down(Touch, 2, [104.0, 100.0], 0.2);
        let double = Some(Gesture::DoubleTap([104.0, 100.0]));
        assert_eq!(r.up(2, [104.0, 100.0], 0.25), double);
        // A third tap starts over.
        r.down(Touch, 3, [104.0, 100.0], 0.3);
        assert!(matches!(
            r.up(3, [104.0, 100.0], 0.35),
            Some(Gesture::Tap(_))
        ));
    }

    #[test]
    fn nothing_follows_a_long_press() {
        let mut r = Recognizer::new(1.0);
        r.down(Touch, 1, [5.0, 5.0], 0.0);
        assert_eq!(r.tick(0.4), None);
        assert_eq!(r.tick(0.6), Some(Gesture::LongPress([5.0, 5.0])));
        assert_eq!(r.tick(0.62), None);
        assert_eq!(r.moved(1, [5.0, 5.0], 0.65), []);
        assert_eq!(r.moved(1, [60.0, 5.0], 0.7), []);
        assert_eq!(r.up(1, [80.0, 5.0], 0.71), None);
        // The next one works as usual.
        r.down(Touch, 1, [5.0, 5.0], 1.0);
        assert_eq!(r.moved(1, [60.0, 5.0], 1.1).len(), 1);
    }

    #[test]
    fn long_presses_do_not_need_a_frame() {
        let mut r = Recognizer::new(1.0);
        r.down(Touch, 1, [5.0, 5.0], 0.0);
        let press = Some(Gesture::LongPress([5.0, 5.0]));
        assert_eq!(r.up(1, [6.0, 5.0], 0.9), press);
        assert!(!r.is_active());
    }

    #[test]
    fn drag_and_flick() {
        let mut r = Recognizer::default();
        r.down(Mouse, 0, [0.0, 0.0], 0.0);
        // Nothing is lost to the slop.
        assert_eq!(r.moved(0, [10.0, 0.0], 0.01), [Gesture::Pan(10.0, 0.0)]);
        r.moved(0, [20.0, 0.0], 0.02);
        r.moved(0, [30.0, 0.0], 0.03);
        let Some(Gesture::Fling(x, y)) = r.up(0, [30.0, 0.0], 0.035) else {
            panic!("expected a flick");
        };
        assert!((x - 1000.0).abs() < 1.0 && y == 0.0, "{x}");
        // Holding still before letting go stops the canvas.
        r.down(Mouse, 0, [0.0, 0.0], 1.0);
        r.moved(0, [50.0, 0.0], 1.1);
        assert_eq!(r.up(0, [50.0, 0.0], 1.5), None);
    }

    #[test]
    fn two_fingers_turn_around_their_middle() {
        let mut r = Recognizer::new(1.0);
        r.down(Touch, 1, [0.0, 100.0], 0.0);
        r.down(Touch, 2, [200.0, 100.0], 0.0);
        let mut turned = 0.0;
        // Once around half a circle, across the place where angles start over.
        for step in 1..=90 {
            let (sin, cos) = (step as f32 * 2.0).to_radians().sin_cos();
            for (id, side) in [(1, -100.0), (2, 100.0)] {
                let at = [100.0 + side * cos, 100.0 + side * sin];
                for gesture in r.moved(id, at, 0.0) {
                    if let Gesture::Twist(_, by) = gesture {
                        turned += by;
                    }
                }
            }
        }
        assert!((turned - PI).abs() < 0.01, "{turned}");
        assert!(r.knows(2) && !r.knows(3));
    }

    #[test]
    fn pinch() {
        let mut r = Recognizer::default();
        r.down(Touch, 1, [100.0, 100.0], 0.0);
        r.down(Touch, 2, [200.0, 100.0], 0.01);
        let out = r.moved(2, [300.0, 100.0], 0.02);
        let expected = [Gesture::Pan(50.0, 0.0), Gesture::Zoom([200.0, 100.0], 2.0)];
        assert_eq!(out, expected);
        // Lifting one finger neither taps nor moves the canvas.
        assert_eq!(r.up(1, [100.0, 100.0], 0.03), None);
        assert_eq!(r.moved(2, [301.0, 100.0], 0.04), [Gesture::Pan(1.0, 0.0)]);
        r.cancel();
        assert!(!r.is_active());
    }
}
