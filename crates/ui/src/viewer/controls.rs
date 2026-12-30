//! Draws the controls and does what they say.

use super::*;
use crate::shared::Absence;

impl Viewer {
    pub(super) fn use_tool(&mut self, shared: &mut Shared, tool: Tool) {
        // Also what is chosen there closes them.
        let ways_open = std::mem::take(&mut self.ways_open);
        match tool {
            // Phones keep all photos in one place already.
            Tool::AddFolder if cfg!(any(target_os = "android", target_os = "ios")) => {
                self.actions.push(Action::PickFolder(None));
            }
            Tool::AddFolder => self.open_importing(shared),
            Tool::Slides => self.start_usual_show(shared),
            Tool::Random => self.open_random(None),
            Tool::Map => self.open_map_at_photo(shared),
            Tool::Sort => self.open_usual_sorter(),
            Tool::ShowAll => {
                (self.focused, self.selected) = (None, None);
                self.camera.show_all();
                self.camera.turn_upright();
            }
            Tool::Search => self.open_search(),
            Tool::Choose => {
                self.close_menu();
                self.ways_open = !ways_open;
            }
            Tool::Way(way) if self.choosing.active && self.choosing.way == way => {
                self.choosing.stop();
            }
            Tool::Way(way) => {
                (self.choosing.way, self.choosing.active) = (way, true);
                let mut new = shared.preferences.clone();
                new.choosing = way.name().into();
                shared.set_preferences(new);
            }
            Tool::Minus => {
                if !self.choosing.active {
                    self.start_choosing(shared);
                }
                self.choosing.minus = !self.choosing.minus;
            }
            Tool::People => self.open_people(shared, None),
            Tool::ChooseAll => self.choose_all(),
            Tool::Invert => self.choosing.invert(&self.scene),
            Tool::Chosen(at) => {
                if let Some(index) = self.first_chosen() {
                    self.open_menu_for_chosen(at, index);
                }
            }
            Tool::LeaveSearch => self.search_for(shared, ""),
            Tool::SearchFor(text) => self.search_for(shared, &text),
            Tool::LeaveDuplicates => shared.engine.show_all_photos(),
            Tool::Review => self.open_review(shared, None),
            Tool::Resolve => self.open_resolving(),
            Tool::Help => self.toggle_help(),
            Tool::Settings => self.toggle_settings(),
            Tool::More(at) => {
                self.close_panels();
                let (usual, random) = (shared.place.is_some(), self.random_before().is_some());
                self.menu = Some(Menu::of_program(at, usual, random, &shared.recent));
            }
        }
    }

    /// As it is typed, or as it is shown.
    fn search_text(&self) -> String {
        let picker = self.picker.as_ref().filter(|picker| picker.is_search());
        let text = picker.map_or(&self.scene.search, |picker| &picker.text);
        text.trim().to_owned()
    }

    /// In the way of the last time.
    pub(super) fn start_choosing(&mut self, shared: &Shared) {
        self.choosing.way = Way::from_name(&shared.preferences.choosing);
        self.choosing.active = true;
        self.ways_open = false;
    }

