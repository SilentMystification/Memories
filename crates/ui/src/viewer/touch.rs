//! What taps, drags and menus do.

use super::*;

impl Viewer {
    pub(super) fn gesture(&mut self, shared: &mut Shared, gesture: Gesture, now: f64) {
        if self.show.is_some() {
            return self.show_gesture(gesture);
        }
        if self.sorter().is_some() {
            let asked = self.is_picking();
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
                Gesture::Twist(..) => {}
            }
            return;
        }
        // Beside the ways to choose, a tap only closes them.
        let tapped = matches!(gesture, Gesture::Tap(_) | Gesture::DoubleTap(_));
        if gesture != Gesture::Touch && std::mem::take(&mut self.ways_open) && tapped {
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
            Gesture::Twist(at, by) => self.twist(at, by as f64),
            Gesture::Tap(at) => {
                if self.close_arrival() || self.close_picker() || self.close_menu() {
                    // Tapping beside the menu only closes it.
                } else if self.panel.is_open() || self.help.is_open() {
                    self.close_panels();
                } else if self.lets_go(at) && self.photo_under(at).is_none() {
                    // Beside all of them: only that, the view stays.
                } else if self.screen.is_ready()
                    && !self.screen.is_live()
                    && self.photo_under(at) == self.screen.index()
                {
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
                    let whole = absent || self.scrolls();
                    if whole || self.focused == Some(index) && self.is_enlarged(index, max) {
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

    /// Two fingers turn the view, once it is clear that they do not only pinch. Only what is seen
    /// turns: nothing about a photo changes.
    fn twist(&mut self, at: Point, by: f64) {
        /// In radians. Fingers that pinch turn by up to 20 degrees on the way.
        const CLEAR: f64 = 0.45;
        if self.is_covered() || self.scrolls() {
            return;
        }
        if self.turns {
            return self.turn_view(at, by);
        }
        self.twisted += by;
        if self.twisted.abs() > CLEAR {
            self.begin_turn();
        }
    }

    /// The middle button was pressed. On a button or a list it does nothing.
    pub(super) fn grab(&mut self, at: Point, now: f64) {
        let busy = self.gestures.is_active() || self.ui_pointer.is_some();
        if busy || self.turning.is_some() || self.interaction.covers(at) {
            return;
        }
        self.close_menu();
        self.grabbed = Some(vec![(now, at)]);
        self.move_view(Gesture::Touch);
    }

    /// The mouse moved while the middle button is held.
    pub(super) fn drag_view(&mut self, at: Point, now: f64) {
        let Some(trail) = &mut self.grabbed else {
            return;
        };
        let from = trail.last().map_or(at, |(_, last)| *last);
        follow(trail, at, now);
        self.move_view(Gesture::Pan(at[0] - from[0], at[1] - from[1]));
    }

    /// Moves whatever is shown, and never chooses, draws or tilts anything.
    pub(super) fn move_view(&mut self, gesture: Gesture) {
        if self.show.is_some() {
            return;
        }
        if self.sorter().is_some() {
            // A flick would sort the photo.
            if !matches!(gesture, Gesture::Fling(..)) {
                self.sort_gesture(gesture);
            }
            return;
        }
        if let Some(atlas) = self.map() {
            match gesture {
                Gesture::Pan(dx, dy) => atlas.pan(dx, dy),
                Gesture::Fling(vx, vy) => atlas.fling(vx, vy),
                _ => atlas.hold(),
            }
            return;
        }
        self.first_tap = None;
        self.zooming_on = None;
        match gesture {
            Gesture::Pan(dx, dy) => self.camera.pan(dx, dy),
            Gesture::Fling(vx, vy) => self.camera.fling(vx, vy),
            _ => self.camera.settle(),
        }
    }

    /// With the key for it held, the mouse turns the view around the middle of the window.
    /// Returns whether it does.
    pub(super) fn begin_turning(&mut self, id: u64, at: Point) -> bool {
        if !self.turn_key || self.is_covered() || self.scrolls() || self.sorter().is_some() {
            return false;
        }
        self.close_menu();
        self.turning = Some((id, at));
        self.begin_turn();
        true
    }

    pub(super) fn turn_with(&mut self, at: Point) {
        /// Close to the middle, a little movement would be a large turn. In logical pixels.
        const CLOSE: f32 = 16.0;
        let Some((_, last)) = self.turning.as_mut() else {
            return;
        };
        let from = std::mem::replace(last, at);
        let [x, y] = self.size.map(|side| side / 2.0);
        let away = |p: Point| (p[0] - x).hypot(p[1] - y);
        if away(from).min(away(at)) < CLOSE * self.scale {
            return;
        }
        let direction = |p: Point| (p[1] - y).atan2(p[0] - x) as f64;
        let (pi, whole) = (std::f64::consts::PI, std::f64::consts::TAU);
        // The short way around.
        let by = (direction(at) - direction(from) + pi).rem_euclid(whole) - pi;
        self.turn_view([x, y], by);
    }

    fn begin_turn(&mut self) {
        self.turns = true;
        self.camera.settle();
        self.refits = self.seen_whole();
    }

    /// The open photo, if it fills the window but no more than that.
    fn seen_whole(&self) -> Option<usize> {
        let single = || self.is_single().then_some(0);
        let index = self.focused.or_else(single)?;
        let [w, h] = self.size_of(index);
        let share = self.camera.view.zoom / self.camera.fit_now(w, h);
        (0.85..1.15).contains(&share).then_some(index)
    }

    fn turn_view(&mut self, at: Point, by: f64) {
        // One that is seen whole stays in the middle.
        let at = match self.refits {
            Some(_) => self.size.map(|side| side / 2.0),
            None => at,
        };
        self.while_fitting(|camera| camera.turn_by(by, at));
    }

    /// A photo that is seen whole stays so while the view turns.
    pub(super) fn while_fitting<T>(&mut self, turn: impl FnOnce(&mut Camera) -> T) -> T {
        let known = |index: &usize| *index < self.scene.base.len() && !self.camera.is_flying();
        self.refits = self.refits.filter(known);
        let size = self.refits.map(|index| self.size_of(index));
        let fit = |camera: &Camera| size.map_or(1.0, |[w, h]| camera.fit_now(w, h));
        let before = fit(&self.camera);
        let out = turn(&mut self.camera);
        self.camera.grow(fit(&self.camera) / before);
        out
    }

    /// The fingers or the mouse are gone.
    pub(super) fn end_turn(&mut self) {
        (self.twisted, self.turning) = (0.0, None);
        if std::mem::take(&mut self.turns) {
            self.camera.end_turn();
        }
    }

    pub(super) fn turn_upright(&mut self) {
        self.refits = self.seen_whole();
        self.camera.turn_upright();
    }

    /// The angle at which a photo is seen.
    pub(super) fn angle_of(&self, index: usize) -> f32 {
        (self.motion.angle(&self.scene, index) + self.camera.turn()) as f32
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
        self.hold_grid();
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
        if self.scene.layout.is_grid() {
            return;
        }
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
        // The one that its window is for is meant also beside it.
        let photo = photo_at(&self.scene, &self.motion, canvas);
        let photo = photo.or(self.is_single().then_some(0));
        let photo = photo.or(self.focused.filter(|_| self.strip));
        // All chosen photos together, unless this is about another one.
        let known = photo.is_none_or(|i| self.choosing.contains(self.scene.photo_id(i)));
        if let Some(index) = self.first_chosen().filter(|_| known) {
            return self.open_menu_for_chosen(at, photo.unwrap_or(index));
        }
        // A group of everything would only repeat this window.
        let group = group_at(&self.scene, &self.motion, canvas).filter(|index| *index > 0);
        let (offers, last) = (self.offers(), &self.last_groups);
        self.menu = Menu::new(at, &self.scene, photo, group, 0, offers, last);
        self.interaction.focus = None;
    }

    pub(super) fn open_menu_for_chosen(&mut self, at: Point, index: usize) {
        let many = self.choosing.len();
        let (offers, last) = (self.offers(), &self.last_groups);
        self.menu = Menu::new(at, &self.scene, Some(index), None, many, offers, last);
        self.interaction.focus = None;
    }

    /// Counts a search that the user has made and that has found something: once when the
    /// search is closed, however often it is opened and closed again without a change.
    pub(super) fn count_search(&mut self, shared: &Shared) {
        let closed = self.picker.as_ref().filter(|own| own.is_search());
        if let Some(picker) = closed.filter(|own| !own.is_open()) {
            self.made = Some(picker.text.clone());
        }
        let now = self.scene.search.trim();
        if now.is_empty() {
            // The next one is a new one, also with the same words.
            self.counted = None;
        }
        // What is found may still be that of the text before.
        let made = self.made.take_if(|made| made.trim() == now);
        let Some(text) = made.filter(|_| !now.is_empty() && !self.scene.base.is_empty()) else {
            return;
        };
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        let words = Some(words.join(" "));
        if self.counted == words {
            return;
        }
        self.counted = words;
        shared.engine.searched(&text);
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
        found | std::mem::take(&mut self.ways_open)
    }
}
