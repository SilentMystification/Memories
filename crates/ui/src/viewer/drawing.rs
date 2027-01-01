//! Draws the photos and what is on them.

use super::*;

impl Viewer {
    /// How much may be seen of what is going on, and of the filter: less as a photo comes to fill the window, and
    /// nothing closer than that.
    pub(super) fn sight_beside_photo(&self) -> Option<f32> {
        let photo = self.focused.or_else(|| self.looked_at());
        // Without one in the middle, as between photos that are very close, a usual one counts.
        let [w, h] = photo.map_or([0.83; 2], |index| self.size_of(index));
        workers::sight((self.camera.view.zoom / self.camera.fit(w, h)) as f32)
    }

    /// What the buttons take at the left of the window. See [`column`].
    pub(super) fn column(&self, shared: &Shared) -> f32 {
        let s = self.scale;
        let [left, top, right, below] = self.insets;
        let bottom = below + ease(self.tabs.shown) * TAB_BAR * s + self.timeline.height(s);
        let [w, h] = self.size;
        let inside = Rect::new(left, top, w - left - right, h - top - bottom);
        // One photo in a window of its own has hardly any buttons, and gets the room.
        let empty = shared.is_ready() && shared.folders().is_empty();
        match empty || !self.is_main() && self.scene.base.len() < 2 {
            true => 0.0,
            false => column(self.size, inside, s),
        }
    }

    /// How much can be seen of the filter, for tests.
    pub fn sight_of_filter(&self) -> f32 {
        self.veil.clear()
    }

    /// How much can be seen of the text about a photo: all of it around the size of a
    /// thumbnail, and less both closer and farther away.
    pub fn sight_of_photo_text(&self) -> f32 {
        self.photo_veil.clear() * self.badges_shown()
    }

    /// The photo in the middle, if it is as large as an open one, however the user got there.
    pub(super) fn fills(&self) -> Option<usize> {
        let index = self.looked_at()?;
        let [w, h] = self.size_of(index);
        (self.camera.view.zoom >= 0.95 * self.camera.fit(w, h)).then_some(index)
    }

    /// The photo in the middle, if it is as large as most of the window.
    pub(super) fn looked_at(&self) -> Option<usize> {
        let index = self.photo_under([self.size[0] / 2.0, self.size[1] / 2.0])?;
        let [w, h] = self.size_of(index);
        (w.max(h) * self.camera.view.zoom >= 0.7 * self.camera.shortest_side()).then_some(index)
    }

    /// The photo that is open or fills most of the window, and its file for 3D.
    pub(super) fn find_eyes(&self) -> Option<(usize, PhotoId)> {
        let middle = [self.size[0] / 2.0, self.size[1] / 2.0];
        let single = || self.is_single().then_some(0);
        let index = self.focused.or_else(single);
        let index = index.or_else(|| self.photo_under(middle))?;
        let photo = self.scene.base.get(index)?;
        // Both eyes would be shown as they are in the file.
        let edited = &self.scene.snapshot.photos.edited;
        if edited.contains_key(&self.scene.photo_id(index)) {
            return None;
        }
        // Large enough to look at, and for the control below it.
        let longest = photo.width.max(photo.height) * self.camera.view.zoom as f32;
        let shortest = self.size[0].min(self.size[1]);
        if longest < (0.6 * shortest).min(400.0 * self.scale) {
            return None;
        }
        let [x, y] = self.photo_position(index);
        let half = longest / 2.0;
        let beside = |at: f32, side: f32| at < -half || at > side + half;
        if beside(x, self.size[0]) || beside(y, self.size[1]) {
            return None;
        }
        Some((index, *self.scene.stereo_files(index).first()?))
    }

    /// Returns whether something changes, and whether the picture only sways.
    pub(super) fn update_eyes(
        &mut self,
        shared: &mut Shared,
        seconds: f64,
        now: f64,
    ) -> (bool, bool) {
        let subject = self.find_eyes();
        self.eyes.look_at(subject, now);
        let photos = &shared.photos;
        let mut busy = shared
            .pairs
            .upload(&shared.gpu, &shared.renderer, &photos.shrinker, now);
        let Some((index, file)) = subject else {
            self.eyes.update(seconds, false, false);
            return (busy, false);
        };
        if shared.pairs.is_new(file) {
            // Not for all that the user passes.
            if now - self.eyes.since < 0.15 {
                busy = true;
            } else if shared.pairs.wants(file) {
                shared.engine.stereo(self.scene.stereo_files(index));
            }
        }
        let ready = shared.pairs.is_ready(file);
        let (changes, swaying) = self.eyes.update(seconds, ready, shared.preferences.moves());
        (busy | changes, swaying)
    }

    /// Opens the video that is open in the window, and takes what is new of it.
    pub(super) fn update_screen(
        &mut self,
        shared: &Shared,
        seconds: f64,
        now: f64,
        moving: bool,
    ) -> bool {
        let single = || self.is_single().then_some(0);
        let opened = self.focused.or_else(single);
        let (scene, covered) = (self.scene.clone(), self.is_covered());
        let is_film =
            |index: &usize| *index < scene.base.len() && scene.may_play(*index) && !covered;
        let is_live = |index: &usize| scene.is_live(*index) && !covered;
        let opened = opened.filter(|index| is_film(index) || is_live(index));
        let opened = opened.or_else(|| self.film_of_show());
        let max = shared.preferences.settings.max_thumb;
        // The latest counts: what was just opened, what the user zooms in on, and then what
        // it was before.
        let photo = opened.map(|index| self.scene.photo_id(index));
        let anew = std::mem::replace(&mut self.film_opened, photo) != photo;
        let index = opened.filter(|_| anew);
        let index = index.or_else(|| self.film_aimed_at(max).filter(is_film));
        let index = index.or_else(|| self.film_before(max).filter(is_film));
        let index = index.or(opened);
        let index = index.or_else(|| self.film_in_the_middle(max).filter(is_film));
        let opened = opened.filter(|opened| Some(*opened) == index);
        let subject = index.map(|index| (index, self.scene.photo_id(index)));
        let photo = subject.map(|(_, photo)| photo);
        self.screen.turn_to(photo, &mut self.others, now);
        self.screen
            .belongs_to_photo(index.is_some_and(|index| scene.is_live(index)));
        if let Some(video) = self.screen.look_at(subject, now) {
            shared.engine.open_video(video);
        }
        let in_show = self.show.is_some();
        let longest = index.map_or(0.0, |index| {
            if in_show {
                return self.size[0].max(self.size[1]);
            }
            let photo = &self.scene.base[index];
            photo.width.max(photo.height) * self.camera.view.zoom as f32
        });
        // As sharp as it will be needed, before it is: where the zoom leads, and at least
        // for the whole window. A smaller one is made from it on the GPU at every size.
        let goal = longest * (self.camera.target().zoom / self.camera.view.zoom) as f32;
        let goal = goal.max(longest);
        let sharp = match self.camera.movement() {
            Movement::ZoomingOut => goal,
            _ => goal.max(self.size[0].min(goal * 8.0)),
        };
        if let Some(index) = index.filter(|_| !in_show) {
            let share = longest / self.film_begins(index, max);
            let seen = self.sees(index);
            self.screen.grow(opened.is_some(), seen, share);
        } else {
            self.screen.grow(in_show, true, 0.0);
        }
        let shrinker = &shared.photos.shrinker;
        let busy = self
            .screen
            .update(&shared.gpu, shrinker, sharp, seconds, !moving);
        let busy = self.update_others(shared, seconds, !moving) || busy;
        if let Some(kind) = self.screen.unheard() {
            self.show_message(format!(
                "No sound: this computer has no decoder for {kind}. The file itself is fine"
            ));
        }
        if let Some(error) = self.screen.news() {
            self.show_error(format!("This video cannot be played: {error}"));
        }
        busy
    }

