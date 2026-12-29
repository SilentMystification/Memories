//! Where the view is on the canvas, with smooth movement.

use crate::Point;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Canvas position at the center of the window, in photo units.
    pub x: f64,
    pub y: f64,
    /// Pixels per photo unit.
    pub zoom: f64,
}

/// What kind of movement is going on, which tells what is worth preparing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Movement {
    /// Nothing heads anywhere. A dragged canvas counts as this too.
    Rest,
    ZoomingIn,
    ZoomingOut,
    /// On the way to something else at the same size.
    Flying,
    /// Gliding or flung across the canvas.
    Panning,
}

/// How long a pinch still counts as going on after its last change.
const PINCH_LASTS: f64 = 0.25;
/// Seconds over which the speed of zooming is taken, and for how long it is expected to go on.
/// Loading a photo takes about as long.
const PACE: f64 = 0.3;
const FORESEEN: f64 = 0.4;
/// Nobody knows more than that about the future.
const MOST_FORESEEN: f64 = 4.0;

#[derive(Clone, Debug)]
pub struct Camera {
    /// What is drawn now.
    pub view: View,
    target: View,
    /// Canvas and window position kept together while zooming.
    anchor: Option<([f64; 2], Point)>,
    /// Pixels per second, after a flick.
    fling: [f64; 2],
    /// Radius of everything there is, from the origin.
    pub extent: f64,
    /// Around a single photo, if that is all there is to see.
    pub frame: Option<Frame>,
    size: [f32; 2],
    /// What everything is fitted into, around the middle, if that is not the whole window.
    room: Option<[f32; 2]>,
    /// Kept free at each side and above and below by what is fitted into the window, in pixels.
    margin: Option<[f32; 2]>,
    /// The zoom at which the photo that is zoomed in on is shown pixel by pixel.
    exact: f64,
    /// Canvas position that was zoomed around or flown to last.
    zoom_point: [f64; 2],
    /// Seconds for which a pinch counts as going on; negative when outwards.
    pinching: f64,
    /// The target was set by [`Camera::fly_to`].
    flying: bool,
    /// How fast the user zooms, as the logarithm of the factor for each second.
    pace: f64,
    /// The zoom that was wanted at the last update.
    wanted: f64,
    /// By how much everything is turned around the middle of the window, clockwise in radians.
    /// Between half a turn to the left and to the right.
    turn: f64,
    /// Where that goes by itself.
    turning_to: Option<f64>,
}

/// The middle of the window never leaves this rectangle. So at least half of
/// the window shows it beside an edge, and a quarter at a corner, once it is
/// larger than the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Center and size, in photo units.
    pub center: [f64; 2],
    pub size: [f64; 2],
    /// Width in pixels of what is inside.
    pub pixels: f64,
}

/// Window pixels per pixel of a photo at the closest.
const MAGNIFIED: f64 = 8.0;

/// Until a photo has this share of its size in the whole window, the mouse counts as
/// much as its middle, and from the second one on only its middle.
const MOUSE_COUNTS: [f64; 2] = [0.2, 0.6];
/// The mouse stays within this share of a photo that is zoomed in on: first while
/// it is small, where the rest is for its tilt and drift, and then once it is large.
const MOUSE_INSIDE: [f64; 2] = [0.6, 0.88];

/// How fast the view gets away from the middle of everything while zooming in from
/// seeing all of it. With 1, no more than the empty canvas beside it would never be in
/// the window. More lets a photo at the edge get to the middle of the window.
const LEEWAY: f64 = 1.5;

/// Seconds for the remaining distance to shrink to a third.
const SMOOTHNESS: f64 = 0.075;
const FLING_SMOOTHNESS: f64 = 0.32;
/// The same for a view that turns by itself.
const TURN_SMOOTHNESS: f64 = 0.06;
/// So close to upright or to another quarter, a view that is let go turns there. In radians.
const NEAR_QUARTER: f64 = 0.1;

/// The same direction, between half a turn to the left and to the right.
fn short_way(turn: f64) -> f64 {
    (turn + PI).rem_euclid(TAU) - PI
}

impl Camera {
    pub fn new(size: [f32; 2]) -> Self {
        let view = View {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
        };
        Self {
            view,
            target: view,
            anchor: None,
            fling: [0.0; 2],
            extent: 1.0,
            frame: None,
            size,
            room: None,
            margin: None,
            exact: 0.0,
            zoom_point: [0.0; 2],
            pinching: 0.0,
            flying: false,
            pace: 0.0,
            wanted: 1.0,
            turn: 0.0,
            turning_to: None,
        }
    }

    pub fn resize(&mut self, size: [f32; 2]) {
        self.size = size;
    }

    pub fn set_room(&mut self, room: Option<[f32; 2]>) {
        self.room = room;
    }

    fn center(&self) -> [f64; 2] {
        [self.size[0] as f64 / 2.0, self.size[1] as f64 / 2.0]
    }

    pub fn to_canvas(&self, at: Point) -> [f64; 2] {
        let [dx, dy] = self.upright(at);
        [
            self.view.x + dx / self.view.zoom,
            self.view.y + dy / self.view.zoom,
        ]
    }

    pub fn to_window(&self, x: f64, y: f64) -> Point {
        let zoom = self.view.zoom;
        self.from_upright([(x - self.view.x) * zoom, (y - self.view.y) * zoom])
    }

    /// Where a place in the window would be if the view was not turned, in pixels from the middle.
    pub fn upright(&self, at: Point) -> [f64; 2] {
        let [cx, cy] = self.center();
        self.along([at[0] as f64 - cx, at[1] as f64 - cy])
    }

