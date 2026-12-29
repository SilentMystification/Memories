//! What taps, drags and menus do.

use super::*;

impl Viewer {
    pub(super) fn gesture(&mut self, shared: &mut Shared, gesture: Gesture, now: f64) {
        if self.sorter().is_some() {
            let asked = self.wants_text();
            if asked && matches!(gesture, Gesture::Tap(_)) {
                self.close_picker();
            } else if let Some(act) = self.sort_gesture(gesture).filter(|_| !asked) {
                self.sort_act(shared, act);
            }
            return;
        }
        if let Some(atlas) = self.map() {
            match gesture {
                Gesture::Touch => atlas.hold(),
                Gesture::Pan(dx, dy) => atlas.pan(dx, dy),
                Gesture::Fling(vx, vy) => atlas.fling(vx, vy),
                Gesture::Zoom(at, factor) => atlas.zoom_now(at, factor),
                Gesture::Tap(at) | Gesture::LongPress(at) => atlas.tap(at),
                Gesture::DoubleTap(at) => atlas.double_tap(at),
                Gesture::Twist(_) => {}
            }
            return;
        }
        // Shift and Control choose at any time, as in other programs.
        let held = self.held != [false; 2] && !self.touch && !self.is_single();
        if self.choosing.active || held || self.choosing.line.is_some() {
            match gesture {
                Gesture::Touch if self.drawing_way().is_some() => {
                    self.choosing.line = Some(vec![self.cursor]);
                    self.choosing.painted = 0;
                }
                Gesture::Pan(..) if self.choosing.line.is_some() => return self.draw_on(),
                // Two fingers move the view.
                Gesture::Zoom(..) => self.choosing.line = None,
                Gesture::Fling(..) if self.choosing.line.is_some() => return,
                Gesture::Tap(at)
                    if self.menu.is_none() && !self.panel.is_open() && !self.help.is_open() =>
                {
                    return self.choose_at(at);
                }
                Gesture::DoubleTap(_) => return,
                _ => {}
            }
        }
        if gesture != Gesture::Touch {
            self.first_tap = None;
        }
        self.zooming_on = None;
        match gesture {
            Gesture::Touch => {
                self.camera.settle();
                // One finger tilts a picture in 3D, and two move it like any other.
                let on_it = self.gestures.count() == 1
                    && self.eyes.is_deep()
                    && self.photo_under(self.cursor) == self.eyes.subject.map(|(i, _)| i);
                if on_it {
                    self.eyes.hold();
                } else {
                    self.eyes.release();
                }
            }
            Gesture::Pan(..) | Gesture::Zoom(..) if self.close_menu() => {}
            Gesture::Pan(dx, _) if self.eyes.is_held() => {
                let index = self.eyes.subject.map_or(0, |(index, _)| index);
                let width = self.scene.base[index].width * self.camera.view.zoom as f32;
                // Of the part that can be seen.
                self.eyes.drag(dx / width.min(self.size[0]).max(1.0));
            }
            Gesture::Fling(..) if self.eyes.is_held() => {}
            // Fingers that spread also move their middle. The photo stays where it has just
            // come to rest.
            Gesture::Pan(..) if self.stops.holds(now) => {}
            Gesture::Pan(dx, dy) => self.camera.pan(dx, dy),
            Gesture::Fling(vx, vy) => self.camera.fling(vx, vy),
            Gesture::Zoom(at, factor) => self.pinch(at, factor, now),
            Gesture::Twist(by) => self.twist(by as f64),
            Gesture::Tap(at) => {
                if self.close_arrival() || self.close_picker() || self.close_menu() {
                    // Tapping beside the menu only closes it.
                } else if self.panel.is_open() || self.help.is_open() {
                    self.close_panels();
                } else if self.lets_go(at) && self.photo_under(at).is_none() {
                    // Beside all of them: only that, the view stays.
                } else if self.screen.is_ready() && self.photo_under(at) == self.screen.index() {
                    self.screen.toggle();
                } else if !self.select(at) {
                    // This flies somewhere, so it waits until it is certain that no
                    // second tap follows.
                    self.first_tap = Some((now + DOUBLE_TAP, at));
                }
            }
            Gesture::DoubleTap(at) => {
                if self.is_single() {
                    self.camera.toggle_detail(at);
                } else if let Some(index) = self.photo_under(at) {
                    let max = shared.preferences.settings.max_thumb.px() as f64;
                    // There is nothing sharper to wait for, so it fills the window at once.
                    let absent = self.scene.is_absent(index);
                    if absent || self.focused == Some(index) && self.is_enlarged(index, max) {
                        self.open_photo(Some(index));
                    } else {
                        self.enlarge(index, max);
                    }
                }
            }
            Gesture::LongPress(_) if self.close_arrival() || self.close_picker() => {}
            Gesture::LongPress(at) => self.open_menu(at),
        }
    }

