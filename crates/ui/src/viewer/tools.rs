//! The panels and tools that open over the photos.

use super::*;

impl Viewer {
    pub(super) fn over_help(&self, at: Point) -> bool {
        self.help.drawer.is_visible() && self.help.rect(self.size, self.scale).contains(at)
    }

    pub(super) fn over_arrivals(&self, at: Point) -> bool {
        let visible = self.arrivals.drawer.is_visible();
        visible && self.arrivals.rect(self.size, self.scale).contains(at)
    }

    /// One at a time, because both hardly fit beside each other.
    pub(super) fn toggle_help(&mut self) {
        self.arrivals.drawer.open = false;
        self.help.drawer.open = !self.help.drawer.open;
        self.panel.drawer.open &= !self.help.drawer.open;
    }

    pub(super) fn toggle_settings(&mut self) {
        self.arrivals.drawer.open = false;
        self.panel.drawer.open = !self.panel.drawer.open;
        self.panel.filter.clear();
        self.help.drawer.open &= !self.panel.drawer.open;
    }

    /// Whether the user wants the bar with all months in this window.
    pub(super) fn has_timeline(&self, shared: &Shared) -> bool {
        let usual = || timeline::fits(self.size.map(|side| side / self.scale));
        self.is_main() && shared.preferences.timeline.unwrap_or_else(usual)
    }

    pub(super) fn toggle_timeline(&mut self, shared: &mut Shared) {
        let mut new = shared.preferences.clone();
        new.timeline = Some(!self.has_timeline(shared));
        shared.set_preferences(new);
    }

    /// From the cloud to the grid, or back.
    pub(super) fn toggle_grid(&mut self, shared: &mut Shared) {
        let mut new = shared.preferences.clone();
        new.grid = !new.grid;
        if new.grid {
            self.shape_grid(shared);
        }
        shared.set_preferences(new);
    }

    /// From the colors of labels to those of groups, or back.
    pub(super) fn toggle_group_colors(&mut self, shared: &mut Shared) {
        let mut new = shared.preferences.clone();
        new.group_colors = !new.group_colors;
        shared.set_preferences(new);
    }

    /// Shows all groups, and what can be done with one of them.
    pub(super) fn open_groups(&mut self, value: Option<u32>) {
        self.close_panels();
        self.close_menu();
        self.close_picker();
        self.interaction.focus = None;
        self.groups = Some(GroupsView::new(&self.scene, value));
    }

    /// Shows only the photos of a group, or everything again if that is done already.
    fn search_for_group(&mut self, shared: &Shared, value: u32, again: bool) {
        let known = self.scene.snapshot.fields.value(value);
        let Some(name) = known.map(|value| value.name.as_str()) else {
            return;
        };
        let text = complete_search("", "group", name);
        let same = again && self.scene.search.trim() == text.trim();
        self.search_for(shared, if same { "" } else { text.trim() });
    }

    pub(super) fn legend_act(&mut self, shared: &Shared, act: legend::Act) {
        match act {
            legend::Act::Toggle => {
                self.legend.open = !self.legend.open;
                self.legend.list.rewind();
            }
            legend::Act::Show(value) => self.search_for_group(shared, value, true),
            legend::Act::Manage => self.open_groups(None),
        }
    }

    pub(super) fn groups_act(&mut self, shared: &mut Shared, act: groups::Act) {
        self.interaction.focus = None;
        let Some(own) = &mut self.groups else {
            return;
        };
        match act {
            groups::Act::Close => own.close(),
            groups::Act::Open(value) => own.open(value),
            groups::Act::Show(value) => {
                own.close();
                self.search_for_group(shared, value, false);
            }
            groups::Act::Do(choice) => {
                if matches!(choice, Choice::Merges(_)) {
                    own.close();
                }
                self.choose(shared, choice);
            }
        }
    }

    pub(super) fn groups_key(&mut self, shared: &mut Shared, key: Key) {
        let Some(own) = &mut self.groups else {
            return;
        };
        let step = 120.0 * self.scale;
        match key {
            Key::Tab(backwards) => self.interaction.move_focus(backwards),
            Key::Fullscreen => self.actions.push(Action::ToggleFullscreen),
            Key::Escape if self.interaction.focus.is_some() => self.interaction.focus = None,
            Key::Escape | Key::Groups => own.close(),
            Key::Enter | Key::Space => {
                if let Some(id) = self.interaction.focus {
                    self.interaction.clicked = Some(id);
                    self.interaction.pointer = None;
                }
            }
            Key::Up => own.list.scroll_by(-step),
            Key::Down => own.list.scroll_by(step),
            Key::Undo => shared.engine.undo(),
            Key::Redo => shared.engine.redo(),
            _ => {}
        }
    }