    pub fn from_upright(&self, [dx, dy]: [f64; 2]) -> Point {
        let ([cx, cy], (sin, cos)) = (self.center(), self.turn.sin_cos());
        [
            (cx + dx * cos - dy * sin) as f32,
            (cy + dx * sin + dy * cos) as f32,
        ]
    }

    /// A way in the window as one on the canvas, in pixels.
    fn along(&self, [dx, dy]: [f64; 2]) -> [f64; 2] {
        let (sin, cos) = self.turn.sin_cos();
        [dx * cos + dy * sin, dy * cos - dx * sin]
    }

    /// The room in the window that something upright on the canvas needs, as the view is turned.
    pub fn box_of(&self, [w, h]: [f32; 2]) -> [f32; 2] {
        let (sin, cos) = (self.turn.sin().abs() as f32, self.turn.cos().abs() as f32);
        [w * cos + h * sin, w * sin + h * cos]
    }

    /// The smallest upright part of the canvas around the window, with a margin in pixels.
    pub fn around(&self, [w, h]: [f32; 2]) -> [[f64; 2]; 2] {
        let [right, below] = [self.size[0] + w, self.size[1] + h];
        let corners = [[-w, -h], [right, -h], [right, below], [-w, below]];
        let corners = corners.map(|at| self.to_canvas(at));
        let side = |i: usize, pick: fn(f64, f64) -> f64| {
            corners.iter().map(|at| at[i]).reduce(pick).unwrap_or(0.0)
        };
        [
            [side(0, f64::min), side(1, f64::min)],
            [side(0, f64::max), side(1, f64::max)],
        ]
    }

    /// By how much the view is turned, clockwise in radians.
    pub fn turn(&self) -> f64 {
        self.turn
    }

    /// Turns the view at once, around a place in the window.
    pub fn turn_by(&mut self, by: f64, at: Point) {
        self.settle();
        let before = self.to_canvas(at);
        (self.turn, self.turning_to) = (short_way(self.turn + by), None);
        self.hold(before, at);
        self.keep_in_reach();
        self.target = self.view;
    }

    /// The view is let go: it stays as it is, unless it is nearly upright or at another quarter.
    pub fn end_turn(&mut self) {
        let quarter = (self.turn / FRAC_PI_2).round() * FRAC_PI_2;
        let near = (self.turn - quarter).abs() < NEAR_QUARTER;
        self.turning_to = near.then_some(quarter);
    }

    pub fn turn_upright(&mut self) {
        self.turning_to = (self.turn != 0.0).then_some(0.0);
    }

    /// Returns whether it still turns.
    fn update_turn(&mut self, seconds: f64) -> bool {
        let Some(goal) = self.turning_to else {
            return false;
        };
        let left = goal - self.turn;
        self.turn += left * (1.0 - (-seconds / TURN_SMOOTHNESS).exp());
        if left.abs() < 0.002 {
            (self.turn, self.turning_to) = (short_way(goal), None);
        }
        true
    }

    /// Zooms at once around the middle of the window, also what is still ahead.
    pub fn grow(&mut self, factor: f64) {
        self.view.zoom *= factor;
        self.target.zoom *= factor;
        self.wanted *= factor;
    }

    fn limits(&self) -> (f64, f64) {
        if let Some(frame) = &self.frame {
            let fit = self.fit(frame.size[0], frame.size[1]);
            let closest = MAGNIFIED * frame.pixels / frame.size[0];
            return (fit * 0.5, closest.max(fit * 4.0));
        }
        let shortest = self.size[0].min(self.size[1]).max(1.0) as f64;
        let all = shortest / (2.2 * self.extent.max(0.5));
        // Closest: a photo four times as large as the window, or far beyond its own pixels.
        let closest = (shortest * 5.0).max(self.exact * MAGNIFIED);
        (all * 0.6, closest.max(all * 2.0))
    }