    /// Two fingers turn the open photo, once it is clear that they do not only pinch.
    fn twist(&mut self, by: f64) {
        /// In radians.
        const CLEAR: f64 = 0.26;
        if self.motion.is_twisting() {
            return self.motion.twist_by(by);
        }
        self.twisted += by;
        // Videos cannot be turned.
        let open = self.focused.filter(|index| !self.scene.is_video(*index));
        if let Some(index) = open.filter(|_| self.twisted.abs() > CLEAR) {
            self.motion.begin_twist(index);
        }
    }

    /// With the key for it held, the mouse turns the open photo around its middle. Returns whether
    /// it does.
    pub(super) fn begin_turning(&mut self, id: u64, at: Point) -> bool {
        let covered = self.sorter().is_some() || self.map().is_some() || self.editor.is_some();
        let open = self.focused.filter(|_| self.turn_key && !covered);
        let Some(index) = open.filter(|index| !self.scene.is_video(*index)) else {
            return false;
        };
        self.close_menu();
        self.camera.settle();
        if self.motion.begin_twist(index) {
            self.turning = Some((id, at));
        }
        true
    }

    pub(super) fn turn_with(&mut self, at: Point) {
        /// Close to the middle, a little movement would be a large turn. In logical pixels.
        const CLOSE: f32 = 16.0;
        let index = self.motion.twisted().map(|(index, _)| index);
        let (Some((_, last)), Some(index)) = (self.turning.as_mut(), index) else {
            return;
        };
        let from = std::mem::replace(last, at);
        let [x, y] = self.photo_position(index);
        let away = |p: Point| (p[0] - x).hypot(p[1] - y);
        if away(from).min(away(at)) < CLOSE * self.scale {
            return;
        }
        let direction = |p: Point| (p[1] - y).atan2(p[0] - x) as f64;
        let (pi, whole) = (std::f64::consts::PI, std::f64::consts::TAU);
        // The short way around.
        let by = (direction(at) - direction(from) + pi).rem_euclid(whole) - pi;
        self.motion.twist_by(by);
    }

    /// The fingers are lifted: a photo that was turned far enough stays so. It can be undone,
    /// and its file is not touched, as with the keys.
    pub(super) fn end_twist(&mut self, shared: &mut Shared) {
        self.twisted = 0.0;
        let Some((index, quarters)) = self.motion.end_twist() else {
            return;
        };
        // Only this one, also if others are chosen.
        let photo = self.scene.photo_id(index);
        for _ in 0..quarters.abs() {
            let change = Deed::Edit(EditChange::Turn(quarters > 0));
            self.do_to_all(shared, vec![photo], change);
        }
    }

    /// How much larger a photo of this size is drawn when it is turned, so that it still fits
    /// the window. The closer one looks at a part of it, the less.
    pub(super) fn fits_turned(&self, [w, h]: [f64; 2], angle: f64) -> f64 {
        let (sin, cos) = (angle.sin().abs(), angle.cos().abs());
        let fit = self.camera.fit(w, h);
        let turned = self.camera.fit(w * cos + h * sin, w * sin + h * cos);
        let whole = 1.0 - ((self.camera.view.zoom / fit - 1.0) / 0.5).clamp(0.0, 1.0);
        1.0 + (turned / fit - 1.0) * whole
    }

    pub(super) fn size_twist(&mut self) {
        if let Some((index, angle)) = self.motion.twisted() {
            let size = self.fits_turned(self.size_of(index), angle);
            self.motion.size_twist(size);
        }
    }

    /// A new scene has a photo turned that the fingers have turned already. It has to look as
    /// before, also in its size. `was` is where it was and the size that it had, and `quarters`
    /// from 0 to 3.
    pub(super) fn take_over_twist(&mut self, (at, was): ([f64; 2], [f64; 2]), quarters: u8) {
        let Some((index, _)) = self.motion.twisted().filter(|_| quarters > 0) else {
            return;
        };
        if self.motion.is_twisting() {
            return;
        }
        let quarters = if quarters == 3 { -1 } else { quarters as i32 };
        let factor = self.fits_turned(was, quarters as f64 * std::f64::consts::FRAC_PI_2);
        let seen_whole = self.camera.view.zoom <= self.camera.fit(was[0], was[1]) * 1.1;
        let center = self.motion.photo(&self.scene, index);
        // It can have another place now.
        self.camera.go_along([center[0] - at[0], center[1] - at[1]]);
        self.camera.swap_size(center, factor);
        self.motion.hand_over(quarters);
        self.size_twist();
        if seen_whole && self.focused == Some(index) {
            let [w, h] = self.size_of(index);
            self.camera.fly_to(center[0], center[1], w, h);
        }
    }