    /// Shows the trips, or one of them. A group that is none becomes one.
    pub(super) fn open_trips(&mut self, shared: &Shared, value: Option<u32>) {
        self.close_panels();
        self.close_menu();
        self.close_picker();
        self.interaction.focus = None;
        self.new_trip = None;
        let known = value.and_then(|value| self.scene.snapshot.fields.value(value));
        if let Some(group) = known.filter(|value| value.trip.is_none()) {
            shared.engine.add_to_trip(Vec::new(), &group.name);
            self.new_trip = Some(group.name.clone());
        }
        self.trips = Some(TripsView::new(&self.scene, value));
    }

    pub(super) fn trips_act(&mut self, shared: &mut Shared, act: trips::Act) {
        self.interaction.focus = None;
        let Some(own) = &mut self.trips else {
            return;
        };
        match act {
            trips::Act::Close => own.close(),
            trips::Act::Back => drop(own.back(&self.scene)),
            trips::Act::Open(value) => own.open(&self.scene, Some(value)),
            trips::Act::New => {
                // Whatever is chosen is probably what it is for.
                let photos = self.choosing.photos();
                self.pick_trip(photos);
            }
            trips::Act::Show(value) => {
                own.close();
                self.search_for_group(shared, value, false);
            }
            trips::Act::View(photos, title) => {
                let view = View {
                    title,
                    photos,
                    value: None,
                    criteria: Vec::new(),
                };
                self.open_view(shared, view, false);
            }
            trips::Act::Rename(value) => self.choose(shared, Choice::Rename(value)),
            trips::Act::Set(value, trip) => shared.engine.set_trip(value, trip),
            trips::Act::Tab(beside) => own.tab(beside),
            trips::Act::Clock(value, device, by) => {
                shared.engine.move_trip_clock(value, device, by);
            }
            trips::Act::Match(device) => own.match_photos(&self.scene, device),
            trips::Act::Choose(other, photo) => own.choose(other, photo),
            trips::Act::Apply => {
                if let (Some(value), Some((device, by))) = (own.trip(), own.matched()) {
                    shared.engine.move_trip_clock(value, device, by);
                }
            }
            trips::Act::Ask(photos) => {
                let near = own.clues(&photos);
                self.pick_place(photos, near);
            }
            trips::Act::Tell(photos, at) => {
                let place = memories_engine::Telling::Place(Some(at));
                shared.engine.tell(photos, place);
            }
            trips::Act::Add(photos, name) => shared.engine.add_to_trip(photos, &name),
            trips::Act::Remove(photos, value) => shared.engine.unassign(photos, value),
        }
    }

    pub(super) fn trips_key(&mut self, shared: &mut Shared, key: Key) {
        let Some(own) = &mut self.trips else {
            return;
        };
        let step = 120.0 * self.scale;
        match key {
            Key::Tab(backwards) => self.interaction.move_focus(backwards),
            Key::Fullscreen => self.actions.push(Action::ToggleFullscreen),
            Key::Escape if self.interaction.focus.is_some() => self.interaction.focus = None,
            Key::Escape => {
                if !own.back(&self.scene) {
                    own.close();
                }
            }
            Key::Trips => own.close(),
            Key::Enter | Key::Space => {
                if let Some(id) = self.interaction.focus {
                    self.interaction.clicked = Some(id);
                    self.interaction.pointer = None;
                }
            }
            Key::Up => own.main_list().scroll_by(-step),
            Key::Down => own.main_list().scroll_by(step),
            Key::Undo => shared.engine.undo(),
            Key::Redo => shared.engine.redo(),
            _ => {}
        }
    }