    /// Follows a finger or a dragged mouse exactly.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.settle();
        let [dx, dy] = self.along([dx as f64, dy as f64]);
        self.view.x -= dx / self.view.zoom;
        self.view.y -= dy / self.view.zoom;
        self.keep_in_reach();
        self.target = self.view;
    }

    /// Lets the canvas glide on, in pixels per second.
    pub fn fling(&mut self, vx: f32, vy: f32) {
        self.fling = [vx as f64, vy as f64];
    }

    /// Zooms at once around a window position. For pinching.
    pub fn zoom_now(&mut self, at: Point, factor: f32) {
        self.settle();
        let before = self.to_canvas(at);
        let (low, high) = self.limits();
        self.view.zoom = (self.view.zoom * factor as f64).clamp(low, high);
        self.hold(before, at);
        self.keep_in_reach();
        self.target = self.view;
        self.zoom_point = before;
        // Fingers that rest tremble a little.
        if (factor - 1.0).abs() > 0.002 {
            self.pinching = PINCH_LASTS.copysign(factor as f64 - 1.0);
        }
    }

    /// Zooms smoothly around a window position. For wheels, keys and buttons.
    pub fn zoom_to(&mut self, at: Point, factor: f32) {
        let (low, high) = self.limits();
        self.fling = [0.0; 2];
        self.zoom_point = self.to_canvas(at);
        self.anchor = Some((self.zoom_point, at));
        self.pinching = 0.0;
        self.flying = false;
        self.target.zoom = (self.target.zoom * factor as f64).clamp(low, high);
    }

    /// Zooms in smoothly between the mouse and something below it with this center
    /// and size. While that is small, its middle and the mouse count the same. The
    /// larger it gets, the more it moves to the middle of the window, and it is there
    /// once it fills it. Then this returns false and does nothing: the user looks at
    /// a part of it.
    ///
    /// It never moves away from under the mouse, or the next turn of the wheel would
    /// be beside it. So it gets to the middle only as fast as it grows. If it is beside the
    /// mouse, it comes closer with each turn.
    ///
    /// Starts from where the camera is heading, so quick turns of the wheel lead to
    /// the same place as slow ones.
    pub fn zoom_on(&mut self, at: Point, [x, y]: [f64; 2], size: [f64; 2], factor: f32) -> bool {
        let fit = self.fit(size[0], size[1]);
        if self.target.zoom >= fit * 0.999 {
            return false;
        }
        let from = self.goal().view;
        let from_zoom = from.zoom;
        // Exactly there, and not beyond it.
        let zoom = (from.zoom * factor as f64).min(fit);
        let grown = zoom / from.zoom;
        // What is left of the way to the middle in pixels, if only the photo counted.
        let rest = (1.0 - zoom / fit).max(0.0) / (1.0 - from.zoom / fit).max(1e-9);
        let left = grown.powi(-2).min(rest);
        let share =
            ((zoom / fit - MOUSE_COUNTS[0]) / (MOUSE_COUNTS[1] - MOUSE_COUNTS[0])).clamp(0.0, 1.0);
        let large = share * share * (3.0 - 2.0 * share);
        let inside = MOUSE_INSIDE[0] + (MOUSE_INSIDE[1] - MOUSE_INSIDE[0]) * large;
        let mouse = self.upright(at);
        // All from the middle of the window, in pixels.
        let goal = |from: f64, center: f64, i: usize| {
            let mouse = mouse[i];
            let before = (center - from) * from_zoom;
            // Where the photo would be if only the mouse counted, and only the photo.
            let (held, centered) = (mouse + (before - mouse) * grown, before * left);
            let after = held + (centered - held) * (0.5 + 0.5 * large);
            // Not past the middle.
            let after = if after * before < 0.0 { 0.0 } else { after };
            let (most, gap) = (size[i] / 2.0 * zoom * inside, (before - mouse).abs());
            let most = match gap > size[i] / 2.0 * from_zoom {
                true => most.max(gap / grown),
                false => most,
            };
            center - after.clamp(mouse - most, mouse + most) / zoom
        };
        self.fling = [0.0; 2];
        self.anchor = None;
        self.pinching = 0.0;
        self.flying = false;
        self.zoom_point = [x, y];
        self.target = View {
            x: goal(from.x, x, 0),
            y: goal(from.y, y, 1),
            zoom,
        };
        true
    }

    /// Glides by a distance in pixels.
    pub fn glide(&mut self, dx: f32, dy: f32) {
        self.anchor = None;
        self.flying = false;
        self.pinching = 0.0;
        let [dx, dy] = self.along([dx as f64, dy as f64]);
        self.target.x += dx / self.target.zoom;
        self.target.y += dy / self.target.zoom;
        if let Some(frame) = self.frame {
            frame.hold(&mut self.target);
        }
    }

    /// Flies to a rectangle around `x`, `y`, so that it fills most of the window.
    pub fn fly_to(&mut self, x: f64, y: f64, width: f64, height: f64) {
        self.anchor = None;
        self.fling = [0.0; 2];
        let zoom = self.fit(width, height);
        self.target = View { x, y, zoom };
        self.zoom_point = [x, y];
        self.pinching = 0.0;
        self.flying = true;
    }

    /// The same for something round, such as a group.
    pub fn fly_to_round(&mut self, x: f64, y: f64, across: f64) {
        self.fly_to(x, y, across, across);
        self.target.zoom = self.fit_round(across);
    }

    /// Flies back to a view that was there before.
    pub fn fly_view(&mut self, view: View) {
        self.anchor = None;
        self.fling = [0.0; 2];
        self.target = view;
        self.zoom_point = [view.x, view.y];
        self.pinching = 0.0;
        self.flying = true;
    }

    /// Like [`Camera::fly_to`], but shows the longer side with `pixels`, or fewer
    /// if the window is too small for that.
    pub fn fly_to_size(&mut self, x: f64, y: f64, size: [f64; 2], pixels: f64) {
        self.fly_to(x, y, size[0], size[1]);
        self.target.zoom = self.target.zoom.min(pixels / size[0].max(size[1]));
    }

    /// One can zoom in to several times this. See [`MAGNIFIED`].
    pub fn set_exact(&mut self, zoom: f64) {
        self.exact = zoom;
    }

    /// Room for the controls, which are at the edges of the window.
    pub fn set_margin(&mut self, margin: [f32; 2]) {
        self.margin = Some(margin);
    }

    /// The zoom at which something of this size fills the window, as far as the controls let
    /// it. In a view that is turned, all of its corners are in the window.
    pub fn fit(&self, width: f64, height: f64) -> f64 {
        self.fit_turned(width, height, self.turning_to.unwrap_or(self.turn))
    }

    /// The same as the view is turned now, and not as it will be in a moment.
    pub fn fit_now(&self, width: f64, height: f64) -> f64 {
        self.fit_turned(width, height, self.turn)
    }

    fn fit_turned(&self, width: f64, height: f64, turn: f64) -> f64 {
        let (sin, cos) = (turn.sin().abs(), turn.cos().abs());
        self.fit_upright(width * cos + height * sin, width * sin + height * cos)
    }

    /// The same for something round, which needs the same room however it is turned.
    fn fit_round(&self, across: f64) -> f64 {
        self.fit_upright(across, across)
    }

    fn fit_upright(&self, width: f64, height: f64) -> f64 {
        let [w, h] = self.room.unwrap_or(self.size);
        let margin = self.margin.unwrap_or([w * 0.05, h * 0.05]);
        let left = |side: f32, margin: f32| (side - 2.0 * margin.min(side * 0.1)) as f64;
        (left(w, margin[0]) / width).min(left(h, margin[1]) / height)
    }

    /// Between seeing the whole photo and seeing its pixels as they are.
    pub fn toggle_detail(&mut self, at: Point) {
        let Some(frame) = self.frame else { return };
        let exact = frame.pixels / frame.size[0];
        let fit = self.fit(frame.size[0], frame.size[1]);
        // A photo smaller than the window is enlarged instead.
        let close = if exact > fit * 1.1 { exact } else { fit * 2.5 };
        if self.target.zoom < close * 0.99 {
            self.zoom_to(at, (close / self.target.zoom) as f32);
        } else {
            let [x, y] = frame.center;
            self.fly_to(x, y, frame.size[0], frame.size[1]);
        }
    }

    /// Everything there is can be seen, and nothing of it is cut off.
    pub fn sees_all(&self) -> bool {
        let radius = self.extent * self.view.zoom;
        let (middle, [cx, cy]) = (self.to_window(0.0, 0.0), self.center());
        let fits = |at: f32, half: f64| (at as f64 - half).abs() + radius <= half;
        self.frame.is_none() && fits(middle[0], cx) && fits(middle[1], cy)
    }

    pub fn shortest_side(&self) -> f64 {
        self.size[0].min(self.size[1]) as f64
    }

    /// What is seen has moved away from the origin by a factor, and then by some
    /// distance.
    pub fn follow(&mut self, factor: f64, [dx, dy]: [f64; 2]) {
        self.anchor = None;
        for view in [&mut self.view, &mut self.target] {
            (view.x, view.y) = (view.x * factor + dx, view.y * factor + dy);
        }
    }

    /// What is looked at has moved by this, and stays where it is in the window. A zoom or a
    /// flight goes on.
    pub fn go_along(&mut self, [dx, dy]: [f64; 2]) {
        for view in [&mut self.view, &mut self.target] {
            (view.x, view.y) = (view.x + dx, view.y + dy);
        }
        let points = self.anchor.iter_mut().map(|(canvas, _)| canvas);
        for [x, y] in points.chain([&mut self.zoom_point]) {
            (*x, *y) = (*x + dx, *y + dy);
        }
    }

    pub fn show_all(&mut self) {
        self.fly_to_round(0.0, 0.0, self.extent * 2.0);
    }

    /// Ends any movement where it is. For a finger that touches the canvas.
    pub fn settle(&mut self) {
        self.pinching = 0.0;
        self.flying = false;
        self.target = self.view;
        self.anchor = None;
        self.fling = [0.0; 2];
    }

    pub fn jump(&mut self) {
        self.view = self.target;
        self.anchor = None;
    }

    pub fn target(&self) -> View {
        self.target
    }

    /// The camera as it will be once it has arrived, if nothing else happens.
    pub fn goal(&self) -> Camera {
        let mut goal = self.clone();
        if self.fling != [0.0; 2] {
            return goal;
        }
        goal.view = self.target;
        goal.turn = self.turning_to.unwrap_or(self.turn);
        if let Some((canvas, at)) = self.anchor {
            goal.hold(canvas, at);
        }
        goal.settle();
        goal.keep_in_reach();
        goal
    }

    /// Canvas position that was last zoomed around or flown to.
    pub fn zoom_point(&self) -> [f64; 2] {
        self.zoom_point
    }

    /// On its way to something that was opened, and not zoomed by hand.
    pub fn is_flying(&self) -> bool {
        self.flying
    }

    /// A pinch arrives at once, but is taken to go on for a moment.
    pub fn is_pinching(&self) -> bool {
        self.pinching != 0.0
    }

    pub fn movement(&self) -> Movement {
        if self.fling != [0.0; 2] {
            return Movement::Panning;
        }
        // The last part of an approach is too small to see.
        let ratio = self.target.zoom / self.view.zoom;
        if self.pinching > 0.0 || ratio > 1.002 {
            return Movement::ZoomingIn;
        }
        if self.pinching < 0.0 || ratio < 1.0 / 1.002 {
            return Movement::ZoomingOut;
        }
        let goal = self.goal().view;
        let far = (goal.x - self.view.x).hypot(goal.y - self.view.y) * self.view.zoom;
        match (far > 2.0, self.flying) {
            (false, _) => Movement::Rest,
            (true, true) => Movement::Flying,
            (true, false) => Movement::Panning,
        }
    }

    /// By how much more the user will have zoomed in a moment from now, if they go on as they
    /// do. At least 1.
    pub fn foreseen(&self) -> f64 {
        (self.pace * FORESEEN).exp().clamp(1.0, MOST_FORESEEN)
    }

    /// Turns of a wheel come one by one, so they are spread over a moment. A flight says
    /// nothing about what comes after it.
    fn update_pace(&mut self, seconds: f64) {
        let wanted = std::mem::replace(&mut self.wanted, self.target.zoom);
        self.pace *= (-seconds / PACE).exp();
        if self.flying || self.fling != [0.0; 2] {
            self.pace = 0.0;
        } else {
            self.pace += (self.target.zoom / wanted).ln() / PACE;
        }
    }

    /// Advances time. Returns whether the view is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        let turning = self.update_turn(seconds);
        self.update_view(seconds) || turning
    }

    fn update_view(&mut self, seconds: f64) -> bool {
        self.update_pace(seconds);
        let before = self.view;
        self.pinching = (self.pinching.abs() - seconds)
            .max(0.0)
            .copysign(self.pinching);
        if self.fling != [0.0; 2] {
            // The exact distance for a speed that keeps falling, so that it does
            // not depend on how many frames it is divided into.
            let slower = (-seconds / FLING_SMOOTHNESS).exp();
            let glide = FLING_SMOOTHNESS * (1.0 - slower);
            let [x, y] = self.along(self.fling);
            self.view.x -= x * glide / self.view.zoom;
            self.view.y -= y * glide / self.view.zoom;
            self.fling = self.fling.map(|v| v * slower);
            if self.fling[0].hypot(self.fling[1]) < 8.0 {
                self.fling = [0.0; 2];
            }
            self.keep_in_reach();
            self.target = self.view;
            return true;
        }
        let step = 1.0 - (-seconds / SMOOTHNESS).exp();
        // Interpolating the logarithm makes zooming feel even.
        let ratio = self.target.zoom / self.view.zoom;
        self.view.zoom *= ratio.powf(step);
        if let Some((canvas, at)) = self.anchor {
            self.hold(canvas, at);
            (self.target.x, self.target.y) = (self.view.x, self.view.y);
        } else {
            // Move in step with the zoom, so that a flight heads for its goal.
            let share = if (ratio - 1.0).abs() > 1e-3 {
                let left = 1.0 / before.zoom - 1.0 / self.target.zoom;
                (1.0 / before.zoom - 1.0 / self.view.zoom) / left
            } else {
                step
            };
            self.view.x += (self.target.x - self.view.x) * share;
            self.view.y += (self.target.y - self.view.y) * share;
        }
        self.keep_in_reach();
        let far = (self.target.x - self.view.x).hypot(self.target.y - self.view.y) * self.view.zoom;
        if (self.target.zoom / self.view.zoom - 1.0).abs() < 5e-4 && far < 0.2 {
            self.view.zoom = self.target.zoom;
            if self.anchor.take().is_none() {
                self.view = self.target;
            }
            self.target = self.view;
        }
        self.view != before
    }

    /// Moves the view so that `canvas` appears at the window position `at`.
    fn hold(&mut self, canvas: [f64; 2], at: Point) {
        let now = self.to_canvas(at);
        self.view.x += canvas[0] - now[0];
        self.view.y += canvas[1] - now[1];
    }

    /// The canvas can be pushed around, but not lost.
    fn keep_in_reach(&mut self) {
        if let Some(frame) = self.frame {
            if frame.hold(&mut self.view) && self.fling == [0.0; 2] && self.anchor.is_none() {
                frame.hold(&mut self.target);
            }
            return;
        }
        self.view = self.near_middle(self.view);
        if self.fling == [0.0; 2] {
            self.target = self.near_middle(self.target);
        }
    }

    /// The closer the view is to showing everything, the closer to the middle it has to
    /// be. So zooming out always ends with everything in the middle of the window, and
    /// it gets there on the way.
    fn near_middle(&self, mut view: View) -> View {
        let away = LEEWAY * (1.0 - self.fit_round(self.extent * 2.0) / view.zoom);
        let reach = self.extent * away.clamp(0.0, 1.0);
        let distance = view.x.hypot(view.y);
        // Rounding must not look like a movement.
        if distance > reach * (1.0 + 1e-9) {
            view.x *= reach / distance;
            view.y *= reach / distance;
        }
        view
    }
}