    /// A window for one photo, which can be moved and enlarged freely.
    pub(super) fn is_single(&self) -> bool {
        !self.is_main() && self.scene.base.len() == 1
    }

    /// The photo that keys act on.
    pub(super) fn subject(&self) -> Option<usize> {
        self.focused.or(self.selected)
    }

    /// The photo at a place in the window, if it is large enough to aim at.
    pub(super) fn photo_under(&self, at: Point) -> Option<usize> {
        if self.camera.view.zoom * 0.83 < 4.0 * self.scale as f64 {
            return None;
        }
        photo_at(&self.scene, &self.motion, self.camera.to_canvas(at))
    }

    /// Tells behind photos whose files are missing that they are. The photos themselves let it
    /// through, see [`crate::photos::absent`]. It is like written on the photo: it moves, grows
    /// and turns with it.
    pub(super) fn draw_absent(&mut self, shared: &mut Shared) {
        /// Letters are this part of the photo's width, or of its height if that is small.
        const LETTERS: [f32; 2] = [1.0 / 15.0, 1.0 / 6.0];
        /// Lines are broken in this size, so that they stay the same in every other one.
        const BROKEN_AT: f32 = 32.0;
        let zoom = self.camera.view.zoom as f32;
        if zoom < 60.0 || !self.scene.snapshot.folders.iter().any(|f| f.offline) {
            return;
        }
        let theme = shared.theme();
        let max = shared.preferences.settings.max_thumb;
        let in_view = visible_photos(&self.scene, &self.motion, &self.camera, self.size, 0.0);
        for index in in_view {
            if !self.scene.is_absent(index) {
                continue;
            }
            let PhotoQuad {
                center,
                size,
                angle,
                ..
            } = self.whole_photo(index);
            // Some around the window are looked at too, and writing on each of them is slow.
            let reach = size[0].hypot(size[1]) / 2.0;
            let beyond = |i: usize| center[i] + reach < 0.0 || center[i] - reach > self.size[i];
            if beyond(0) || beyond(1) {
                continue;
            }
            let opened = match self.focused == Some(index) || self.is_single() {
                true => self.opened,
                false => 0.0,
            };
            let pixels = self.scene.photo_size(index);
            let strength = absent(size, pixels, max, self.size) * (1.0 - opened);
            if strength < 0.02 {
                continue;
            }
            self.shapes.effect(Effect {
                origin: center,
                turn: angle,
                ..Effect::NONE
            });
            // The same on any background. The photo covers its edge.
            let short = size[0].min(size[1]);
            let [w, h] = size.map(|side| side - 0.01 * short);
            let back = Rect::new(center[0] - w / 2.0, center[1] - h / 2.0, w, h);
            let color = alpha(theme.surface, strength);
            self.shapes.rounded(back, short * 0.02, color);
            let what = match self.scene.is_video(index) {
                true => "The original video is missing",
                false => "The original image is missing",
            };
            let height = (size[0] * LETTERS[0]).min(size[1] * LETTERS[1]);
            let room = size[0] * 0.86 / height * BROKEN_AT;
            let lines = shared.text.wrapped(what, BROKEN_AT, room, 3);
            // Letters are made in few sizes, and the rest is scaled, or they would jump
            // while the photo grows.
            let made = [16.0, 24.0, 36.0, 54.0, 80.0];
            let made = made
                .into_iter()
                .find(|made| *made >= height)
                .unwrap_or(80.0);
            self.shapes.effect(Effect {
                origin: center,
                scale: height / made,
                opacity: 1.0,
                turn: angle,
            });
            let step = made * 1.3;
            let mut y = center[1] - step * (lines.len() - 1) as f32 / 2.0;
            for line in lines {
                let width = shared.text.width(&line, made);
                let at = [center[0] - width / 2.0, y];
                let (ink, style) = (alpha(theme.ink, strength), Style::Regular);
                let shapes = &mut self.shapes;
                shared
                    .text
                    .draw_styled(shapes, &line, at, made, ink, style, true);
                y += step;
            }
        }
        self.shapes.effect(Effect::NONE);
    }