    /// Goes to the photos of the marked months.
    pub(super) fn show_marked(&mut self) {
        let Some(span) = self.timeline.span() else {
            return;
        };
        let position = |index| self.motion.photo(&self.scene, index);
        match timeline::goal(&self.scene, self.scene.taken_in(span), position) {
            None => {}
            Some(Goal::Group(group)) => self.show_group(group),
            Some(Goal::Area([x, y], [w, h])) => self.camera.fly_to(x, y, w, h),
        }
        (self.focused, self.selected) = (None, None);
    }

    /// Shows the duplicates, or only those of one photo, to remove some of them.
    pub(super) fn open_review(&mut self, shared: &Shared, only: Option<PhotoId>) {
        self.close_panels();
        self.close_menu();
        self.close_picker();
        self.interaction.focus = None;
        self.review = Some(Reviewing::new(only));
        shared.engine.review_duplicates(only);
    }

    /// Asks about the photos that may be the same picture.
    pub(super) fn open_resolving(&mut self) {
        self.close_panels();
        self.close_menu();
        self.close_picker();
        self.interaction.focus = None;
        self.resolving = Some(Resolving::new(&self.scene));
    }

    pub(super) fn go_on_with_update(&mut self, shared: &mut Shared) {
        self.actions.extend(shared.go_on_with_update());
    }

    /// Shows what was merged into a group.
    pub(super) fn open_merges(&mut self, value: u32) {
        self.close_panels();
        self.close_menu();
        self.close_picker();
        self.interaction.focus = None;
        self.merges = Some(Merges::new(&self.scene, value));
    }

    /// Shows everyone who is known, or the faces of one photo.
    pub(super) fn open_people(&mut self, shared: &Shared, photo: Option<PhotoId>) {
        self.close_panels();
        self.close_menu();
        self.close_picker();
        self.interaction.focus = None;
        let guess = shared.people.clone();
        self.people = Some(PeopleView::new(&self.scene, guess, photo));
    }

    pub(crate) fn people_guessed(&mut self, guess: &Arc<PeopleGuess>) {
        if let Some(own) = &mut self.people {
            own.guessed(guess.clone(), &self.scene);
        }
    }

    pub(super) fn people_act(&mut self, shared: &mut Shared, act: people::Act) {
        self.interaction.focus = None;
        let scene = self.scene.clone();
        let own = self.people.as_mut();
        let name = |value: u32| {
            let known = scene.snapshot.fields.value(value);
            known.map_or(String::new(), |value| value.name.clone())
        };
        match own.and_then(|own| own.act(act, &scene)) {
            None => {}
            Some(people::Order::Tell(faces, about)) => shared.engine.tell_faces(faces, about),
            Some(people::Order::AskName(faces)) => {
                self.pick(Purpose::Faces(faces), "Who is this?".into(), String::new());
            }
            Some(people::Order::Fetch) => shared.go_on_with_face_model(),
            Some(people::Order::Search(text)) => self.search_for(shared, &text),
            Some(people::Order::Rename(value)) => self.pick_name(value),
            Some(people::Order::Same(value)) => {
                let title = format!("Who is the same person as {}?", name(value));
                self.pick(Purpose::MergeInto(value), title, String::new());
            }
            Some(people::Order::Merges(value)) => self.open_merges(value),
        }
    }

    pub(super) fn people_key(&mut self, shared: &mut Shared, key: Key) {
        let act = match key {
            Key::Tab(backwards) => return self.interaction.move_focus(backwards),
            Key::Fullscreen => return self.actions.push(Action::ToggleFullscreen),
            Key::Escape if self.interaction.focus.is_some() => {
                self.interaction.focus = None;
                return;
            }
            Key::Escape => people::Act::Back,
            Key::Enter | Key::Space => {
                // Only what was chosen with Tab. There is no usual answer.
                if let Some(id) = self.interaction.focus {
                    self.interaction.clicked = Some(id);
                    self.interaction.pointer = None;
                }
                return;
            }
            Key::Left | Key::Right => people::Act::Tab(key == Key::Right),
            Key::Up | Key::Down => people::Act::Page(key == Key::Down),
            Key::Undo => return shared.engine.undo(),
            Key::Redo => return shared.engine.redo(),
            _ => return,
        };
        self.people_act(shared, act);
    }

    /// They were not saved, so they are still a draft.
    pub(crate) fn merges_refused(&mut self) {
        if let Some(own) = &mut self.merges {
            own.refused(&self.scene);
        }
    }