impl Frame {
    /// Returns whether the view had to be moved.
    fn hold(&self, view: &mut View) -> bool {
        let before = *view;
        let keep = |value: f64, i: usize| {
            let half = self.size[i] / 2.0;
            value.clamp(self.center[i] - half, self.center[i] + half)
        };
        (view.x, view.y) = (keep(view.x, 0), keep(view.y, 1));
        *view != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> Camera {
        let mut camera = Camera::new([1000.0, 800.0]);
        camera.extent = 500.0;
        camera.show_all();
        camera.jump();
        camera
    }

    fn finish(camera: &mut Camera) {
        for _ in 0..2000 {
            if !camera.update(1.0 / 120.0) {
                return;
            }
        }
        panic!("never came to rest");
    }

    #[test]
    fn zooming_in_on_a_photo_moves_it_to_the_middle() {
        let mut camera = camera();
        let photo = [120.0, -90.0];
        let off = |camera: &Camera| {
            let at = camera.to_window(photo[0], photo[1]);
            (at[0] - 500.0).hypot(at[1] - 400.0)
        };
        let mut before = off(&camera);
        assert!(before > 100.0);
        let at = camera.to_window(photo[0], photo[1]);
        while {
            // The mouse stays where it was, over the photo.
            camera.zoom_on(at, photo, [0.8, 0.6], 1.25)
        } {
            finish(&mut camera);
            assert!(off(&camera) <= before + 0.01);
            before = off(&camera);
        }
        assert!(before < 1.0, "{before}");
        // It fills the window, and only then something else is zoomed around.
        assert!(camera.view.zoom * 0.8 >= 0.89 * 1000.0);
    }

    /// Two quick turns of the wheel lead to where two slow ones do, and that is
    /// halfway between the photo in the middle and the mouse where it was.
    #[test]
    fn a_small_photo_and_the_mouse_count_the_same() {
        let (photo, size) = ([120.0, -90.0], [200.0, 150.0]);
        let at = camera().to_window(photo[0] + 25.0, photo[1] - 15.0);
        let zoom = |frames: usize| {
            let mut camera = camera();
            for _ in 0..2 {
                assert!(camera.zoom_on(at, photo, size, 1.25));
                (0..frames).for_each(|_| {
                    camera.update(1.0 / 120.0);
                });
            }
            finish(&mut camera);
            camera
        };
        let (quick, slow) = (zoom(1), zoom(2000));
        let [a, b] = [&quick, &slow].map(|camera| camera.to_window(photo[0], photo[1]));
        assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 0.5, "{a:?} and {b:?}");

        let mut once = camera();
        let before = once.to_window(photo[0], photo[1]);
        assert!(once.zoom_on(at, photo, size, 1.25));
        finish(&mut once);
        let after = once.to_window(photo[0], photo[1]);
        for (i, middle) in [500.0, 400.0].into_iter().enumerate() {
            let mouse = at[i] + (before[i] - at[i]) * 1.25;
            let centered = middle + (before[i] - middle) / 1.25f32.powi(2);
            assert!(
                (after[i] - (mouse + centered) / 2.0).abs() < 0.5,
                "{after:?}"
            );
        }
    }