    /// Selects a photo and shows it as large as its largest thumbnail.
    pub(super) fn enlarge(&mut self, index: usize, pixels: f64) {
        self.motion.shake(index, OPENED);
        self.focused = Some(index);
        self.selected = Some(index);
        let photo = &self.scene.base[index];
        let size = [photo.width as f64, photo.height as f64];
        let [x, y] = self.motion.photo(&self.scene, index);
        self.camera.fly_to_size(x, y, size, pixels);
        self.opened_zoom = self.camera.target().zoom;
    }

    /// Whether a photo is as large as [`Viewer::enlarge`] makes it, but does not fill the
    /// window yet.
    pub(super) fn is_enlarged(&self, index: usize, pixels: f64) -> bool {
        let photo = &self.scene.base[index];
        let [width, height] = [photo.width as f64, photo.height as f64];
        let mut whole = self.camera.clone();
        whole.fly_to(0.0, 0.0, width, height);
        let zoom = self.camera.target().zoom;
        let size = zoom * width.max(height);
        size >= pixels * 0.9 && zoom < whole.target().zoom * 0.99
    }

    /// Selects a photo without moving anything. Returns false where a tap does
    /// something else, which has to wait because a second one may follow.
    pub(super) fn select(&mut self, at: Point) -> bool {
        let photo = self.photo_under(at);
        if self.is_single() || photo.is_none() || photo == self.focused {
            return false;
        }
        self.focused = None;
        self.selected = photo;
        if let Some(index) = photo {
            self.motion.shake(index, CLICKED);
        }
        true
    }

    /// Goes back out from an open photo, or to the group that was tapped.
    pub(super) fn tap(&mut self, at: Point) {
        // There is nowhere else to go.
        if self.is_single() {
            return;
        }
        if self.focused.is_some() && self.photo_under(at) == self.focused {
            return self.go_out();
        }
        (self.focused, self.selected) = (None, None);
        // The innermost group that is not already as large as the window.
        let mut group = group_at(&self.scene, &self.motion, self.camera.to_canvas(at));
        while let Some(index) = group {
            let parent = self.scene.layout.groups[index as usize].parent;
            let radius = self.scene.layout.groups[index as usize].radius;
            let visible = radius * self.camera.view.zoom > 24.0 * self.scale as f64;
            // Too small to aim at: take the group around it.
            if visible || self.scene.layout.groups.get(parent as usize).is_none() {
                break;
            }
            group = Some(parent);
        }
        if let Some(index) = group {
            self.show_group(index);
        }
    }

    /// For the photo and the innermost group at a place in the window.
    pub(super) fn offers(&self) -> [bool; 3] {
        [self.windows, self.has_copied, self.of_burst]
    }

    pub(super) fn open_menu(&mut self, at: Point) {
        self.camera.settle();
        let canvas = self.camera.to_canvas(at);
        let photo = photo_at(&self.scene, &self.motion, canvas);
        // All chosen photos together, unless this is about another one.
        let known = photo.is_none_or(|i| self.choosing.contains(self.scene.photo_id(i)));
        if let Some(index) = self.first_chosen().filter(|_| known) {
            return self.open_menu_for_chosen(at, photo.unwrap_or(index));
        }
        // A group of everything would only repeat this window.
        let group = group_at(&self.scene, &self.motion, canvas).filter(|index| *index > 0);
        self.menu = Menu::new(at, &self.scene, photo, group, 0, self.offers());
        self.interaction.focus = None;
    }

    pub(super) fn open_menu_for_chosen(&mut self, at: Point, index: usize) {
        let many = self.choosing.len();
        self.menu = Menu::new(at, &self.scene, Some(index), None, many, self.offers());
        self.interaction.focus = None;
    }

    pub(super) fn count_search(&mut self, shared: &Shared, text: &str) {
        shared.engine.searched(text);
        // Those that are known are old now. The new ones are asked for after it.
        self.examples = Default::default();
        self.wants_examples = true;
    }

    /// For tests: whether a control or a panel is at this place, so that a click does not
    /// reach the photos.
    #[doc(hidden)]
    pub fn is_over_interface(&self, at: Point) -> bool {
        self.interaction.covers(at)
    }

    /// Returns whether a menu was open.
    pub(super) fn close_menu(&mut self) -> bool {
        let open = self.menu.as_mut().filter(|menu| menu.is_open());
        let found = open.is_some();
        if let Some(menu) = open {
            menu.close();
        }
        found
    }
}