    pub(super) fn merges_act(&mut self, shared: &mut Shared, act: merges::Act) {
        let scene = self.scene.clone();
        let order = self.merges.as_mut().and_then(|own| own.act(act, &scene));
        let ask = match order {
            Some(merges::Order::Save) => Ask::new("Are you sure?", "Cancel")
                .text("These changes are potentially irreversible.")
                .button("Save changes", Answer::SaveMerges),
            Some(merges::Order::Leave) => Ask::new("Discard your changes?", "Go on")
                .text("They are not saved yet")
                .button("Discard", Answer::Discard),
            None => return self.interaction.focus = None,
        };
        self.ask(shared, ask);
        self.interaction.focus = None;
    }

    pub(super) fn merges_key(&mut self, shared: &mut Shared, key: Key) {
        let act = match key {
            Key::Tab(backwards) => return self.interaction.move_focus(backwards),
            Key::Fullscreen => return self.actions.push(Action::ToggleFullscreen),
            Key::Escape if self.interaction.focus.is_some() => {
                self.interaction.focus = None;
                return;
            }
            Key::Escape => merges::Act::Close,
            Key::Enter | Key::Space => {
                if let Some(id) = self.interaction.focus {
                    self.interaction.clicked = Some(id);
                    self.interaction.pointer = None;
                }
                return;
            }
            Key::Left | Key::Right => merges::Act::Turn(key == Key::Right),
            Key::Up | Key::Down => merges::Act::Page(key == Key::Down),
            Key::Undo => merges::Act::Undo,
            _ => return,
        };
        self.merges_act(shared, act);
    }

    pub(crate) fn compared(&mut self, shared: &Shared, compared: &Arc<Compared>) {
        if let Some(own) = &mut self.resolving {
            own.compared(compared, &shared.gpu, &shared.photos.shrinker);
        }
    }

    pub(super) fn resolve_act(&mut self, shared: &Shared, act: resolve::Act) {
        let Some(own) = &mut self.resolving else {
            return;
        };
        if let Some((photos, same)) = own.act(act) {
            shared.engine.tell_same(photos, Some(same));
        }
        self.interaction.focus = None;
    }

    pub(super) fn resolve_key(&mut self, shared: &Shared, key: Key) {
        let act = match key {
            Key::Tab(backwards) => return self.interaction.move_focus(backwards),
            Key::Fullscreen => return self.actions.push(Action::ToggleFullscreen),
            Key::Escape if self.interaction.focus.is_some() => {
                self.interaction.focus = None;
                return;
            }
            Key::Escape => resolve::Act::Close,
            Key::Enter | Key::Space => {
                // Only what was chosen with Tab. There is no usual answer.
                if let Some(id) = self.interaction.focus {
                    self.interaction.clicked = Some(id);
                    self.interaction.pointer = None;
                }
                return;
            }
            Key::Left | Key::Right => resolve::Act::Turn(key == Key::Right),
            Key::Up | Key::Down => resolve::Act::Tell(key == Key::Up),
            _ => return,
        };
        self.resolve_act(shared, act);
    }

    /// Something is in front of the whole canvas.
    pub(super) fn is_covered(&self) -> bool {
        let map = self.atlas.is_some() || self.sorter.is_some() || self.resolving.is_some();
        let map = map || self.merges.is_some() || self.people.is_some() || self.groups.is_some();
        let map = map || self.trips.is_some();
        self.review.is_some() || self.editor.is_some() || self.show.is_some() || map
    }

    /// Goes through photos one at a time, beginning with one of them.
    pub(super) fn open_sorter(&mut self, source: slideshow::Source, first: Option<PhotoId>) {
        let sorter = Sorter::new(source, &self.scene, first);
        if sorter.is_empty() {
            return self.show_message("There are no photos to sort".into());
        }
        self.close_panels();
        self.close_menu();
        self.close_picker();
        self.interaction.focus = None;
        self.sorter = Some(sorter);
    }

    pub(super) fn open_usual_sorter(&mut self) {
        let source = match self.choosing.len() {
            0 | 1 => slideshow::Source::All,
            _ => slideshow::Source::Some(self.choosing.photos()),
        };
        let first = self.subject().map(|index| self.scene.photo_id(index));
        self.open_sorter(source, first);
    }