    /// With the mouse between photos, the closest one comes below it, without a jump.
    #[test]
    fn a_photo_beside_the_mouse_comes_to_it() {
        let (photo, size) = ([12.0, -9.0], [0.8, 0.6]);
        for (x, y) in [(150.0, 40.0), (-300.0, 200.0), (0.0, -60.0)] {
            let mut camera = camera();
            camera.view = View {
                x: photo[0] - 4.0,
                y: photo[1] + 3.0,
                zoom: 20.0,
            };
            camera.target = camera.view;
            let place = camera.to_window(photo[0], photo[1]);
            let at = [place[0] + x, place[1] + y];
            let gap = |camera: &Camera| {
                let now = camera.to_window(photo[0], photo[1]);
                (now[0] - at[0]).hypot(now[1] - at[1])
            };
            let mut before = gap(&camera);
            let mut turns = 0;
            while camera.zoom_on(at, photo, size, 1.25) {
                finish(&mut camera);
                turns += 1;
                let now = gap(&camera);
                let half = 0.3 * camera.view.zoom as f32;
                assert!(now >= before * 0.6 || now < half * 2.0, "{before} to {now}");
                assert!(now <= before + 1.0 || now < half * 2.0, "{before} to {now}");
                if turns == 9 {
                    let [px, py] = camera.to_canvas(at);
                    let on = [px - photo[0], py - photo[1]];
                    assert!(on[0].abs() < 0.5 && on[1].abs() < 0.4, "{on:?}");
                }
                before = now;
            }
            let [px, py] = camera.to_window(photo[0], photo[1]);
            assert!((px - 500.0).hypot(py - 400.0) < 1.0, "{px} {py}");
        }
    }