    /// Any of a photo is in the window, and large enough to be seen.
    pub(super) fn sees(&self, index: usize) -> bool {
        let photo = self.whole_photo(index);
        let [w, h] = photo.size;
        // It can be turned a little.
        let (half, large) = (w.hypot(h) / 2.0, w.max(h) >= video::SEEN * self.scale);
        let inside = |i: usize| {
            let side = [w, h][i] / 2.0;
            let side = if photo.angle == 0.0 { side } else { half };
            photo.center[i] + side > 0.0 && photo.center[i] - side < self.size[i]
        };
        large && inside(0) && inside(1)
    }

    /// Videos that play although the user looks at something else. They stop as soon as they
    /// are out of the window.
    pub(super) fn update_others(&mut self, shared: &Shared, seconds: f64, steady: bool) -> bool {
        if self.is_covered() {
            self.others.clear();
        }
        let mut others = std::mem::take(&mut self.others);
        others.retain(|own| own.plays() && own.index().is_some_and(|index| self.sees(index)));
        let mut quiet = self.screen.plays();
        self.screen.hush(false);
        for own in others.iter_mut().rev() {
            own.hush(std::mem::replace(&mut quiet, true));
            let side = own.index().map_or([0.0; 2], |i| self.whole_photo(i).size);
            let shrinker = &shared.photos.shrinker;
            own.update(&shared.gpu, shrinker, side[0].max(side[1]), seconds, steady);
        }
        self.others = others;
        !self.others.is_empty()
    }

    /// Pixels on the longest side from which on a video plays: more than its thumbnail has,
    /// or nearly as much as there is room for.
    pub(super) fn film_begins(&self, index: usize, max: memories_engine::ThumbSize) -> f32 {
        let base = &self.scene.base[index];
        let pixels = self.scene.photo_size(index);
        let pixels = pixels.0.max(pixels.1);
        // A small one has no more than its thumbnail.
        let stored = stored_size(max, pixels).px().min(pixels) as f32;
        let fits = self.camera.fit(base.width as f64, base.height as f64) as f32;
        let fits = fits * base.width.max(base.height);
        // One that is enlarged by a double tap is as large as the thumbnail.
        0.95 * stored.min(fits)
    }

    /// A photo would cover this share of where a video begins to play, or more.
    pub(super) fn covers(
        &self,
        index: usize,
        share: f32,
        zoom: f64,
        max: memories_engine::ThumbSize,
    ) -> bool {
        let base = &self.scene.base[index];
        let longest = base.width.max(base.height) * zoom as f32;
        longest >= share * self.film_begins(index, max)
    }

    /// The photo that the user zooms in on, before it is large. If it is a video, it is ready
    /// by the time it plays.
    pub(super) fn film_aimed_at(&self, max: memories_engine::ThumbSize) -> Option<usize> {
        // To something that was opened, the camera flies by itself.
        if self.camera.movement() != Movement::ZoomingIn || self.camera.is_flying() {
            return None;
        }
        let soon = self.camera.target().zoom * self.camera.foreseen();
        let point = self.camera.zoom_point();
        let aimed = photo_at(&self.scene, &self.motion, point);
        aimed.filter(|index| self.covers(*index, originals::LEAD, soon, max))
    }

    /// The last one, as long as it stays in front of the user.
    pub(super) fn film_before(&self, max: memories_engine::ThumbSize) -> Option<usize> {
        let goal = self.camera.goal();
        self.screen.index().filter(|index| {
            let there = *index < self.scene.base.len();
            there && self.covers(*index, originals::LEAD, goal.view.zoom, max) && {
                let [x, y] = self.motion.photo(&self.scene, *index);
                let [x, y] = goal.to_window(x, y);
                let middle = [goal.view.x, goal.view.y];
                (0.0..self.size[0]).contains(&x) && (0.0..self.size[1]).contains(&y)
                    || photo_at(&self.scene, &self.motion, middle) == Some(*index)
            }
        })
    }

    /// One that is large, although nobody has opened it or zoomed in on it.
    pub(super) fn film_in_the_middle(&self, max: memories_engine::ThumbSize) -> Option<usize> {
        let goal = self.camera.goal().view;
        let middle = photo_at(&self.scene, &self.motion, [goal.x, goal.y]);
        middle.filter(|index| self.covers(*index, 1.0, goal.zoom, max))
    }

    /// How the open photo would be drawn in full.
    pub(super) fn whole_photo(&self, index: usize) -> PhotoQuad {
        let base = &self.scene.base[index];
        let side = self.camera.view.zoom as f32 * self.motion.swell(&self.scene, index) as f32;
        PhotoQuad {
            center: self.photo_position(index),
            size: [base.width * side, base.height * side],
            alpha: 1.0,
            // The color label, or that of its group.
            turn: mark_of(base, self.by_group),
            angle: self.angle_of(index),
            ..Default::default()
        }
    }