    pub(super) fn draw_controls(&mut self, shared: &mut Shared) {
        let theme = shared.theme();
        let (s, [w, h]) = (self.scale, self.size);
        // Every frame needs it, and it takes a look at all keywords.
        let subject = self.fills().or(self.subject());
        if self.described.as_ref().map(|(index, _)| *index) != subject {
            self.described = subject.map(|index| (index, self.photo_text(index)));
        }
        let about_photo = self.sight_of_photo_text();
        let photo_text = self.described.as_ref().map(|(_, text)| text.clone());
        let failed = shared.fatal.is_some();
        // An empty library, not one that is still being read.
        let empty = shared.is_ready() && shared.folders().is_empty();
        let column = self.column(shared);
        let library = shared.library_folder().to_owned();
        let known = if self.setup && !empty {
            setup_lines(shared, &self.scene.snapshot)
        } else {
            Vec::new()
        };
        let setup = !known.is_empty();
        let asked = Prompt::ALL.map(|prompt| shared.asks(prompt));
        let recording = shared.is_recording();
        let has_timeline = self.has_timeline(shared);
        self.interaction.window = self.size;
        let changed = self.open_changed();
        let editable = self.focused.filter(|index| {
            *index < self.scene.base.len() && !self.scene.is_video(*index) && !self.choosing.is_on()
        });
        let turn = self.camera.turn() as f32;
        let mut ui = Widgets::new(
            &mut self.shapes,
            &mut shared.text,
            &mut self.interaction,
            &theme,
            s,
        );
        let (margin, target) = (12.0 * s, TARGET * s);
        let mut pick = false;
        let mut silence = Vec::new();
        let [left, top, right, below] = self.insets;
        let bar = ease(self.tabs.shown) * TAB_BAR * s;
        let strip = self.timeline.height(s);
        let bottom = below + bar + strip;
        let main = self.id == MAIN_VIEW;
        let single = !main && self.scene.base.len() == 1;
        if let Some(absence) = &shared.absence {
            // There is nothing else to do without a library.
            let inside = Rect::new(left, top, w - left - right, h - top - below);
            let start = {
                let news = self.message.as_ref().map(|(text, _)| text.as_str());
                let usual = shared.place.is_some();
                welcome::draw_absence(&mut ui, inside, absence, news, usual, &shared.recent)
            };
            ui.finish();
            if start == Some(Start::Close) {
                shared.set_absence(Some(Absence::Closed));
            }
            let recent = |i: usize| shared.recent.get(i).cloned();
            self.actions.extend(start.and_then(|start| match start {
                Start::Recent(i) => recent(i).map(Action::OpenRecent),
                Start::Place => Some(Action::PickPlace),
                Start::Open => Some(Action::OpenLibrary { new_window: false }),
                Start::Again => Some(Action::FindPlace),
                Start::New => Some(Action::NewPlace),
                _ => None,
            }));
            return;
        }
        if let Some(own) = &mut self.review {
            let window = Rect::new(0.0, 0.0, w, h);
            if own.covers() {
                // Nothing behind it is drawn at all then.
                ui.shapes.clear();
            }
            ui.inert = !own.is_open();
            ui.shapes.effect(Effect {
                origin: window.center(),
                scale: 1.0,
                opacity: own.shown(),
                turn: 0.0,
            });
            ui.shapes.rounded(window, 0.0, theme.outside);
            let inside = Rect::new(left, top, w - left - right, h - top - below);
            let act = own.draw(&mut ui, window, inside, &shared.progress);
            ui.shapes.effect(Effect::NONE);
            ui.inert = false;
            self.review_shapes = ui.shapes.list.len() as u32;
            // The question is all that can be in front of it.
            let dialog = self.dialog.as_mut();
            let answer = dialog.and_then(|dialog| dialog.draw(&mut ui, window, inside));
            ui.finish();
            if let Some(answer) = answer {
                self.answer(shared, answer);
            }
            if let Some(act) = act {
                self.review_act(shared, act);
            }
            return;
        }
        if let Some(own) = &mut self.resolving {
            let window = Rect::new(0.0, 0.0, w, h);
            if own.covers() {
                ui.shapes.clear();
            }
            ui.inert = !own.is_open();
            ui.shapes.effect(Effect {
                origin: window.center(),
                scale: 1.0,
                opacity: own.shown(),
                turn: 0.0,
            });
            ui.shapes.rounded(window, 0.0, theme.outside);
            let inside = Rect::new(left, top, w - left - right, h - top - below);
            let act = own.draw(&mut ui, &self.scene, window, inside);
            ui.shapes.effect(Effect::NONE);
            ui.inert = false;
            self.review_shapes = ui.shapes.list.len() as u32;
            ui.finish();
            if let Some(act) = act {
                self.resolve_act(shared, act);
            }
            return;
        }
        if let Some(own) = &mut self.merges {
            let window = Rect::new(0.0, 0.0, w, h);
            if own.covers() {
                ui.shapes.clear();
            }
            ui.inert = !own.is_open();
            ui.shapes.effect(Effect {
                origin: window.center(),
                scale: 1.0,
                opacity: own.shown(),
                turn: 0.0,
            });
            ui.shapes.rounded(window, 0.0, theme.outside);
            let inside = Rect::new(left, top, w - left - right, h - top - below);
            let act = own.draw(&mut ui, &self.scene, window, inside);
            ui.shapes.effect(Effect::NONE);
            ui.inert = false;
            self.review_shapes = ui.shapes.list.len() as u32;
            // The question is all that can be in front of it.
            let dialog = self.dialog.as_mut();
            let answer = dialog.and_then(|dialog| dialog.draw(&mut ui, window, inside));
            ui.finish();
            if let Some(answer) = answer {
                self.answer(shared, answer);
            }
            if let Some(act) = act {
                self.merges_act(shared, act);
            }
            return;
        }
        if let Some(own) = &mut self.groups {
            let window = Rect::new(0.0, 0.0, w, h);
            if own.covers() {
                ui.shapes.clear();
            }
            ui.inert = !own.is_open();
            ui.shapes.effect(Effect {
                origin: window.center(),
                scale: 1.0,
                opacity: own.shown(),
                turn: 0.0,
            });
            ui.shapes.rounded(window, 0.0, theme.outside);
            let inside = Rect::new(left, top, w - left - right, h - top - below);
            let act = own.draw(&mut ui, window, inside);
            ui.shapes.effect(Effect::NONE);
            ui.inert = false;
            self.review_shapes = ui.shapes.list.len() as u32;
            // Questions about one of them are in front of it.
            let known = &self.scene.snapshot.fields;
            let picker = self.picker.as_mut();
            let answer = picker.and_then(|picker| picker.draw(&mut ui, inside, known));
            let dialog = self.dialog.as_mut();
            let other = dialog.and_then(|dialog| dialog.draw(&mut ui, window, inside));
            ui.finish();
            let summoned = self.picker.as_mut().is_some_and(Picker::take_summon);
            let groups = self.groups.as_mut();
            if groups.is_some_and(|own| own.filter.take_summon()) || summoned {
                self.actions.push(Action::ShowKeyboard);
            }
            if let Some(answer) = answer.or(other) {
                self.answer(shared, answer);
            }
            if let Some(act) = act {
                self.groups_act(shared, act);
            }
            return;
        }
        if let Some(own) = &mut self.trips {
            let window = Rect::new(0.0, 0.0, w, h);
            if own.covers() {
                ui.shapes.clear();
            }
            ui.inert = !own.is_open();
            ui.shapes.effect(Effect {
                origin: window.center(),
                scale: 1.0,
                opacity: own.shown(),
                turn: 0.0,
            });
            ui.shapes.rounded(window, 0.0, theme.outside);
            let inside = Rect::new(left, top, w - left - right, h - top - below);
            let act = own.draw(&mut ui, window, inside);
            ui.shapes.effect(Effect::NONE);
            ui.inert = false;
            self.review_shapes = ui.shapes.list.len() as u32;
            // Questions about a trip are in front of it.
            let known = &self.scene.snapshot.fields;
            let picker = self.picker.as_mut();
            let answer = picker.and_then(|picker| picker.draw(&mut ui, inside, known));
            let dialog = self.dialog.as_mut();
            let other = dialog.and_then(|dialog| dialog.draw(&mut ui, window, inside));
            ui.finish();
            if self.picker.as_mut().is_some_and(Picker::take_summon) {
                self.actions.push(Action::ShowKeyboard);
            }
            if let Some(answer) = answer.or(other) {
                self.answer(shared, answer);
            }
            if let Some(act) = act {
                self.trips_act(shared, act);
            }
            return;
        }
        if let Some(own) = &mut self.people {
            own.model.clone_from(&shared.face_model);
            own.model_size = face_model(&shared.preferences.face_model).bytes;
            let window = Rect::new(0.0, 0.0, w, h);
            if own.covers() {
                ui.shapes.clear();
            }
            ui.inert = !own.is_open();
            ui.shapes.effect(Effect {
                origin: window.center(),
                scale: 1.0,
                opacity: own.opacity(),
                turn: 0.0,
            });
            ui.shapes.rounded(window, 0.0, theme.outside);
            let inside = Rect::new(left, top, w - left - right, h - top - below);
            let act = own.draw(&mut ui, &self.scene, window, inside);
            ui.shapes.effect(Effect::NONE);
            ui.inert = false;
            self.review_shapes = ui.shapes.list.len() as u32;
            // The question for a name, and whether two become one, are in front of it.
            let known = &self.scene.snapshot.fields;
            let picker = self.picker.as_mut();
            let answer = picker.and_then(|picker| picker.draw(&mut ui, inside, known));
            let dialog = self.dialog.as_mut();
            let other = dialog.and_then(|dialog| dialog.draw(&mut ui, window, inside));
            ui.finish();
            if let Some(answer) = answer.or(other) {
                self.answer(shared, answer);
            }
            if let Some(act) = act {
                self.people_act(shared, act);
            }
            return;
        }
        if let Some(own) = &mut self.show {
            let window = Rect::new(0.0, 0.0, w, h);
            if own.covers() {
                ui.shapes.clear();
            }
            let black = [0.0, 0.0, 0.0, own.shown()];
            ui.shapes.rounded(window, 0.0, black);
            self.review_shapes = ui.shapes.list.len() as u32;
            let inside = Rect::new(left, top, w - left - right, h - top - below);
            let wish = own.draw(&mut ui, inside);
            let paused = own.paused;
            ui.inert = false;
            // The answer to what was chosen in the menu.
            if let Some((text, _)) = &self.message {
                let wide = ui.text.width(text, 14.0 * s).min(inside.w - 4.0 * target);
                let high = 40.0 * s;
                let x = inside.x + (inside.w - wide) / 2.0;
                let y = inside.y + margin;
                let rect = Rect::new(x - 16.0 * s, y, wide + 32.0 * s, high);
                ui.surface(rect, high / 2.0 / s);
                ui.label(text, x, y + high / 2.0, wide + 1.0, 14.0, 1.0);
            }
            // The menu and its questions are in front of it.
            let menu = self.menu.as_mut();
            let choice = menu.and_then(|menu| menu.draw(&mut ui, inside));
            let metadata = self.metadata.as_mut();
            let line =
                metadata.and_then(|own| own.draw(&mut ui, window, inside, &self.scene.snapshot));
            let known = &self.scene.snapshot.fields;
            let picker = self.picker.as_mut();
            let answer = picker.and_then(|picker| picker.draw(&mut ui, inside, known));
            let mut switched = false;
            let answer = match &mut self.dialog {
                Some(dialog) => {
                    let before = dialog.switches();
                    let other = dialog.draw(&mut ui, window, inside);
                    switched = dialog.switches() != before;
                    other.or(answer)
                }
                None => answer,
            };
            ui.finish();
            if self.strip && paused {
                // It stays, and can be moved and enlarged like any other.
                self.end_show();
            }
            if switched {
                self.renew_dialog(shared);
            }
            if let Some(answer) = answer {
                self.answer(shared, answer);
            }
            if let Some(line) = line {
                self.edit_line(line);
            }
            if self.picker.as_mut().is_some_and(Picker::take_summon) {
                self.actions.push(Action::ShowKeyboard);
            }
            if let Some(choice) = choice {
                self.close_menu();
                self.choose(shared, choice);
            }
            if let Some(wish) = wish {
                self.show_wish(shared, wish);
            }
            return;
        }
        if let Some(own) = &mut self.sorter {
            let window = Rect::new(0.0, 0.0, w, h);
            if own.covers() {
                ui.shapes.clear();
            }
            ui.inert = !own.is_open();
            let back = alpha(theme.outside, own.shown());
            ui.shapes.rounded(window, 0.0, back);
            self.review_shapes = ui.shapes.list.len() as u32;
            let inside = Rect::new(left, top, w - left - right, h - top - below);
            let act = own.draw(&mut ui, &self.scene, inside);
            ui.inert = false;
            // The question for a group is all that can be in front of it.
            let known = &self.scene.snapshot.fields;
            let picker = self.picker.as_mut();
            let answer = picker.and_then(|picker| picker.draw(&mut ui, inside, known));
            ui.finish();
            if let Some(answer) = answer {
                self.answer(shared, answer);
            }
            if let Some(act) = act {
                self.sort_act(shared, act);
            }
            return;
        }
        if let Some(own) = &mut self.atlas {
            let window = Rect::new(0.0, 0.0, w, h);
            let world = shared.world.as_ref();
            ui.inert = !own.is_open();
            let mut cover = own.shown();
            if own.covers() {
                ui.shapes.clear();
                // What is below everything else, the map, comes out from under it.
                cover = 1.0 - own.arrived();
            }
            let back = alpha(theme.outside, cover);
            ui.shapes.rounded(window, 0.0, back);
            if let Some(world) = world.filter(|_| own.covers()) {
                own.draw_names(&mut ui, world);
            }
            self.review_shapes = ui.shapes.list.len() as u32;
            let inside = Rect::new(left, top, w - left - right, h - top - below);
            let act = own.draw(&mut ui, world, inside);
            ui.inert = false;
            ui.finish();
            if let Some(act) = act {
                self.map_act(shared, act);
            }
            return;
        }
        if let Some(own) = &mut self.editor {
            let window = Rect::new(0.0, 0.0, w, h);
            if own.covers() {
                ui.shapes.clear();
            }
            ui.inert = !own.is_open();
            let effect = Effect {
                origin: window.center(),
                scale: 1.0,
                opacity: own.shown(),
                turn: 0.0,
            };
            ui.shapes.effect(effect);
            ui.shapes.rounded(window, 0.0, theme.outside);
            // The photo comes here, and everything else above it.
            self.review_shapes = ui.shapes.list.len() as u32;
            let inside = Rect::new(left, top, w - left - right, h - top - below);
            let verdict = own.draw(&mut ui, window, inside);
            ui.shapes.effect(Effect::NONE);
            ui.inert = false;
            let dialog = self.dialog.as_mut();
            let answer = dialog.and_then(|dialog| dialog.draw(&mut ui, window, inside));
            ui.finish();
            if let Some(answer) = answer {
                self.answer(shared, answer);
            }
            if let Some(verdict) = verdict {
                self.end_editing(shared, verdict);
            }
            return;
        }
        if setup {
            // Nothing behind it can be reached.
            ui.surface(Rect::new(0.0, 0.0, w, h), 0.0);
        }
        if bar > 0.0 {
            let area = Rect::new(0.0, h - below - bar, w, below + bar);
            let action = self.tabs.draw(&mut ui, area, [left, right]);
            self.actions.extend(action);
        }
        let inside = Rect::new(left, top, w - left - right, h - top - bottom);
        // What is at the left makes room for the buttons if they are there.
        let toolbar = Toolbar {
            column,
            main,
            single,
            setup,
            empty,
            choosing: self.choosing.is_on().then(|| self.choosing.len()),
            way: self.choosing.active.then_some(self.choosing.way),
            usual_way: match self.choosing.active {
                true => self.choosing.way,
                false => Way::from_name(&shared.preferences.choosing),
            },
            ways: self.ways_open,
            minus: self.choosing.minus,
            grown: ease(self.ways_shown),
            people: shared.preferences.people,
            help: self.help.is_open(),
            search: Some(self.scene.search.trim()).filter(|text| main && !text.is_empty()),
            found: self.scene.layout.groups.first().map_or(0, |all| all.count),
            terms: &self.terms,
            possible: match self.scene.duplicates {
                true => resolve::open_questions(&self.scene),
                false => 0,
            },
            duplicates: (self.scene.duplicates)
                .then(|| self.scene.layout.groups.len().saturating_sub(1)),
            clear: self.veil.clear(),
            faint: self.veil.clear().max(workers::FAINT),
            finding: self.finder.drawer.open,
            panel_open: self.panel.is_open(),
            // Turns slowly, like the cloud.
            angle: (self.clock * 0.15 % std::f64::consts::TAU) as f32,
        };
        let (tool, lines) = toolbar.draw(&mut ui, inside);
        self.veil.rect = lines;
        // The question about new files needs the same place.
        if main && !failed && (empty || setup) && self.arrival.is_none() {
            let first = top + 2.0 * margin + target;
            let room = h - bottom - margin - first;
            let area = Rect::new(left, first, w - left - right, room);
            // Phones keep all photos in one place already.
            let import = !cfg!(any(target_os = "android", target_os = "ios"));
            let start = match self.promised {
                true => welcome::draw(&mut ui, area, import, shared.place.as_deref(), &known),
                false => {
                    self.promised = promise::draw(&mut ui, area, &mut self.promise_page);
                    None
                }
            };
            match start {
                None => {}
                Some(Start::Folder) => pick = true,
                Some(Start::Import) => self.actions.push(Action::PickImport),
                Some(Start::Lightroom) => self.actions.push(Action::PickLightroom),
                Some(Start::Done) => self.setup = false,
                Some(Start::Place) => self.actions.push(Action::PickPlace),
                Some(Start::Open) => {
                    self.actions.push(Action::OpenLibrary { new_window: false });
                }
                Some(Start::Again | Start::New | Start::Close | Start::Recent(_)) => {}
            }
        }

        // What there is, while all of it can be seen. The rest at the bottom makes room.
        // Beside the settings, unless they take nearly the whole window.
        let end = self.panel.rect([w, h], s).x.min(w - right) - margin;
        let from = |start: f32| {
            let (beside, whole) = (end - start, w - right - margin - start);
            [start, if beside > whole / 3.0 { beside } else { whole }]
        };
        let [x, wide] = from(left + column + margin);
        let area = Rect::new(x, top, wide, h - top - bottom - margin);
        self.library.draw(&mut ui, area, &self.scene.numbers);
        let [x, wide] = from(left + margin);
        let row = Rect::new(x, h - bottom, wide, strip);
        let act = self.timeline.draw(&mut ui, row, &self.scene);

        // One line at the bottom: errors first, then messages, then the photo. What is known of
        // the photo is only there while that is about as large as a thumbnail.
        let message = self.message.as_ref().map(|(text, _)| text.clone());
        let line = shared
            .fatal
            .clone()
            .or(message)
            .or(photo_text.filter(|_| !setup && !is_gone(about_photo)));
        let (fatal, message_shown) = (shared.fatal.is_some(), self.message.is_some());
        let can_copy = line.is_some() && (fatal || message_shown);
        let fails = fatal || message_shown && self.message_fails;
        let mut line_at = Vec::new();
        // The controls of a window for photos are below all else, and that makes room.
        let strip = self.strip_shown;
        let raised = if strip > 0.0 {
            slideshow::STRIP * s
        } else {
            0.0
        };
        let press = slideshow::draw_strip(
            &mut ui,
            Rect::new(left, top, w - left - right, h - top - bottom),
            slideshow::Strip {
                opacity: ease(strip),
                playing: false,
                shuffled: shared.preferences.slides.shuffled,
                seconds: shared.preferences.slides.seconds,
                alone: self.scene.base.len() < 2,
            },
        );
        let bottom = bottom + raised;
        self.photo_veil.rect = None;
        let crowded = line.is_some() && w < 1000.0 * s;
        if let Some(text) = line {
            let padding = 16.0 * s;
            let copy = if can_copy { target } else { 0.0 };
            let width = ui
                .text
                .width(&text, 14.0 * s)
                .min(w - left - right - 2.0 * (margin + padding) - copy);
            let whole = width + 2.0 * padding + copy;
            let x = (w - whole) / 2.0;
            let up = self.library.lift([x, x + whole], 8.0 * s);
            let high = if can_copy { target } else { 40.0 * s };
            let rect = Rect::new(x, h - bottom - margin - high - up, whole, high);
            if !can_copy {
                self.photo_veil.rect = Some(rect);
                ui.shapes.effect(faded(about_photo));
            }
            ui.surface(rect, high / 2.0 / s);
            if fails {
                let (clear, red) = (alpha(theme.surface, 0.0), theme.alarm());
                ui.shapes.bordered(rect, high / 2.0, clear, 1.5 * s, red);
            }
            if can_copy {
                let done = self.now < self.message_copied;
                let icon = if done { Icon::Check } else { Icon::Copy };
                let button = Rect::new(rect.x + rect.w - copy - 4.0 * s, rect.y, target, target);
                if ui.plain_button(COPY_MESSAGE, button, icon) {
                    self.message_copied = self.now + crate::notices::COPIED;
                    self.actions.push(Action::Copy(text.clone()));
                }
            }
            line_at.push(rect);
            ui.label(
                &text,
                rect.x + padding,
                rect.center()[1],
                width + 1.0,
                14.0,
                1.0,
            );
            ui.shapes.effect(Effect::NONE);
        }

        let mut lines = line_at;
        if main {
            // Below the gear, and beside the settings while there is room.
            let end = self.panel.rect([w, h], s).x.min(w - right) - margin;
            let first = top + margin + target + 8.0 * s;
            let last = h - bottom - 2.0 * margin - 40.0 * s;
            let start = left + column + margin;
            let area = Rect::new(start, first, end - start, last - first);
            let line = (crate::workers::WIDTH * s).min(end - start);
            let up = if crowded { 48.0 * s } else { 0.0 }
                + self.library.lift([start, start + line], 8.0 * s);
            let corner = [start, h - bottom - margin - up];
            let room = [end - start, corner[1] - first];
            lines.extend(shared.notices.workers.draw(&mut ui, corner, room));
            silence = shared.notices.draw(&mut ui, area);
            self.actions
                .extend(shared.notices.take_copy().map(Action::Copy));
        }
        let on = shared.overlay.is_on();
        self.overlay = on.then(|| {
            // Above the line with the text of the photo, and below the buttons.
            let first = top + margin + target + 8.0 * s;
            let last = h - bottom - 2.0 * margin - 40.0 * s;
            let start = left + column + margin;
            let area = Rect::new(start, first, w - right - margin - start, last - first);
            let mut originals = shared.photos.originals();
            originals.held += shared.pairs.bytes();
            shared.overlay.draw(&mut ui, area, originals)
        });
        self.panel.overlay = on;
        let mut chosen = None;
        let mut wish = None;
        let mut original = None;
        let mut edit = None;
        let mut turn_back = false;
        let (mut regrid, mut retime, mut recolor) = (false, false, false);
        let mut keyed = None;
        let by_group = shared.preferences.group_colors;
        let grid = shared.preferences.grid;
        if !setup {
            let last = h - bottom - 2.0 * margin - 40.0 * s;
            let area = Rect::new(left, top, w - left - right, last - top);
            let mut taken = self.corners.clone();
            taken.extend(self.overlay);
            taken.extend(lines);
            taken.push(self.library.rect());
            // In the lower right corner: what changes how the library looks, what can be done with
            // the open photo, and the compass as long as the view is turned. From there they go up
            // in a high window, and to the left in a wide one.
            let tall = h > w;
            let next = |corner: &mut Rect| match tall {
                true => corner.y -= target + 8.0 * s,
                false => corner.x -= target + 8.0 * s,
            };
            let side = self.panel.rect([w, h], s).x.min(w - right) - margin - target;
            // The grid, the colors and the timeline beside each other.
            let row = if tall {
                side
            } else {
                side - 2.0 * (target + 8.0 * s)
            };
            let up = if crowded { 48.0 * s } else { 0.0 }
                + self.library.lift([row, side + target], 8.0 * s);
            let mut corner = Rect::new(side, h - bottom - margin - target - up, target, target);
            if side > left + 3.0 * target {
                if editable.is_some() && self.show.is_none() {
                    if ui.icon_button(EDIT_PHOTO, corner, Icon::Crop) {
                        edit = editable;
                    }
                    taken.push(corner);
                    next(&mut corner);
                }
                // Not in front of an open photo.
                if !empty && !single && self.focused.is_none() && self.show.is_none() {
                    let icon = if grid { Icon::Cloud } else { Icon::Grid };
                    regrid = ui
                        .called(&toolbar::named(GRID))
                        .icon_button(GRID, corner, icon);
                    taken.push(corner);
                    next(&mut corner);
                    recolor = ui.called(&toolbar::named(GROUP_COLORS)).icon_button(
                        GROUP_COLORS,
                        corner,
                        Icon::Colors,
                    );
                    if by_group {
                        ui.outline(corner);
                    }
                    taken.push(corner);
                    next(&mut corner);
                    if main {
                        let name = toolbar::named(TIMELINE);
                        retime = ui
                            .called(&name)
                            .icon_button(TIMELINE, corner, Icon::Timeline);
                        if has_timeline {
                            ui.outline(corner);
                        }
                        taken.push(corner);
                        next(&mut corner);
                    }
                }
                // Beside all of these in a high window, and above them in a wide one.
                let there = by_group && !empty && !single && self.focused.is_none();
                if there && !self.scene.colored.is_empty() && self.show.is_none() {
                    let step = target + 8.0 * s;
                    let first = Rect::new(side, h - bottom - margin - target - up, target, target);
                    let place = match tall {
                        true => Rect::new(first.x - step, first.y, target, target),
                        false => Rect::new(first.x, first.y - step, target, target),
                    };
                    let room = Rect::new(area.x + column, area.y + margin + target, area.w, area.h);
                    let scene = &self.scene;
                    keyed = self.legend.draw(&mut ui, scene, place, tall, room);
                    taken.push(place);
                } else {
                    self.legend.hide();
                }
                if turn != 0.0 {
                    turn_back = ui.turning_button(TURN_BACK, corner, Icon::Compass, turn);
                    taken.push(corner);
                }
            }
            chosen = self.eyes.draw(&mut ui, area, &taken);
            wish = self.screen.draw(&mut ui, area, &taken);
            if self.editor.is_none() && self.show.is_none() {
                if let Some(index) = changed {
                    let (width, height) = (220.0 * s, 48.0 * s);
                    let x = area.x + (area.w - width) / 2.0;
                    let place = Rect::new(x, area.y + area.h - height, width, height);
                    if ui.button(SHOW_ORIGINAL, place, None, "Edited. Show original", false) {
                        original = Some(index);
                    }
                }
            }
        }
        self.panel.timeline = has_timeline;
        if self.panel.filter.take_summon() {
            self.actions.push(Action::ShowKeyboard);
        }
        if self.help.drawer.is_visible() {
            self.help.draw(&mut ui, [w, h]);
        }
        let mut import_wish = None;
        if self.arrivals.drawer.is_visible() {
            let alone = !shared.preferences.is_silenced(arrivals::NAME);
            import_wish = self.arrivals.draw(&mut ui, [w, h], alone);
        }
        ui.steady = true;
        let change = if self.panel.drawer.is_visible() {
            let shown = Shown {
                progress: &shared.progress,
                spread: shared.spread.as_ref(),
                imports_none: self.scene.snapshot.imports.is_empty(),
                history: &shared.history,
                old_dates: shared.old_dates,
                gpu: &shared.gpu.info.name,
                cards: &shared.cards,
                frame_modes: shared.frame_modes,
                importer: shared.importer.as_deref(),
                asked,
                place: shared.place.as_deref(),
                imports: &library,
                recording,
                linked: &shared.linked,
                possible: resolve::open_questions(&self.scene),
                update: shared.update.as_ref(),
                searched: self.examples.iter().any(|example| example.times > 0),
                merged: merges::count(&self.scene),
                screens: &shared.screens,
                face_model: shared.face_model.as_ref(),
                text_model: shared.text_model.as_ref(),
                texts: [self.scene.words.read, self.scene.words.pages.len()],
                look_model: shared.look_model.as_ref(),
                looks: self.scene.words.looks.seen(),
                faces: !self.scene.snapshot.photos.faces.is_empty(),
                backups: &shared.backups,
            };
            let snapshot = &self.scene.snapshot;
            self.panel
                .draw(&mut ui, [w, h], &shared.preferences, snapshot, &shown)
        } else {
            None
        };
        ui.steady = false;
        let [left, top, right, bottom] = {
            let sides = [left, top, right, bottom];
            let off: [f32; 4] = std::array::from_fn(|i| sides[i].max(self.off_screen[i]));
            // With hardly anything left to see, the window counts.
            let least = 2.0 * TARGET * s;
            let enough = w - off[0] - off[2] > least && h - off[1] - off[3] > least;
            if enough {
                off
            } else {
                sides
            }
        };
        let inside = Rect::new(left, top, w - left - right, h - top - bottom);
        let choice = self
            .menu
            .as_mut()
            .and_then(|menu| menu.draw(&mut ui, inside));
        let known = &self.scene.snapshot.fields;
        let (searches, questions) = match self.picker.as_mut() {
            Some(picker) if picker.is_search() => (Some(picker), None),
            other => (None, other),
        };
        let mut answer = None;
        let mut switched = false;
        let mut found = None;
        if self.finder.drawer.is_visible() {
            let text = searches.as_ref().map_or(&self.scene.search, |p| &p.text);
            let text = text.clone();
            let snapshot = &self.scene.snapshot;
            let preferences = &shared.preferences;
            found = self
                .finder
                .draw(&mut ui, inside, searches, &text, preferences, snapshot);
        }
        let mut line = None;
        if let Some(own) = &mut self.metadata {
            let window = Rect::new(0.0, 0.0, w, h);
            line = own.draw(&mut ui, window, inside, &self.scene.snapshot);
        }
        let mut source = None;
        if let Some(own) = &mut self.importing {
            let window = Rect::new(0.0, 0.0, w, h);
            source = own.draw(&mut ui, window, inside);
        }
        let mut browsed = None;
        if let Some(own) = &mut self.browsing {
            let window = Rect::new(0.0, 0.0, w, h);
            browsed = own.draw(&mut ui, window, inside);
        }
        if let Some(picker) = questions {
            answer = picker.draw(&mut ui, inside, known);
        }
        if let Some(dialog) = &mut self.dialog {
            let window = Rect::new(0.0, 0.0, w, h);
            let before = dialog.switches();
            answer = dialog.draw(&mut ui, window, inside).or(answer);
            switched = dialog.switches() != before;
        }
        let arrival = self.arrival.as_mut();
        let arrived = arrival.and_then(|arrival| arrival.draw(&mut ui, inside, &library));
        if self.hover_shown > 0.0 {
            let line = 4.0 * s;
            let color = alpha(theme.accent, 0.9 * self.hover_shown);
            let frame = Rect::new(0.0, 0.0, w, h).inset(line);
            let veil = alpha(theme.surface, 0.35 * self.hover_shown);
            ui.shapes.bordered(frame, 16.0 * s, veil, line, color);
            let text = "Drop to add to Memories";
            let wide = ui.text.width(text, 20.0 * s);
            let left = (w - wide) / 2.0;
            let shown = self.hover_shown;
            ui.label(text, left, h - bottom - 0.14 * h, wide + 1.0, 20.0, shown);
        }
        ui.finish();
        if let Some(press) = press {
            self.strip_pressed(shared, press);
        }
        if let Some(index) = edit {
            self.open_editor(shared, index);
        }
        if retime {
            self.toggle_timeline(shared);
        }
        if recolor {
            self.toggle_group_colors(shared);
        }
        if let Some(act) = keyed {
            self.legend_act(shared, act);
        }
        if regrid {
            self.toggle_grid(shared);
        }
        if turn_back {
            self.turn_upright();
        }
        if let Some(index) = original {
            self.open_original(shared, index);
        }
        if switched {
            // What it tells depends on them.
            self.renew_dialog(shared);
        }
        match found {
            None => {}
            Some(Find::Close) => drop(self.close_picker()),
            Some(Find::Preferences(new)) => shared.set_preferences(*new),
            Some(Find::Text(text)) => answer = Some(Answer::Search(text)),
            Some(Find::Answer(found)) => answer = Some(found),
            Some(Find::Copy) => self.actions.push(Action::Copy(self.search_text())),
            Some(Find::Paste) => self.actions.push(Action::Paste),
        }
        if let Some(answer) = answer {
            self.answer(shared, answer);
        } else {
            // Something was typed with the keys on the screen.
            self.search_after_typing();
        }
        if let Some(line) = line {
            self.edit_line(line);
        }
        self.browsed(shared, browsed);
        if self.picker.as_mut().is_some_and(Picker::take_summon) {
            self.actions.push(Action::ShowKeyboard);
        }
        if let Some(source) = source {
            self.import_from(shared, source);
        }
        if let Some(mode) = chosen {
            self.eyes.choose(mode);
        }
        if let Some(Wish::OpenElsewhere(path)) = wish {
            self.actions.push(Action::OpenFile(path));
        }
        if let Some(tool) = tool {
            self.use_tool(shared, tool);
        }
        match act {
            None => {}
            Some(Act::Marked) => self.show_marked(),
            Some(Act::Only) => {
                let word = self.timeline.word();
                let search = &self.scene.search;
                let text = with_word(search, timeline::is_dates, word.as_deref());
                self.timeline.clear();
                self.search_for(shared, &text);
            }
        }
        match arrived {
            None => {}
            Some(bring::Answer::Bring(paths, how)) => shared.bring(paths, how),
            Some(bring::Answer::Lightroom(catalog, linked)) => {
                shared.engine.import_lightroom(catalog, linked);
            }
            Some(bring::Answer::Place) => self.actions.push(Action::PickLibrary),
        }
        if !silence.is_empty() {
            shared.silence(silence);
        }
        if let Some((camera, answer)) = shared.notices.answered.take() {
            shared.answer_camera(camera, answer);
        }
        if let Some((version, off)) = shared.notices.passing.take() {
            let mut new = shared.preferences.clone();
            (new.passed_version, new.updates) = (version, !off);
            shared.set_preferences(new);
        }
        let mut pressed = shared.notices.pressed.take();
        if let Some(value) = shared.notices.declined.take() {
            let library = shared.library.clone();
            let mut later = library.later.iter();
            let photos = later.find(|(other, _)| *other == value).map(|own| &own.1);
            let trip = library.snapshot.fields.value(value);
            let trip = trip.and_then(|value| value.trip.clone());
            if let Some((photos, mut trip)) = photos.zip(trip) {
                trip.asked = trip.asked.max(photos.iter().max().copied());
                shared.engine.set_trip(value, Some(trip));
            }
        }
        if let Some(Offer::AddToTrip(value)) = pressed {
            pressed = None;
            let library = shared.library.clone();
            let mut later = library.later.iter();
            let photos = later.find(|(other, _)| *other == value).map(|own| &own.1);
            if let Some((photos, trip)) = photos.zip(library.snapshot.fields.value(value)) {
                shared.engine.add_to_trip(photos.clone(), &trip.name);
            }
        }
        if let Some(Offer::Install | Offer::Restart | Offer::Page) = pressed {
            pressed = None;
            self.go_on_with_update(shared);
        }
        if let Some(Offer::Again) = pressed {
            pressed = None;
            shared.engine.try_again();
        }
        match pressed.take() {
            // Straight to the photo, without a search.
            Some(Offer::Find(name)) => shared.engine.find_file(self.id, name),
            Some(Offer::Photo(photo)) => self.jump_to(shared, photo),
            Some(Offer::Photos(photos)) => self.show_photos(shared, &photos),
            Some(Offer::Files(files)) => shared.engine.photos_of(self.id, files.to_vec()),
            other => pressed = other,
        }
        let search = match pressed {
            Some(Offer::Search(text)) => Some(text.to_owned()),
            _ => None,
        };
        if let Some(text) = search {
            // With a space, the word is complete.
            self.open_search_with(format!("{text} "));
            self.search_as_typed(shared);
        }
        if let Some(choice) = choice {
            self.close_menu();
            self.choose(shared, choice);
        }
        if let Some(wish) = import_wish {
            self.arrivals_wish(shared, wish);
        }
        match change {
            None => {}
            Some(Change::Close) => self.panel.drawer.open = false,
            Some(Change::Step(true)) => shared.engine.undo(),
            Some(Change::Step(false)) => shared.engine.redo(),
            Some(Change::Preferences(new)) => {
                shared.set_preferences(*new);
            }
            Some(Change::DrawWith(key)) => {
                let name = shared.cards.iter().find(|card| card.key == key);
                let name = name.map_or("The fastest graphics card", |card| &card.name);
                let ask = Ask::new("Start again now?", "Later")
                    .text(format!("{name} draws Memories from the next start on."))
                    .button("Start again", Answer::StartAgain);
                let mut new = shared.preferences.clone();
                new.drawing_gpu = key;
                shared.set_preferences(new);
                self.ask(shared, ask);
            }
            Some(Change::AddFolder) => pick = true,
            Some(Change::Import) => self.open_importing(shared),
            Some(Change::Map) => self.open_map(shared, None),
            Some(Change::Sort) => self.open_usual_sorter(),
            Some(Change::KeepSlides) => self.actions.push(Action::KeepSlides),
            Some(Change::StartSlides) => {
                self.close_panels();
                self.actions.push(Action::StartSlides);
            }
            Some(Change::Arrivals) => {
                self.close_panels();
                self.arrivals.open(&self.scene.snapshot);
            }
            Some(Change::Lightroom) => self.actions.push(Action::PickLightroom),
            Some(Change::BackUp) => shared.engine.back_up(),
            Some(Change::BackupFolder(true)) => self.actions.push(Action::PickBackupFolder),
            Some(Change::BackupFolder(false)) => shared.backup_picked(None),
            Some(Change::PickBackup) => self.actions.push(Action::PickBackup),
            Some(Change::Restore(index)) => {
                if let Some(Backup { path, date, .. }) = shared.backups.get(index) {
                    self.ask_to_restore(path.clone(), Some(date));
                }
            }
            Some(Change::Unlink(catalog)) => shared.engine.unlink(catalog),
            Some(Change::Rescan) => shared.rescan(),
            Some(Change::Resolve) => self.open_resolving(),
            Some(Change::Merges) => {
                if let Some(value) = merges::first(&self.scene) {
                    self.open_merges(value);
                }
            }
            Some(Change::People) => self.open_people(shared, None),
            Some(Change::FaceModel) => shared.go_on_with_face_model(),
            Some(Change::ForgetTexts) => {
                let ask = Ask::new("Delete the text of all photos?", "Keep")
                    .text("What was read in them is deleted. The photos stay as they are")
                    .text("It can be read again")
                    .button("Delete", Answer::ForgetTexts);
                self.ask(shared, ask);
            }
            Some(Change::LookModel) => shared.go_on_with_look_model(),
            Some(Change::ForgetLooks) => {
                let ask = Ask::new("Delete what was seen in photos?", "Keep")
                    .text("Search by content is turned off. The photos stay as they are")
                    .text("They can be looked at again")
                    .button("Delete", Answer::ForgetLooks);
                self.ask(shared, ask);
            }
            Some(Change::RecognizeAgain) => {
                let own = &shared.preferences;
                let kinds = [
                    (own.people, "faces"),
                    (own.texts, "text"),
                    (own.looks, "what they show"),
                ];
                let on = kinds.iter().filter(|(on, _)| *on).map(|(_, name)| *name);
                let on = on.collect::<Vec<_>>().join(", ");
                let ask = Ask::new("Look at all photos again?", "Cancel")
                    .text(format!("They are looked through anew for: {on}"))
                    .text("With many photos this takes hours. Until then, searches find less")
                    .text("People, and what you said about faces, stay as they are")
                    .button("Look again", Answer::RecognizeAgain);
                self.ask(shared, ask);
            }
            Some(Change::ForgetFaces) => self.ask_about_faces(shared),
            Some(Change::RestoreDates) => {
                let [jpeg, beside] = shared.old_dates;
                self.panel.drawer.open = false;
                let ask = Ask::new("Put the old dates back?", "Cancel")
                    .text(format!(
                        "JPEG files that get the date that they had before: {jpeg}. \
                         .xmp files that Memories made and that are deleted: {beside}."
                    ))
                    .text("Files that were changed since stay as they are.".to_owned())
                    .button("Put back", Answer::RestoreTimes);
                self.ask(shared, ask);
            }
            Some(Change::Update) => self.go_on_with_update(shared),
            Some(Change::ForgetSearches) => {
                self.panel.drawer.open = false;
                let title = "Clear search history".to_owned();
                self.pick(Purpose::ForgetSearches, title, String::new());
            }
            Some(Change::FindDuplicates) => {
                self.panel.drawer.open = false;
                shared.engine.find_duplicates();
            }
            Some(Change::EnableFolder(id, on)) => shared.engine.set_folder_enabled(id, on),
            Some(Change::FindFolder(id)) => self.actions.push(Action::PickFolder(Some(id))),
            Some(Change::Overlay(on)) => shared.set_overlay(on),
            Some(Change::Record) => shared.toggle_recording(),
            Some(Change::Log(levels)) => shared.set_log(levels),
            Some(Change::Setup) => {
                self.setup = true;
                (self.promised, self.promise_page) = (false, 0);
                self.panel.drawer.open = false;
            }
            Some(Change::ForgetFolder(id)) => self.ask_to_forget(id),
            Some(Change::Ask(prompt, ask)) => {
                shared.set_asked(prompt, (!ask).then_some(Skip::Ever));
            }
            Some(Change::Place) => self.actions.push(Action::PickPlace),
            Some(Change::Consolidate) => {
                // The free space may have changed since.
                shared.spread_asked_again();
                self.open_dialog(consolidate(shared, false));
            }
            Some(Change::PickImports) => self.actions.push(Action::PickLibrary),
            Some(Change::ExportFolder) => self.actions.push(Action::PickExportFolder(None)),
        }
        if pick {
            self.actions.push(Action::PickFolder(None));
        }
    }
}