    /// Wherever on a photo the mouse is, it is still there after every turn of the
    /// wheel, and all the way in between.
    #[test]
    fn a_photo_never_leaves_the_mouse_while_zooming_in() {
        let (photo, size) = ([120.0, -90.0], [0.8, 0.6]);
        for quick in [1, 3] {
            for (x, y) in [
                (0.0, 0.0),
                (0.38, 0.28),
                (-0.38, 0.28),
                (0.38, -0.28),
                (-0.3, 0.0),
            ] {
                let mut camera = camera();
                // The photo is as large as in a cloud, and far from the middle.
                camera.view = View {
                    x: photo[0] - 4.0,
                    y: photo[1] + 3.0,
                    zoom: 90.0,
                };
                camera.target = camera.view;
                let at = camera.to_window(photo[0] + x, photo[1] + y);
                let mut turns = 0;
                loop {
                    let more = (0..quick).all(|_| camera.zoom_on(at, photo, size, 1.25));
                    for _ in 0..200 {
                        camera.update(1.0 / 120.0);
                        let [px, py] = camera.to_canvas(at);
                        let on = [px - photo[0], py - photo[1]];
                        assert!(
                            on[0].abs() <= 0.4 && on[1].abs() <= 0.3,
                            "{on:?} from {x} {y} after {turns} turns"
                        );
                    }
                    if !more {
                        break;
                    }
                    turns += 1;
                    assert!(turns < 40);
                }
                let [px, py] = camera.to_window(photo[0], photo[1]);
                assert!((px - 500.0).hypot(py - 400.0) < 1.0, "{px} {py}");
            }
        }
    }

    #[test]
    fn zooming_keeps_the_point_under_the_cursor() {
        let mut camera = camera();
        let at = [700.0, 300.0];
        let before = camera.to_canvas(at);
        for _ in 0..12 {
            camera.zoom_to(at, 1.5);
            for _ in 0..3 {
                camera.update(1.0 / 60.0);
                let now = camera.to_window(before[0], before[1]);
                assert!((now[0] - at[0]).hypot(now[1] - at[1]) < 0.05, "{now:?}");
            }
        }
        finish(&mut camera);
        let now = camera.to_window(before[0], before[1]);
        assert!((now[0] - at[0]).hypot(now[1] - at[1]) < 0.5, "{now:?}");
        camera.zoom_now(at, 0.5);
        let now = camera.to_window(before[0], before[1]);
        assert!((now[0] - at[0]).hypot(now[1] - at[1]) < 0.5, "{now:?}");
    }

    /// However far off the view is, zooming out centers everything step by step.
    #[test]
    fn zooming_out_ends_in_the_middle() {
        type Out = fn(&mut Camera);
        let ways: [Out; 2] = [
            |c| c.zoom_to([900.0, 100.0], 0.9),
            |c| c.zoom_now([900.0, 100.0], 0.9),
        ];
        for out in ways {
            let mut camera = camera();
            let whole = camera.view.zoom;
            assert!(camera.sees_all());
            camera.fly_to(-300.0, 390.0, 60.0, 60.0);
            finish(&mut camera);
            assert!(!camera.sees_all());
            let mut before = camera.view;
            while camera.view.zoom > whole * 1.001 {
                out(&mut camera);
                finish(&mut camera);
                let now = camera.view;
                let off = |view: View| view.x.hypot(view.y);
                // No jump: a tenth of the window at most for a turn of the wheel.
                let moved = (off(before) - off(now)).abs() * now.zoom;
                assert!(moved < 100.0, "{moved} at {}", now.zoom / whole);
                before = now;
            }
            assert_eq!((camera.view.x, camera.view.y), (0.0, 0.0));
            assert!(camera.sees_all());
            // There is nothing to see elsewhere.
            camera.pan(300.0, 0.0);
            assert!(camera.sees_all());
        }
    }