    /// What is drawn above the open photo. `true` for 3D.
    pub(super) fn eye_quads(&self, shared: &mut Shared, now: f64) -> Vec<(bool, PhotoQuad)> {
        let pair = self.eyes.subject;
        let pair = pair.and_then(|(i, file)| Some((i, shared.pairs.get(file, now)?)));
        let Some((index, pair)) = pair else {
            return Vec::new();
        };
        let photo = self.whole_photo(index);
        self.eyes.quads(pair, &photo)
    }

    /// The camera's movement, or that the canvas is dragged across many photos,
    /// which the camera follows without moving on its own.
    pub(super) fn movement(&mut self, seconds: f64, now: f64) -> Movement {
        let (view, seen) = (self.camera.view, self.seen);
        self.seen = view;
        let movement = self.camera.movement();
        if movement != Movement::Rest {
            return movement;
        }
        let moved = (view.x - seen.x).hypot(view.y - seen.y) * view.zoom;
        if moved > DRAGGED_FAST * self.camera.shortest_side() * seconds && moved > 1.0 {
            self.dragged_until = now + 0.1;
        }
        if now < self.dragged_until {
            Movement::Panning
        } else {
            Movement::Rest
        }
    }

    /// How strongly the outlines and glows of marked photos show. They would only be
    /// in the way of a photo that is looked at, so they are gone when the original
    /// takes the place of the largest thumbnail.
    pub(super) fn marks_strength(&self, largest: u32) -> f32 {
        let share = self.camera.view.zoom as f32 * 0.83 / largest as f32;
        let t = ((share - 0.25) / 0.6).clamp(0.0, 1.0);
        1.0 - t * t * (3.0 - 2.0 * t)
    }