    /// The photo that a decision is about now.
    pub fn sorting(&self) -> Option<PhotoId> {
        self.sorter.as_ref()?.current()
    }

    pub(super) fn sorter(&mut self) -> Option<&mut Sorter> {
        let sorter = self.sorter.as_mut();
        sorter.filter(|sorter| sorter.is_open())
    }

    /// Without what a phone covers.
    pub(super) fn inside(&self) -> Rect {
        let [left, top, right, below] = self.insets;
        let [w, h] = self.size;
        Rect::new(left, top, w - left - right, h - top - below)
    }

    pub(super) fn sort_act(&mut self, shared: &mut Shared, act: sorting::Act) {
        let scene = self.scene.clone();
        let Some(sorter) = &mut self.sorter else {
            return;
        };
        match act {
            sorting::Act::Close => {
                sorter.close();
                self.interaction.focus = None;
            }
            sorting::Act::Flag(photo, picked) => {
                let value = if picked {
                    fields::PICKED
                } else {
                    fields::REJECTED
                };
                shared.engine.assign(vec![photo], fields::FLAG, value);
                sorter.decide(&scene, [0.0, if picked { -1.0 } else { 1.0 }]);
            }
            sorting::Act::Stars(photo, 0) => {
                shared.engine.clear(vec![photo], fields::RATING);
            }
            sorting::Act::Stars(photo, stars) => {
                let value = "★".repeat(stars.into());
                shared.engine.assign(vec![photo], "Rating", &value);
                sorter.decide(&scene, [0.0, -1.0]);
            }
            sorting::Act::Group(photo, name) => {
                let known = scene.snapshot.fields.field(fields::GROUP);
                let field = known.map_or("Group", |field| &field.name);
                shared.engine.assign(vec![photo], field, &name);
                sorter.grouped(&scene, &name);
                super::remember_given(shared, field, &[name]);
            }
            sorting::Act::AskGroup(photo) => {
                let title = "Add photo to a group".into();
                let photo = InPhotos::new(vec![photo], false);
                self.pick(Purpose::Assign(photo), title, String::new());
            }
            sorting::Act::Undo => shared.engine.undo(),
            sorting::Act::Show(photos, title) => {
                let view = View {
                    title,
                    photos,
                    value: None,
                    criteria: Vec::new(),
                };
                self.open_view(shared, view, false);
            }
        }
    }

    pub(super) fn sort_key(&mut self, shared: &mut Shared, key: Key) {
        let (scene, inside, s) = (self.scene.clone(), self.inside(), self.scale);
        let Some(sorter) = &mut self.sorter else {
            return;
        };
        let act = match key {
            Key::Tab(backwards) => {
                self.interaction.move_focus(backwards);
                None
            }
            Key::Enter | Key::Space if self.interaction.focus.is_some() => {
                self.interaction.clicked = self.interaction.focus;
                self.interaction.pointer = None;
                None
            }
            Key::Escape if self.interaction.focus.is_some() => {
                self.interaction.focus = None;
                None
            }
            Key::Escape => sorter.escape(),
            Key::Sort => Some(sorting::Act::Close),
            Key::Flag(picked) => sorter.flag(picked),
            Key::Up => sorter.flag(true),
            Key::Down => sorter.flag(false),
            Key::Digit(number) => sorter.number(number),
            Key::AddToGroup => sorter.current().map(sorting::Act::AskGroup),
            Key::Undo => sorter.undo(),
            Key::Left | Key::Right | Key::Backspace => {
                sorter.turn(&scene, key == Key::Right);
                None
            }
            Key::Enter | Key::Space => {
                sorter.toggle_zoom(&scene, inside, s, None);
                None
            }
            Key::Plus | Key::Minus => {
                let factor = if key == Key::Plus { 1.6 } else { 1.0 / 1.6 };
                sorter.zoom_by(&scene, inside, s, inside.center(), factor);
                None
            }
            Key::Home => {
                sorter.show_all();
                None
            }
            Key::Fullscreen => {
                self.actions.push(Action::ToggleFullscreen);
                None
            }
            _ => None,
        };
        if let Some(act) = act {
            self.sort_act(shared, act);
        }
    }