    #[test]
    fn flying_arrives() {
        let mut camera = camera();
        camera.fly_to(120.0, -80.0, 0.8, 0.5);
        finish(&mut camera);
        assert_eq!((camera.view.x, camera.view.y), (120.0, -80.0));
        assert_eq!(camera.view.zoom, 1000.0 / 0.8 * 0.9);
        camera.show_all();
        finish(&mut camera);
        assert_eq!((camera.view.x, camera.view.y), (0.0, 0.0));
    }

    /// The view after some seconds, drawn at a given rate.
    fn after(seconds: f64, rate: f64, start: impl Fn(&mut Camera)) -> View {
        let mut camera = camera();
        start(&mut camera);
        for _ in 0..(seconds * rate).round() as u32 {
            camera.update(1.0 / rate);
        }
        camera.view
    }

    #[test]
    fn every_frame_rate_gives_the_same_movement() {
        type Start = fn(&mut Camera);
        let moves: [(&str, Start); 4] = [
            ("fling", |c| c.fling(900.0, -400.0)),
            ("flight", |c| c.fly_to(150.0, 90.0, 5.0, 4.0)),
            ("zoom", |c| c.zoom_to([700.0, 200.0], 6.0)),
            ("glide", |c| c.glide(300.0, 100.0)),
        ];
        for (name, start) in moves {
            // While moving, not only at the end.
            for seconds in [0.1, 0.2, 0.4] {
                let expected = after(seconds, 1000.0, start);
                for rate in [10.0, 30.0, 60.0, 144.0, 360.0] {
                    if (seconds * rate) % 1.0 > 1e-9 {
                        continue;
                    }
                    let view = after(seconds, rate, start);
                    let away = (view.x - expected.x).hypot(view.y - expected.y) * view.zoom;
                    let zoom = (view.zoom / expected.zoom - 1.0).abs();
                    assert!(
                        away < 1.0 && zoom < 0.002,
                        "{name} at {rate}/s after {seconds} s: {away} px, zoom {zoom}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_single_photo_never_leaves_the_window() {
        let mut camera = Camera::new([1000.0, 800.0]);
        let frame = Frame {
            center: [3.0, -2.0],
            size: [0.8, 0.6],
            pixels: 8000.0,
        };
        camera.frame = Some(frame);
        camera.fly_to(3.0, -2.0, 0.8, 0.6);
        camera.jump();
        camera.zoom_now([500.0, 400.0], 4.0);
        // Share of the window that the photo covers.
        let share = |camera: &Camera| {
            let [left, top] = camera.to_window(3.0 - 0.4, -2.0 - 0.3);
            let [right, bottom] = camera.to_window(3.0 + 0.4, -2.0 + 0.3);
            let width = right.min(1000.0) - left.max(0.0);
            let height = bottom.min(800.0) - top.max(0.0);
            width.max(0.0) * height.max(0.0) / 800_000.0
        };
        assert!((share(&camera) - 1.0).abs() < 1e-3);
        camera.pan(1e6, 0.0);
        assert!((share(&camera) - 0.5).abs() < 1e-3, "beside an edge");
        camera.pan(0.0, -1e6);
        assert!((share(&camera) - 0.25).abs() < 1e-3, "at a corner");
        // No other way out either.
        camera.fling(-1e6, 1e6);
        finish(&mut camera);
        assert!(share(&camera) > 0.249);
        (0..50).for_each(|_| camera.glide(500.0, 0.0));
        finish(&mut camera);
        assert!(share(&camera) > 0.249);
        // As close as eight window pixels for each of its own.
        camera.zoom_now([0.0, 0.0], 1e9);
        assert!((camera.view.zoom - 80_000.0).abs() < 1.0);
        assert!(share(&camera) > 0.249);
        camera.zoom_to([999.0, 0.0], 1e-9);
        finish(&mut camera);
        assert!(share(&camera) > 0.1, "smaller than the window, but there");

        // Double taps go to the pixels as they are, and back.
        camera.toggle_detail([500.0, 400.0]);
        finish(&mut camera);
        assert!((camera.view.zoom - 10_000.0).abs() < 20.0);
        camera.toggle_detail([500.0, 400.0]);
        finish(&mut camera);
        assert_eq!((camera.view.x, camera.view.y), (3.0, -2.0));
    }

    #[test]
    fn knows_where_it_is_heading() {
        let mut camera = camera();
        assert_eq!(camera.movement(), Movement::Rest);
        let at = [700.0, 300.0];
        let point = camera.to_canvas(at);
        camera.zoom_to(at, 3.0);
        camera.update(1.0 / 60.0);
        assert_eq!(camera.movement(), Movement::ZoomingIn);
        assert_eq!(camera.zoom_point(), point);
        let goal = camera.goal();
        finish(&mut camera);
        assert_eq!(camera.movement(), Movement::Rest);
        assert!((goal.view.zoom - camera.view.zoom).abs() < 1e-9);
        assert!((goal.view.x - camera.view.x).abs() * camera.view.zoom < 1.0);
        assert!((goal.view.y - camera.view.y).abs() * camera.view.zoom < 1.0);

        camera.zoom_to(at, 0.5);
        camera.update(1.0 / 60.0);
        assert_eq!(camera.movement(), Movement::ZoomingOut);
        finish(&mut camera);
        // Seeing everything, there would be nowhere to go.
        camera.fly_to(point[0] + 100.0, point[1], 300.0, 300.0);
        camera.jump();
        camera.fly_to(point[0] - 100.0, point[1], 300.0, 300.0);
        assert_eq!(camera.movement(), Movement::Flying);
        finish(&mut camera);
        camera.glide(300.0, 0.0);
        assert_eq!(camera.movement(), Movement::Panning);
        finish(&mut camera);
        camera.fling(2000.0, 0.0);
        assert_eq!(camera.movement(), Movement::Panning);
        finish(&mut camera);
        // A pinch arrives at once, but goes on for a moment.
        camera.zoom_now(at, 1.1);
        camera.update(1.0 / 60.0);
        assert_eq!(camera.movement(), Movement::ZoomingIn);
        camera.update(0.3);
        assert_eq!(camera.movement(), Movement::Rest);
        camera.zoom_now(at, 0.9);
        assert_eq!(camera.movement(), Movement::ZoomingOut);
    }

    #[test]
    fn stays_within_limits() {
        let mut camera = camera();
        camera.pan(1e9, 0.0);
        assert!(camera.view.x.hypot(camera.view.y) <= 500.001);
        camera.zoom_now([0.0, 0.0], 1e-9);
        assert!(camera.view.zoom > 0.1);
        camera.zoom_now([0.0, 0.0], 1e12);
        assert!(camera.view.zoom <= 4000.0);
        camera.fling(5000.0, 100.0);
        finish(&mut camera);
    }

    #[test]
    fn foresees_how_far_the_user_zooms() {
        let mut camera = Camera::new([800.0, 600.0]);
        camera.extent = 1e4;
        camera.jump();
        camera.fly_to(0.0, 0.0, 100.0, 100.0);
        for _ in 0..200 {
            camera.update(0.01);
        }
        assert_eq!(camera.foreseen(), 1.0, "a flight ends where it ends");
        let turns = |camera: &mut Camera, factor: f32| {
            for i in 0..40 {
                if i % 10 == 0 {
                    camera.zoom_to([400.0, 300.0], factor);
                }
                camera.update(0.01);
            }
            camera.foreseen()
        };
        let slowly = turns(&mut camera.clone(), 1.05);
        let quickly = turns(&mut camera, 1.2);
        assert!(slowly > 1.05 && slowly < quickly && quickly <= 4.0);
        assert_eq!(turns(&mut camera.clone(), 0.8), 1.0);
        for _ in 0..300 {
            camera.update(0.01);
        }
        assert!(camera.foreseen() < 1.01, "it is over");
    }

    #[test]
    fn a_turned_view_does_the_same_as_an_upright_one() {
        let at = [600.0, 350.0];
        for turn in [0.0, 0.7, FRAC_PI_2, -2.5, PI] {
            let mut camera = camera();
            camera.zoom_now([500.0, 400.0], 20.0);
            let place = camera.to_canvas(at);
            camera.turn_by(turn, at);
            let same = |camera: &Camera, at: Point| {
                let now = camera.to_window(place[0], place[1]);
                assert!(
                    (now[0] - at[0]).hypot(now[1] - at[1]) < 0.5,
                    "{now:?} {at:?}"
                );
            };
            // Turned around, zoomed around and dragged: it stays below the finger.
            same(&camera, at);
            camera.zoom_now(at, 1.3);
            same(&camera, at);
            camera.pan(30.0, -20.0);
            same(&camera, [630.0, 330.0]);
            camera.zoom_to([630.0, 330.0], 1.5);
            finish(&mut camera);
            same(&camera, [630.0, 330.0]);
            // All corners of the window are in what is looked through for photos.
            let [low, high] = camera.around([0.0; 2]);
            for corner in [[0.0, 0.0], [1000.0, 0.0], [1000.0, 800.0], [0.0, 800.0]] {
                let [x, y] = camera.to_canvas(corner);
                assert!(x >= low[0] && x <= high[0] && y >= low[1] && y <= high[1]);
            }
            // Zooming in on a photo leads it to the middle.
            while camera.zoom_on([630.0, 330.0], place, [0.8, 0.6], 1.25) {
                finish(&mut camera);
            }
            same(&camera, [500.0, 400.0]);
            // And all of it is in the window, however it is turned.
            camera.fly_to(place[0], place[1], 0.8, 0.6);
            finish(&mut camera);
            for (x, y) in [(0.4, 0.3), (-0.4, 0.3), (0.4, -0.3), (-0.4, -0.3)] {
                let [x, y] = camera.to_window(place[0] + x, place[1] + y);
                assert!((0.0..1000.0).contains(&x) && (0.0..800.0).contains(&y));
            }
            camera.show_all();
            finish(&mut camera);
            assert!(camera.sees_all());
        }
    }

    #[test]
    fn a_view_let_go_near_a_quarter_goes_there() {
        for (turn, expected) in [(0.05, 0.0), (-1.5, -FRAC_PI_2), (0.7, 0.7), (3.1, -PI)] {
            let mut camera = camera();
            camera.turn_by(turn, [500.0, 400.0]);
            camera.end_turn();
            finish(&mut camera);
            assert!((camera.turn() - expected).abs() < 1e-9, "{}", camera.turn());
            camera.turn_upright();
            finish(&mut camera);
            assert_eq!(camera.turn(), 0.0);
        }
    }
}