    /// 0 with many photos in view, 1 when one of them fills the window.
    pub(super) fn neutral(&self) -> f32 {
        let shortest = self.size[0].min(self.size[1]).max(1.0);
        let share = self.camera.view.zoom as f32 * 0.83 / shortest;
        let t = ((share - 0.35) / 0.4).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// The photos in the window. Found once for each frame, and only if something asks for them.
    pub(super) fn in_view(&self) -> Arc<[usize]> {
        let find = || visible_photos(&self.scene, &self.motion, &self.camera, self.size, 0.0);
        self.seen_now.get_or_init(|| find().into()).clone()
    }

    /// All that is drawn on and around the photos. Returns how many shapes are below them.
    pub(super) fn draw_around_photos(&mut self, shared: &mut Shared) -> u32 {
        self.draw_groups(shared);
        self.draw_cells(shared);
        self.draw_absent(shared);
        let below = self.shapes.list.len() as u32;
        self.draw_troubles(shared);
        self.draw_copies(shared);
        self.draw_written();
        self.draw_marks(shared);
        self.draw_kinds(shared);
        self.draw_selection(shared);
        self.draw_labels(shared);
        self.draw_compass(shared);
        below
    }

    /// What is in front of the photos hides all of them: a page, a slideshow, the map and so on.
    /// In the order of [`Viewer::draw_controls`], which draws only the first.
    pub(super) fn is_hidden(&self, shared: &Shared) -> bool {
        fn page<P: Fades>(own: &Option<P>) -> Option<bool> {
            own.as_ref().map(Fades::covers)
        }
        let first = page(&self.review)
            .or_else(|| page(&self.resolving))
            .or_else(|| page(&self.merges))
            .or_else(|| page(&self.groups))
            .or_else(|| page(&self.trips))
            .or_else(|| page(&self.people))
            .or_else(|| self.show.as_ref().map(Show::covers))
            .or_else(|| self.sorter.as_ref().map(Sorter::covers))
            .or_else(|| self.atlas.as_ref().map(Atlas::covers))
            .or_else(|| self.editor.as_ref().map(Editor::covers));
        shared.absence.is_none() && first == Some(true)
    }

    /// The photos of what is in front of the canvas, if that has photos of its own. Then nothing
    /// of the canvas is drawn or loaded.
    pub(super) fn plan_page(&self, shared: &mut Shared, now: f64) -> Option<Plan> {
        if shared.absence.is_some() {
            return None;
        }
        let max = shared.preferences.settings.max_thumb;
        let (photos, asked) = (&mut shared.photos, &self.loading);
        let faded = |mut plan: Plan, shown: f32| {
            plan.quads.iter_mut().for_each(|quad| quad.alpha *= shown);
            plan
        };
        if let Some(own) = self.sorter.as_ref().filter(|own| own.covers()) {
            let moves = shared.preferences.moves();
            let places = own.places(&self.scene, self.inside(), self.scale, moves);
            return Some(photos.plan_slides(&places, asked, max, now));
        }
        if let Some(show) = &self.show {
            let mut places: Vec<(Place, f32)> = Vec::new();
            for slide in show.slides() {
                let place = self.place_of_slide(slide.photo);
                places.extend(place.map(|place| (place, slide.opacity * show.shown())));
            }
            let coming = show.coming().and_then(|photo| self.place_of_slide(photo));
            places.extend(coming.map(|place| (place, 0.0)));
            return Some(photos.plan_slides(&places, asked, max, now));
        }
        if let Some(own) = self.atlas.as_ref().filter(|own| own.covers()) {
            return Some(match own.trip() {
                Some(_) => photos.plan_slides(&own.slides, asked, max, now),
                None => faded(photos.plan_at(&own.places, max, now), own.arrived()),
            });
        }
        if let Some(own) = self.trips.as_ref().filter(|own| own.covers()) {
            return Some(photos.plan_slides(&own.places, asked, max, now));
        }
        if let Some(own) = self.people.as_ref().filter(|own| own.covers()) {
            let places = own.places.iter().map(|place| (*place, own.pictures()));
            let places: Vec<_> = places.collect();
            return Some(photos.plan_slides(&places, asked, max, now));
        }
        let (places, shown) = if let Some(own) = self.merges.as_ref().filter(|own| own.covers()) {
            (&own.places, own.pictures())
        } else if let Some(own) = self.resolving.as_ref().filter(|own| own.covers()) {
            (&own.places, own.pictures())
        } else {
            let own = self.review.as_ref().filter(|own| own.covers())?;
            (&own.places, own.pictures())
        };
        Some(faded(photos.plan_at(places, max, now), shown))
    }

    /// Soft discs behind each group.
    pub(super) fn draw_groups(&mut self, shared: &mut Shared) {
        if self.scene.layout.is_grid() {
            // Their names are above them.
            return;
        }
        let theme = shared.theme();
        let ink = theme.ink;
        // The eye sees less of the same difference on a bright background.
        let more = if theme.is_light() { 2.2 } else { 1.0 };
        let (scale, shapes) = (self.scale, &mut self.shapes);
        let largest = 2.0 * self.size[0].max(self.size[1]);
        visit_groups(
            &self.scene,
            &self.motion,
            &self.camera,
            self.size,
            0.0,
            |index, at, radius| {
                let line = scale.max(1.0);
                let Some((drawn, strength)) = far_ring(radius, line) else {
                    return false;
                };
                // Rings much larger than the window are not recognizable as such.
                let visible = (1.0 - radius / largest).clamp(0.0, 1.0) * strength;
                let alone = self.scene.layout.groups[index as usize].alone;
                if index > 0 && !alone && visible > 0.0 {
                    let fill = alpha(ink, 0.012 * more * visible);
                    let ring = alpha(ink, 0.1 * more * visible);
                    shapes.circle(at, drawn, fill, line, ring);
                }
                true
            },
        );
    }

    /// A thin line around photos that are not shown as they should be. The text
    /// of an open photo tells why. There are no messages about it, because one
    /// broken disk can concern thousands of photos.
    pub(super) fn draw_troubles(&mut self, shared: &mut Shared) {
        let s = self.scale;
        let zoom = self.camera.view.zoom as f32;
        if self.scene.troubles.is_empty() || zoom * 0.83 < 24.0 * s {
            return;
        }
        let color = alpha(shared.theme().caution, 0.8);
        for &index in self.in_view().iter() {
            let open = self.focused == Some(index);
            match self.scene.troubles.get(&self.scene.photo_id(index)) {
                None => continue,
                // A card tells about the drive, and thumbnails are as good as ever.
                Some(Trouble::NotConnected) if !open => continue,
                Some(_) => {}
            }
            self.outline(index, 0.0, 2.0 * s, color);
        }
    }

    /// A line around a photo, some pixels away and turned like it.
    pub(super) fn outline(&mut self, index: usize, away: f32, line: f32, color: Color) {
        let zoom = self.camera.view.zoom as f32;
        let at = self.photo_position(index);
        let photo = &self.scene.base[index];
        let swell = self.motion.swell(&self.scene, index) as f32;
        let around = |size: f32| size * zoom * swell + 2.0 * away + line;
        let (w, h) = (around(photo.width), around(photo.height));
        let corners = [[-w, -h], [w, -h], [w, h], [-w, h]];
        let corners = corners.map(|[dx, dy]| self.beside(index, at, dx / 2.0, dy / 2.0));
        for i in 0..4 {
            let (from, to) = (corners[i], corners[(i + 1) % 4]);
            self.shapes.line(from, to, line, color);
        }
    }

    /// Shows which photo the keys act on, however small it is. An open photo
    /// needs no line.
    pub(super) fn draw_selection(&mut self, shared: &Shared) {
        self.draw_chosen(shared);
        let hovered = self.motion.hovered();
        if let Some(index) = hovered.filter(|i| Some(*i) != self.subject()) {
            let ink = shared.theme().ink;
            self.outline(index, 1.0 * self.scale, 2.0 * self.scale, alpha(ink, 0.85));
        }
        let Some(index) = self.selected.filter(|_| self.focused.is_none()) else {
            return;
        };
        let (s, theme) = (self.scale, shared.theme());
        // Visible on any photo and any background.
        self.outline(index, 1.0 * s, 5.0 * s, alpha(theme.surface, 0.9));
        self.outline(index, 2.0 * s, 3.0 * s, theme.accent);
    }

    /// Lines around the chosen photos, as far as they can be told apart, and the line
    /// that is being drawn.
    pub(super) fn draw_chosen(&mut self, shared: &Shared) {
        let (s, accent) = (self.scale, shared.theme().accent);
        let small = self.camera.view.zoom * 0.83 < 10.0 * s as f64;
        let away = self.camera.view.zoom as f32;
        let places = self.choosing.places();
        // With many chosen, it is quicker to ask which of those in the window are.
        let near: Vec<usize> = match places.len() > 1000 {
            false => places.to_vec(),
            true => {
                let in_view = self.in_view();
                let chosen = |index: &usize| places.binary_search(index).is_ok();
                in_view.iter().copied().filter(chosen).collect()
            }
        };
        // Dots that would cover each other are drawn once, so that there are never more than
        // the window can tell apart, and none has to be left out.
        let mut dotted = std::collections::HashSet::new();
        for index in near {
            let at = self.photo_position(index);
            let [x, y] = at;
            if x <= -away || y <= -away || x >= self.size[0] + away || y >= self.size[1] + away {
                continue;
            }
            if small {
                if dotted.insert(at.map(|v| (v / (3.0 * s)) as i32)) {
                    self.shapes.circle(at, 2.5 * s, accent, 0.0, accent);
                }
            } else {
                self.outline(index, 1.0 * s, 3.0 * s, accent);
            }
        }
        let way = self.drawing_way();
        let minus = self.choosing.minus || self.held[1] && !self.touch;
        let accent = if minus { LABELS[0] } else { accent };
        if let (Some(Way::Brush), true, false) = (way, self.choosing.active, self.touch) {
            // What the mouse will paint over.
            let at = self
                .interaction
                .hover
                .filter(|at| !self.interaction.covers(*at));
            if let Some(at) = at {
                let (r, clear) = (choosing::BRUSH * s, alpha(accent, 0.12));
                self.shapes.circle(at, r, clear, 1.5 * s, accent);
            }
        }
        if let (Some(line), Some(Way::Brush)) = (&self.choosing.line, way) {
            for pair in line.windows(2) {
                let width = 2.0 * choosing::BRUSH * s;
                self.shapes
                    .line(pair[0], pair[1], width, alpha(accent, 0.12));
            }
        } else if let (Some(line), Some(Way::Rectangle)) = (&self.choosing.line, way) {
            if let [a, .., b] = line[..] {
                let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
                let rect = Rect::new(x, y, (a[0] - b[0]).abs(), (a[1] - b[1]).abs());
                let clear = alpha(accent, 0.12);
                self.shapes.bordered(rect, 2.0 * s, clear, 1.5 * s, accent);
            }
        } else if let Some(line) = &self.choosing.line {
            for pair in line.windows(2) {
                self.shapes.line(pair[0], pair[1], 2.5 * s, accent);
            }
            if let [first, .., last] = line[..] {
                self.shapes.line(last, first, 1.0 * s, alpha(accent, 0.5));
            }
        }
    }

    /// A point on a photo, which may be tilted. `dx` and `dy` are pixels from its
    /// center `at` if it was upright.
    pub(super) fn beside(&self, index: usize, at: Point, dx: f32, dy: f32) -> Point {
        let (sin, cos) = self.angle_of(index).sin_cos();
        [at[0] + dx * cos - dy * sin, at[1] + dx * sin + dy * cos]
    }

    /// How strongly the badges on photos show, from 0 to 1. They fade in where they can be
    /// read and do not hide the photo.
    pub(super) fn badges_shown(&self) -> f32 {
        let side = self.camera.view.zoom as f32 * 0.83 / (BADGE * self.scale);
        let [from, to] = BADGES_ON;
        let part = ((side - from) / (to - from)).clamp(0.0, 1.0);
        part * part * (3.0 - 2.0 * part)
    }

    /// How many files show the same picture, in the corner of a photo.
    pub(super) fn draw_copies(&mut self, shared: &mut Shared) {
        let theme = shared.theme();
        let s = self.scale;
        let zoom = self.camera.view.zoom as f32;
        let shown = self.badges_shown();
        if shown == 0.0 {
            return;
        }
        for &index in self.in_view().iter() {
            let copies = self.scene.copies[index];
            let photo = self.scene.photo_id(index);
            let burst = self.scene.bursts.get(&photo);
            let bracket = self.scene.brackets.get(&photo);
            if copies < 2 && burst.is_none() && bracket.is_none() {
                continue;
            }
            let [x, y] = self.photo_position(index);
            let photo = &self.scene.base[index];
            let text = match (burst, bracket) {
                (Some(shots), _) => format!("{} shots", shots.len()),
                (None, Some(shots)) => format!("{} exposures", shots.len()),
                (None, None) => format!("×{copies}"),
            };
            let size = 13.0 * s;
            let width = shared.text.width(&text, size) + 14.0 * s;
            let (w, h) = (photo.width * zoom, photo.height * zoom);
            let [right, top] = self.beside(index, [x, y], w / 2.0 - 5.0 * s, 5.0 * s - h / 2.0);
            let pill = Rect::new(right - width, top, width, 22.0 * s);
            let color = alpha(theme.surface, 0.8);
            let effect = self.on_photo([right, top], shown);
            self.shapes.effect(effect);
            self.shapes.rounded(pill, 11.0 * s, color);
            self.note_corner(index, pill, [right, top]);
            let at = pill.x + 7.0 * s;
            let middle = pill.center()[1];
            let smooth = shared.preferences.smooth;
            let (shapes, at) = (&mut self.shapes, [at, middle]);
            shared
                .text
                .draw_styled(shapes, &text, at, size, theme.ink, Style::Regular, smooth);
        }
        self.shapes.effect(Effect::NONE);
    }

    /// Stars and color, or the emblem of its group, in the lower left corner of a photo.
    pub(super) fn draw_marks(&mut self, shared: &mut Shared) {
        let theme = shared.theme();
        let s = self.scale;
        let zoom = self.camera.view.zoom as f32;
        let shown = self.badges_shown();
        let marked = !self.scene.marks.is_empty() || self.by_group;
        if !marked || shown == 0.0 {
            return;
        }
        for &index in self.in_view().iter() {
            let mark = self.scene.marks.get(&self.scene.photo_id(index)).copied();
            let group = self.group_shown(index).cloned();
            if mark.is_none() && group.is_none() {
                continue;
            }
            let mark = mark.unwrap_or_default();
            let [x, y] = self.photo_position(index);
            let photo = &self.scene.base[index];
            let (size, dot) = (11.0 * s, if group.is_some() { 18.0 } else { 14.0 } * s);
            let flag = match mark.picked {
                None => "",
                Some(true) => "✓",
                Some(false) => "✕",
            };
            let text = format!("{flag}{}", "★".repeat(mark.stars.into()));
            let stars = shared.text.width(&text, size);
            let color = mark.color.and_then(|n| LABELS.get(n as usize));
            let color = color.filter(|_| !self.by_group);
            let dotted = color.is_some() || group.is_some();
            if !dotted && text.is_empty() {
                continue;
            }
            let dots = if dotted { dot } else { 0.0 };
            let between = if dotted && !text.is_empty() {
                3.0 * s
            } else {
                0.0
            };
            let (w, h) = (photo.width * zoom, photo.height * zoom);
            let [left, bottom] = self.beside(index, [x, y], 5.0 * s - w / 2.0, h / 2.0 - 5.0 * s);
            let pill = Rect::new(
                left,
                bottom - 20.0 * s,
                dots + between + stars + 10.0 * s,
                20.0 * s,
            );
            let fits = (photo.width * zoom - 5.0 * s - pill.w) / (FITTING * s);
            if fits <= 0.0 {
                continue;
            }
            let effect = self.on_photo([left, bottom], shown * fits.min(1.0));
            self.shapes.effect(effect);
            self.shapes
                .rounded(pill, 10.0 * s, alpha(theme.surface, 0.8));
            self.note_corner(index, pill, [left, bottom]);
            let (left, middle) = (pill.x + 5.0 * s, pill.center()[1]);
            if let Some(color) = color {
                let at = [left + dot / 2.0, middle];
                self.shapes.circle(at, 5.0 * s, *color, 0.0, *color);
            }
            if let Some(group) = &group {
                let at = [left + dot / 2.0, middle];
                emblem::draw(&mut self.shapes, group, at, 9.0 * s);
            }
            let left = left + dots + between;
            // It moves with its photo, also between two pixels.
            let smooth = shared.preferences.smooth;
            let (shapes, at) = (&mut self.shapes, [left, middle]);
            shared
                .text
                .draw_styled(shapes, &text, at, size, theme.ink, Style::Regular, smooth);
        }
        self.shapes.effect(Effect::NONE);
    }

    /// The group whose emblem a photo has, if groups are shown.
    fn group_shown(&self, index: usize) -> Option<&Value> {
        let group = self.scene.group_of_photo(index).filter(|_| self.by_group)?;
        self.scene.snapshot.fields.value(group)
    }

    /// Marks the words that were searched for where they are written, as with a pen.
    pub(super) fn draw_written(&mut self) {
        let (s, zoom) = (self.scale, self.camera.view.zoom as f32);
        if self.scene.search.is_empty() || self.scene.words.pages.is_empty() || zoom < 100.0 * s {
            return;
        }
        for &index in self.in_view().iter() {
            let photo = self.scene.photo_id(index);
            let scene = &self.scene;
            let known = self.written.entry(photo);
            let lines = known.or_insert_with(|| scene.written_at(photo)).clone();
            if lines.is_empty() {
                continue;
            }
            let quad = self.whole_photo(index);
            let (sin, cos) = quad.angle.sin_cos();
            let place = |[u, v]: [f32; 2]| {
                let (x, y) = ((u - 0.5) * quad.size[0], (v - 0.5) * quad.size[1]);
                [
                    quad.center[0] + x * cos - y * sin,
                    quad.center[1] + x * sin + y * cos,
                ]
            };
            for line in lines {
                // What was cut off cannot be marked.
                let inside = |at: &[f32; 2]| at.iter().all(|side| (-0.02..=1.02).contains(side));
                if !line.iter().all(inside) {
                    continue;
                }
                let [a, b, c, d] = line.map(place);
                let middle = |a: Point, b: Point| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                let high = (d[0] - a[0]).hypot(d[1] - a[1]);
                let (from, to) = (middle(a, d), middle(b, c));
                self.shapes.line(from, to, high, alpha(WRITTEN, 0.3));
                for (from, to) in [(a, b), (b, c), (c, d), (d, a)] {
                    self.shapes.line(from, to, 2.0 * s, WRITTEN);
                }
            }
        }
    }

    /// The control for 3D keeps clear of the labels of its photo.
    fn note_corner(&mut self, index: usize, pill: Rect, [x, y]: Point) {
        if self
            .eyes
            .subject
            .is_some_and(|(subject, _)| subject == index)
        {
            // The upright room that it takes, turned around the corner of the photo.
            let (sin, cos) = (self.camera.turn() as f32).sin_cos();
            let [w, h] = self.camera.box_of([pill.w, pill.h]);
            let [dx, dy] = [pill.center()[0] - x, pill.center()[1] - y];
            let middle = [x + dx * cos - dy * sin, y + dx * sin + dy * cos];
            let around = Rect::new(middle[0] - w / 2.0, middle[1] - h / 2.0, w, h);
            self.corners.push(around);
        }
    }

    /// Types of the files of a photo, and how long a video is, in its lower right corner.
    pub(super) fn draw_kinds(&mut self, shared: &mut Shared) {
        let theme = shared.theme();
        let s = self.scale;
        let zoom = self.camera.view.zoom as f32;
        let shown = self.badges_shown();
        if shown == 0.0 {
            return;
        }
        let (size, gap) = (11.0 * s, 3.0 * s);
        for &index in self.in_view().iter() {
            let at = self.photo_position(index);
            let photo = &self.scene.base[index];
            let swell = zoom * self.motion.swell(&self.scene, index) as f32;
            let (w, h) = (photo.width * swell, photo.height * swell);
            // The stars and the color have the other half.
            let marked = self.scene.marks.contains_key(&self.scene.photo_id(index));
            let marked = marked || self.group_shown(index).is_some();
            let mut room = w * if marked { 0.5 } else { 1.0 } - 8.0 * s;
            let [mut right, bottom] = self.beside(index, at, w / 2.0 - 5.0 * s, h / 2.0 - 5.0 * s);
            let corner = [right, bottom];
            // From the right, so that the type of the file shown ends up at the left.
            let mut kinds = Vec::new();
            let length = self.scene.duration(index);
            let length = (length > 0).then(|| video::length(length).into());
            let names = self.scene.kinds(index).into_iter().map(Cow::Borrowed);
            let photos = &self.scene.snapshot.photos;
            let changed = photos.edited.contains_key(&self.scene.photo_id(index));
            let length = length
                .into_iter()
                .chain(changed.then_some(Cow::Borrowed("Edited")))
                .chain(self.scene.is_live(index).then_some(Cow::Borrowed("Live")));
            for kind in names.chain(length) {
                let width = shared.text.width(&kind, size) + 10.0 * s;
                if width > room {
                    break;
                }
                let fits = ((room - width) / (FITTING * s)).min(1.0);
                room -= width + gap;
                kinds.push((kind, width, shown * fits));
            }
            for (kind, width, shown) in kinds.into_iter().rev() {
                let pill = Rect::new(right - width, bottom - 20.0 * s, width, 20.0 * s);
                right = pill.x - gap;
                let effect = self.on_photo(corner, shown);
                let shapes = &mut self.shapes;
                shapes.effect(effect);
                shapes.rounded(pill, 10.0 * s, alpha(theme.surface, 0.8));
                let (left, middle) = (pill.x + 5.0 * s, pill.center()[1]);
                let (at, smooth) = ([left, middle], shared.preferences.smooth);
                shared
                    .text
                    .draw_styled(shapes, &kind, at, size, theme.ink, Style::Regular, smooth);
                self.note_corner(index, pill, corner);
            }
        }
        self.shapes.effect(Effect::NONE);
    }

    /// Returns whether the compass comes or goes.
    pub(super) fn update_compass(&mut self, seconds: f64) -> bool {
        /// Seconds in which it comes and goes.
        const TAKES: [f32; 2] = [0.1, 0.3];
        let step = match self.turns {
            true => seconds as f32 / TAKES[0],
            false => -seconds as f32 / TAKES[1],
        };
        let before = self.compass;
        self.compass = (before + step).clamp(0.0, 1.0);
        self.compass != before
    }

    /// While the view is turned by hand: which way is up, and how far that is.
    pub(super) fn draw_compass(&mut self, shared: &mut Shared) {
        if self.compass == 0.0 {
            return;
        }
        let (s, theme, smooth) = (self.scale, shared.theme(), shared.preferences.smooth);
        let at = self.size.map(|side| side / 2.0);
        let r = (92.0 * s).min(at[0].min(at[1]) * 0.6);
        // Clockwise from the top.
        let place = |angle: f32, far: f32| [at[0] + far * angle.sin(), at[1] - far * angle.cos()];
        let quarter = std::f32::consts::FRAC_PI_2;
        let angle = self.camera.turn() as f32;
        let shapes = &mut self.shapes;
        // The photo below stays in sight.
        shapes.effect(faded(0.6 * self.compass));
        shapes.circle(at, r, alpha(theme.surface, 0.4), 1.5 * s, theme.ink);
        // From upright to how it is.
        let steps = (angle.abs() / 0.05).ceil() as usize;
        let on_ring = |i: usize| place(angle * i as f32 / steps as f32, r - 7.0 * s);
        for i in 0..steps {
            let color = alpha(theme.accent, 0.8);
            shapes.line(on_ring(i), on_ring(i + 1), 5.0 * s, color);
        }
        for tick in 0..24 {
            let turn = tick as f32 * quarter / 6.0;
            let (length, line) = if tick % 6 == 0 {
                (15.0, 3.0)
            } else {
                (7.0, 1.5)
            };
            let (from, to) = (r - 3.0 * s, r - (3.0 + length) * s);
            shapes.line(place(turn, from), place(turn, to), line * s, theme.ink);
        }
        // The needle points to the top of the photos.
        let tip = place(angle, r - 14.0 * s);
        for side in [-0.16, 0.16] {
            shapes.line(tip, place(angle + side, r - 30.0 * s), 4.0 * s, theme.ink);
        }
        shapes.line(tip, place(angle, 30.0 * s), 4.0 * s, theme.ink);
        let text = format!("{:.0}°", angle.to_degrees());
        let text = if text == "-0°" { "0°" } else { &text };
        let size = 24.0 * s;
        let width = shared.text.styled_width(text, size, Style::Bold);
        let left = [at[0] - width / 2.0, at[1]];
        shared
            .text
            .draw_styled(shapes, text, left, size, theme.ink, Style::Bold, smooth);
        shapes.effect(Effect::NONE);
    }

    /// What is written on a photo turns with the view, around its corner of the photo.
    fn on_photo(&self, corner: Point, opacity: f32) -> Effect {
        Effect {
            origin: corner,
            turn: self.camera.turn() as f32,
            ..faded(opacity)
        }
    }

    /// The names of the groups. As on a map: from far away in the middle of a cloud and as large
    /// as it allows, and above it once there is something to see inside. Of what fills the
    /// window, whose own names are out of sight, all are in one line at the top.
    pub(super) fn draw_labels(&mut self, shared: &mut Shared) {
        let (s, size) = (self.scale, self.size);
        let grid = self.scene.layout.is_grid();
        let first = self.insets[0] + self.column(shared) + 12.0 * s;
        // Below the buttons.
        let line = self.insets[1] + 78.0 * s;
        let middle = [size[0] / 2.0, size[1] / 2.0];
        let [x, y] = self.camera.to_canvas(middle);
        let mut labels = Vec::new();
        // How far away their names are from the middle of them, for all around the next one.
        let mut around: Vec<(u32, f32)> = Vec::new();
        let photo = self.camera.view.zoom as f32 / s;
        visit_groups(
            &self.scene,
            &self.motion,
            &self.camera,
            size,
            0.0,
            |index, at, radius| {
                if radius < if grid { 4.0 } else { 34.0 } * s {
                    return false;
                }
                let layout = &self.scene.layout;
                let group = &layout.groups[index as usize];
                if index == 0 || group.alone {
                    return true;
                }
                while around.last().is_some_and(|(end, _)| *end <= index) {
                    around.pop();
                }
                let shown = around.last().map_or(1.0, |(_, apart)| *apart);
                let inner = (!grid && !layout.is_leaf(index)).then(|| {
                    let all = layout.children(index);
                    let largest = all.map(|i| layout.groups[i as usize].radius);
                    (largest.fold(0.0, f64::max) / group.radius) as f32 * radius / s
                });
                let apart = if grid { 1.0 } else { apart(photo, inner) };
                around.push((group.end, shown * apart));
                let [gx, gy] = self.motion.group(index as usize);
                let inside = match grid {
                    true => layout.is_inside(index as usize, [x - gx, y - gy]),
                    false => (middle[0] - at[0]).hypot(middle[1] - at[1]) < radius,
                };
                labels.push((index, at, radius, [shown, apart], inside));
                true
            },
        );
        // Large groups first: they win where labels would overlap.
        labels.sort_by(|a, b| b.2.total_cmp(&a.2));
        // Of all that is around the middle of the window, the outermost first.
        let mut path: Vec<u32> = Vec::new();
        labels.retain(|&(index, at, radius, [_, apart], inside)| {
            let above = inside && apart > 0.5 && self.place_of(index, at, radius).2 < line;
            if above {
                path.push(index);
            }
            !above
        });
        let mut occupied: Vec<Rect> = Vec::new();
        if self.focused.is_none() && self.show.is_none() {
            occupied.extend(self.draw_path(shared, path, [first, line]));
        }
        for (index, at, radius, [shown, apart], _) in labels {
            let group = &self.scene.layout.groups[index as usize];
            let (count, deep) = (group.count.to_string(), group.depth > 2);
            let name = self.name_of(index);
            let (place, height, y) = self.place_of(index, at, radius);
            // From far away, in the middle.
            if apart < 1.0 && shown > 0.0 {
                let room = radius * 1.7;
                let height = (radius * 0.34).clamp(LEAST_NAME * s, 46.0 * s);
                let text = self.fit_name(shared, &name, &count, height, room);
                let left = at[0] - text.width / 2.0;
                self.draw_name(
                    shared,
                    index,
                    &text,
                    [left, at[1]],
                    shown * (1.0 - apart),
                    true,
                );
            }
            let strength = shown * apart;
            // Without room for names, there is none in a cell of the calendar.
            let hidden = height <= 0.0 || self.is_cell(index);
            if y < 0.0 || y > size[1] || strength <= 0.0 || hidden {
                continue;
            }
            // As far from the edges of a cell as its date.
            let edge = match self.period() {
                Some(_) if deep => 5.0 * s,
                _ => 0.0,
            };
            let room = match place {
                Some((_, [across, _])) => across - 2.0 * edge,
                None => radius * 2.4,
            };
            let text = self.fit_name(shared, &name, &count, height, room);
            let left = match place {
                // It stays in the window as long as something of the group is there.
                Some(([left, _], [across, _])) => {
                    let left = left + edge;
                    let last = (left + across - 2.0 * edge - text.width).max(left);
                    first.clamp(left, last).round()
                }
                None => at[0] - text.width / 2.0,
            };
            let rect = Rect::new(left, y - height * 0.6, text.width, height * 1.2);
            if occupied.iter().any(|other| other.overlaps(&rect)) {
                continue;
            }
            self.draw_name(shared, index, &text, [left, y], strength, false);
            if strength > 0.5 {
                occupied.push(rect);
            }
        }
    }

    /// Where the name of a group begins and how much room it has, if it is in a grid, how high
    /// it can be, and where the middle of it is above the group.
    fn place_of(&self, index: u32, at: Point, radius: f32) -> (Option<Room>, f32, f32) {
        let s = self.scale;
        let Some(block) = self.scene.layout.blocks.get(index as usize) else {
            let height = (radius * 0.16).clamp(12.0 * s, 26.0 * s);
            return (None, height, at[1] - radius - height * 0.8);
        };
        let [left, below, room] = block.name;
        let [x, y] = self.motion.group(index as usize);
        let zoom = self.camera.view.zoom;
        let at = self.camera.to_window(x + left, y + below);
        let room = [2.0 * block.half[0], room].map(|v| (v * zoom) as f32);
        let height = (room[1] * 0.68).min(30.0 * s);
        (Some((at, room)), height, at[1] - 0.8 * height)
    }

    /// The names of the groups in which the middle of the window is, as "2023 › August".
    fn draw_path(
        &mut self,
        shared: &mut Shared,
        path: Vec<u32>,
        [first, y]: Point,
    ) -> Option<Rect> {
        let last = path.last()?;
        let theme = shared.theme();
        let (s, height) = (self.scale, 15.0 * self.scale);
        let names: Vec<String> = path.iter().map(|index| self.name_of(*index)).collect();
        let count = self.scene.layout.groups[*last as usize].count.to_string();
        let end = self.size[0] - self.insets[2] - 12.0 * s;
        let most = end - first - 28.0 * s;
        let text = self.fit_name(shared, &names.join(" › "), &count, height, most);
        let wide = text.width + 28.0 * s;
        let left = ((first + end - wide) / 2.0).round();
        let back = Rect::new(left, y - 15.0 * s, wide, 30.0 * s);
        self.shapes
            .rounded(back, 15.0 * s, alpha(theme.surface, 0.82));
        self.draw_name(shared, *last, &text, [left + 14.0 * s, y], 1.0, false);
        Some(back)
    }

    /// Makes a name smaller to fit, but never too small to be read, and then leaves out the
    /// count, and cuts it at last.
    fn fit_name(
        &self,
        shared: &mut Shared,
        name: &str,
        count: &str,
        height: f32,
        room: f32,
    ) -> Name {
        let text = &mut shared.text;
        let least = height.min(LEAST_NAME * self.scale);
        let mut made = |name: String, count: &str, height: f32| {
            let mut wide = text.styled_width(&name, height, Style::Bold);
            let mut width = wide;
            if !count.is_empty() {
                wide += height * 0.5;
                width = wide + text.styled_width(count, height, Style::Italic);
            }
            let count = count.to_owned();
            Name {
                name,
                count,
                height,
                wide,
                width,
            }
        };
        for count in [count, ""] {
            let whole = made(name.to_owned(), count, height);
            if whole.width <= room {
                return whole;
            }
            let smaller = height * room / whole.width;
            if smaller >= least {
                return made(name.to_owned(), count, smaller);
            }
        }
        // Bold letters are wider than those that it is measured with.
        let cut = shared.text.fitted(name, least, room / 1.12);
        let width = shared.text.styled_width(&cut, least, Style::Bold);
        Name {
            name: cut,
            count: String::new(),
            height: least,
            wide: width,
            width,
        }
    }

    /// `at` is the left end, and the middle of its height. With an edge around the letters, it
    /// can be read on photos.
    fn draw_name(
        &mut self,
        shared: &mut Shared,
        index: u32,
        text: &Name,
        [x, y]: Point,
        strength: f32,
        edge: bool,
    ) {
        let theme = shared.theme();
        let height = text.height;
        // One of the user's own color has a thin outline, to be read on everything.
        let own = color_of(&self.scene, index, self.by_group).map(|color| theme.readable(color));
        let faint = |color: Color| alpha(color, color[3] * strength);
        let color = faint(own.unwrap_or(alpha(theme.ink, if edge { 1.0 } else { 0.88 })));
        let moving = shared.preferences.smooth;
        let pieces = [
            (&text.name, x, Style::Bold),
            (&text.count, x + text.wide, Style::Italic),
        ];
        // The edge of the second piece is not to cover the first one.
        let share = if edge { 0.07 } else { 0.045 };
        let (width, line) = ((share * height).max(1.0), faint(theme.text_outline()));
        for outline in [true, false] {
            for (text, x, style) in pieces {
                let shapes = &mut self.shapes;
                let steps = match outline {
                    true if own.is_some() || edge => 8,
                    true => 0,
                    false => 1,
                };
                for step in 0..steps {
                    let (at, color) = if outline {
                        let (sin, cos) = (step as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                        ([x + width * cos, y + width * sin], line)
                    } else {
                        ([x, y], color)
                    };
                    let moving = moving || outline;
                    shared
                        .text
                        .draw_styled(shapes, text, at, height, color, style, moving);
                }
            }
        }
    }
}

/// Logical pixels from one photo to the next, between which the name of a group moves from the
/// middle of its cloud to above it: there are only dots, and one can see what is on them.
const SEEN: [f32; 2] = [11.0, 15.0];
/// The same for a group around others: the radius of the largest one inside.
const INSIDE: [f32; 2] = [46.0, 56.0];
/// Logical pixels: smaller names cannot be read.
const LEAST_NAME: f32 = 11.0;

/// The lower left corner, and the width and height.
type Room = (Point, [f32; 2]);

/// Where the name of a cloud is: 0 in the middle of it, 1 above it. By the size of a photo, or
/// of the largest group inside, whose own name is then in the middle of that.
fn apart(photo: f32, inner: Option<f32>) -> f32 {
    match inner {
        None => smooth(photo, SEEN),
        // As soon as the names of those inside can be read.
        Some(radius) => smooth(radius, INSIDE),
    }
}

/// From 0 to 1 between two values.
fn smooth(value: f32, [from, to]: [f32; 2]) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The name of a group as it is drawn, and how many photos there are.
struct Name {
    name: String,
    /// Empty if there is no room for it.
    count: String,
    height: f32,
    /// Where the count begins, and where it ends.
    wide: f32,
    width: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_a_cloud_is_where_it_can_be_seen() {
        // Dots, and then photos on which one can see something.
        assert_eq!([8.0, 20.0].map(|photo| apart(photo, None)), [0.0, 1.0]);
        // A year stays in the middle until its days have names, however large photos are.
        assert_eq!(apart(20.0, Some(40.0)), 0.0);
        assert_eq!(apart(5.0, Some(60.0)), 1.0);
        // It never jumps from one to the other.
        let steps = (0..=200).map(|i| apart(5.0 + i as f32 / 10.0, None));
        let steps: Vec<f32> = steps.collect();
        assert!(steps
            .windows(2)
            .all(|two| (0.0..0.1).contains(&(two[1] - two[0]))));
    }
}