    pub(super) fn sort_gesture(&mut self, gesture: Gesture) -> Option<sorting::Act> {
        let (scene, inside, s) = (self.scene.clone(), self.inside(), self.scale);
        let sorter = self.sorter.as_mut()?;
        match gesture {
            Gesture::Pan(dx, dy) => sorter.pan(&scene, inside, s, [dx, dy]),
            Gesture::Zoom(at, factor) => sorter.zoom_by(&scene, inside, s, at, factor),
            Gesture::DoubleTap(at) => sorter.toggle_zoom(&scene, inside, s, Some(at)),
            Gesture::Fling(vx, vy) => return sorter.swipe(&scene, [vx, vy], s),
            Gesture::Touch | Gesture::Tap(_) | Gesture::LongPress(_) | Gesture::Twist(..) => {}
        }
        None
    }

    /// Shows where the photos of the window were taken, beginning with one of them.
    pub(super) fn open_map(&mut self, shared: &mut Shared, first: Option<PhotoId>) {
        self.close_panels();
        self.close_menu();
        self.close_picker();
        self.interaction.focus = None;
        self.atlas = Some(Atlas::new(first, self.size, self.scale));
        shared.want_world();
    }

    pub(super) fn open_map_at_photo(&mut self, shared: &mut Shared) {
        let photo = self.subject().map(|index| self.scene.photo_id(index));
        self.open_map(shared, photo);
    }

    pub(crate) fn pins_found(&mut self, pins: Arc<memories_engine::Pins>) {
        if let Some(atlas) = &mut self.atlas {
            atlas.located(pins);
        }
    }

    /// The map, if it is open and nothing is in front of it.
    pub(super) fn map(&mut self) -> Option<&mut Atlas> {
        let atlas = self.atlas.as_mut().filter(|atlas| atlas.is_open())?;
        self.show.is_none().then_some(atlas)
    }

    /// For tests: each place on the map with the number of its photos.
    pub fn map_pins(&self) -> Option<Vec<(Rect, usize)>> {
        self.atlas.as_ref().map(Atlas::pins)
    }

    /// For tests: the photos of the chosen place, and how much of the world is in the window.
    pub fn map_chosen(&self) -> Option<&[PhotoId]> {
        self.atlas.as_ref()?.chosen()
    }

    pub fn map_width(&self) -> f64 {
        self.atlas.as_ref().map_or(0.0, Atlas::width)
    }

    pub(super) fn map_act(&mut self, shared: &mut Shared, act: atlas::Act) {
        match act {
            atlas::Act::Close => {
                if let Some(atlas) = &mut self.atlas {
                    atlas.close();
                }
                self.interaction.focus = None;
            }
            atlas::Act::Show(photos, title) => {
                let view = View {
                    title,
                    photos,
                    value: None,
                    criteria: Vec::new(),
                };
                self.open_view(shared, view, false);
            }
            atlas::Act::Slides(photos) => {
                self.start_show(shared, slideshow::Source::Some(photos), None);
            }
        }
    }

    pub(super) fn map_key(&mut self, shared: &mut Shared, key: Key) {
        let step = 0.25 * self.size[0].min(self.size[1]);
        let Some(atlas) = &mut self.atlas else { return };
        let act = match key {
            Key::Tab(backwards) => {
                self.interaction.move_focus(backwards);
                None
            }
            Key::Enter | Key::Space if self.interaction.focus.is_some() => {
                self.interaction.clicked = self.interaction.focus;
                self.interaction.pointer = None;
                None
            }
            Key::Enter => atlas.enter(),
            Key::Escape => atlas.escape(),
            Key::Map => Some(atlas::Act::Close),
            Key::Fullscreen => {
                self.actions.push(Action::ToggleFullscreen);
                None
            }
            Key::Slides => match atlas.enter() {
                Some(atlas::Act::Show(photos, _)) => Some(atlas::Act::Slides(photos)),
                _ => None,
            },
            _ => {
                match key {
                    Key::Left | Key::Right => atlas.turn(key == Key::Right),
                    Key::Up => atlas.glide(0.0, -step),
                    Key::Down => atlas.glide(0.0, step),
                    Key::Plus => atlas.zoom_by_key(1.8),
                    Key::Minus => atlas.zoom_by_key(1.0 / 1.8),
                    Key::Home => atlas.show_all(),
                    _ => {}
                }
                None
            }
        };
        if let Some(act) = act {
            self.map_act(shared, act);
        }
    }
}
