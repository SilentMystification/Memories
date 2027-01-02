//! Search, choosing many photos, pickers and questions.

use super::*;
use crate::filter::Filter;
use crate::importing::{Importing, Source};
use crate::metadata::{Line, Metadata};
use crate::overlay::bytes;
use memories_engine::{Bring, Camera, PEOPLE_FIELD};

impl Viewer {
    /// There is a text box now, and the system may compose letters for it. On a phone that shows
    /// its keyboard, so there the settings only want it once their text box was tapped, and the
    /// search does not want it over the filters.
    pub fn wants_text(&self) -> bool {
        let phone = cfg!(any(target_os = "android", target_os = "ios"));
        self.is_picking() && !(phone && self.finder.filtering)
            || self.finds_groups() && (self.groups_filter().is_some_and(|own| own.active) || !phone)
            || self.finds_settings() && (self.panel.filter.active || !phone)
    }

    /// These letters go to [`Input::Text`] now instead of being shortcuts.
    pub fn takes_text(&self, text: &str) -> bool {
        if self.is_picking() {
            return true;
        }
        // Space presses the button that was chosen with the Tab key.
        let presses = self.interaction.focus.is_some() && text == " ";
        let groups = self.finds_groups();
        let filter = match groups {
            true => self.groups_filter(),
            false => Some(&self.panel.filter),
        };
        let begins =
            filter.is_some_and(|own| own.active) || text.starts_with(char::is_alphanumeric);
        (groups || self.finds_settings()) && begins && !presses
    }

    fn groups_filter(&self) -> Option<&Filter> {
        self.groups.as_ref().map(|own| &own.filter)
    }

    /// The list of all groups is open, and nothing in front of it has a use for letters.
    pub(super) fn finds_groups(&self) -> bool {
        let open = self.groups.as_ref().is_some_and(GroupsView::is_open);
        open && !self.has_question() && !self.is_picking()
    }

    pub(super) fn is_picking(&self) -> bool {
        self.picker.as_ref().is_some_and(Picker::is_open)
    }

    /// The settings are open, and nothing in front of them has a use for letters.
    pub(super) fn finds_settings(&self) -> bool {
        let browsing = self.browsing.as_ref().is_some_and(Browser::is_open);
        let importing = self.importing.as_ref().is_some_and(|own| own.is_open());
        let metadata = self.metadata.as_ref().is_some_and(|own| own.is_open());
        let asked = self.has_question() || self.is_picking() || browsing || importing || metadata;
        self.panel.is_open() && !self.is_covered() && !asked
    }

    /// What was typed in the settings, or in the list of groups.
    pub(super) fn find_setting(&mut self, text: &str) {
        self.interaction.focus = None;
        if let Some(own) = &mut self.groups {
            own.filter.typed(text);
            return own.list.rewind();
        }
        self.panel.filter.typed(text);
        self.panel.side.drawer.scroll_by(f32::MIN);
    }

    /// Returns whether the text box of the settings or of the groups has a use for this key.
    pub(super) fn filter_key(&mut self, key: Key) -> bool {
        let filter = match &mut self.groups {
            Some(own) => &mut own.filter,
            None => &mut self.panel.filter,
        };
        if !filter.active {
            return false;
        }
        match key {
            Key::Escape => filter.clear(),
            Key::Backspace | Key::EraseWord => filter.erase(key == Key::EraseWord),
            Key::SelectAll => filter.select(true),
            Key::CopyFile | Key::Cut => {
                if !filter.text().is_empty() {
                    self.actions.push(Action::Copy(filter.text().to_owned()));
                }
                if key == Key::Cut {
                    filter.clear();
                    filter.active = true;
                }
            }
            Key::PasteEdit => self.actions.push(Action::Paste),
            Key::Left | Key::Right if self.interaction.focus.is_none() => filter.select(false),
            // Would open a photo behind the settings.
            Key::Enter if self.interaction.focus.is_none() => {}
            _ => return false,
        }
        if !matches!(key, Key::Left | Key::Right | Key::Enter) {
            if let Some(own) = &mut self.groups {
                own.list.rewind();
                return true;
            }
            self.panel.side.drawer.scroll_by(f32::MIN);
        }
        true
    }

    /// The user is asked something, and nothing else can be reached.
    pub fn has_question(&self) -> bool {
        self.dialog.as_ref().is_some_and(Dialog::is_open)
    }

    pub(super) fn close_arrival(&mut self) -> bool {
        let open = self.arrival.as_mut().filter(|arrival| arrival.is_open());
        let found = open.is_some();
        if let Some(arrival) = open {
            arrival.close();
        }
        found
    }

    pub(super) fn close_picker(&mut self) -> bool {
        // Others are ready for the next time that the search opens.
        let search = self.picker.as_ref();
        self.wants_examples |= search.is_some_and(|picker| picker.is_search() && picker.is_open());
        let open = self.picker.as_mut().filter(|picker| picker.is_open());
        let found = open.is_some();
        if let Some(picker) = open {
            picker.close();
        }
        found
    }

    /// For tests: whether what was typed in the search waits for more letters.
    #[doc(hidden)]
    pub fn is_typing(&self) -> bool {
        self.typing.is_some()
    }

    /// Shows what the text in the search finds.
    pub(super) fn search_as_typed(&mut self, shared: &Shared) {
        let picker = self.picker.as_ref().filter(|picker| picker.is_search());
        if let Some(picker) = picker.filter(|picker| picker.is_open()) {
            let text = picker.text.clone();
            self.search_for(shared, &text);
        }
    }

    /// Shows what this finds, and forgets what is being typed.
    pub(super) fn search_for(&mut self, shared: &Shared, text: &str) {
        self.typing = None;
        self.typed_search = text.to_owned();
        shared.engine.search(text);
    }

    /// Notes a change of the text in the search. It is searched for once nothing has been
    /// typed for longer than this user needs for a letter, because each letter would find something else. A space
    /// behind a word says that it is complete, and does not wait.
    pub(super) fn search_after_typing(&mut self, shared: &mut Shared) {
        let picker = self.picker.as_ref().filter(|picker| picker.is_search());
        if let Some(picker) = picker.filter(|picker| picker.is_open()) {
            if picker.text != self.typed_search {
                let before = std::mem::replace(&mut self.typed_search, picker.text.clone());
                let text = &self.typed_search;
                let now = self.now.max(self.input_time);
                match text.chars().count() == before.chars().count() + 1 {
                    true => shared.typing.letter(now),
                    false => shared.typing.other(),
                }
                if self.typing.is_none() && text.trim_end() == before.trim_end() {
                    // Only a space more or less than what was searched for already.
                    return;
                }
                let complete = text.len() > before.len() && completes_word(text);
                let rest = if complete { 0.0 } else { shared.typing.rest() };
                self.typing = Some(now + rest);
            }
        }
    }

    /// Searches for what was typed, once it is time or when the search has closed.
    pub(super) fn search_when_typed(&mut self, shared: &Shared) {
        let open = |own: &Picker| own.is_search() && own.is_open();
        let open = self.picker.as_ref().is_some_and(open);
        if self.typing.is_some_and(|due| self.now >= due || !open) {
            self.finish_typing(shared);
        }
    }

    /// Does not wait any longer.
    fn finish_typing(&mut self, shared: &Shared) {
        if self.typing.is_some() {
            let text = self.typed_search.clone();
            self.search_for(shared, &text);
        }
    }

    pub(super) fn open_search(&mut self) {
        self.open_search_with(self.scene.search.clone());
    }

    pub(super) fn open_search_with(&mut self, text: String) {
        self.close_panels();
        self.close_menu();
        (self.typing, self.typed_search) = (None, self.scene.search.clone());
        self.pick(Purpose::Search, "Search".into(), text);
        if let Some(picker) = &mut self.picker {
            picker.show_examples(self.examples.clone(), &self.scene.snapshot.fields);
            picker.found(&self.scene);
        }
        self.wants_examples = true;
    }

    /// For tests: what can be searched for, as of now.
    #[doc(hidden)]
    pub fn examples(&self) -> &[Example] {
        &self.examples
    }

    pub(crate) fn show_examples(&mut self, examples: &Arc<Vec<Example>>) {
        self.examples = examples.clone();
        // Not while the user may be about to press one of them.
        let waits = |picker: &&mut Picker| picker.is_search() && picker.needs_examples();
        if let Some(picker) = self.picker.as_mut().filter(waits) {
            picker.show_examples(examples.clone(), &self.scene.snapshot.fields);
        }
    }

    /// The photos that keys and the menu act on: all that are chosen, or this one.
    pub(super) fn acted_on(&self, index: usize) -> Vec<PhotoId> {
        let photo = self.scene.photo_id(index);
        if self.choosing.contains(photo) {
            self.choosing.photos()
        } else {
            vec![photo]
        }
    }

    /// Any of the chosen photos, by its place in the scene.
    pub(super) fn first_chosen(&self) -> Option<usize> {
        self.choosing.places().first().copied()
    }

    /// The photo that keys act on, or one that stands for all that are chosen.
    pub(super) fn acted(&self) -> Option<usize> {
        self.subject().or_else(|| self.first_chosen())
    }

    /// How dragging chooses photos now, if it does.
    pub(super) fn drawing_way(&self) -> Option<Way> {
        let held = self.held != [false; 2] && !self.touch;
        match self.choosing.way {
            // As in other programs, for those who only hold a key.
            _ if !self.choosing.active => Some(Way::Rectangle),
            Way::Groups if !held => None,
            // Dragging has to do something else than tapping.
            Way::Groups => Some(Way::Rectangle),
            way => Some(way),
        }
    }

    /// The pointer moves on while it draws.
    pub(super) fn draw_on(&mut self) {
        let (cursor, way) = (self.cursor, self.drawing_way());
        let Some(line) = &mut self.choosing.line else {
            return;
        };
        if way == Some(Way::Rectangle) {
            line.truncate(1);
            line.push(cursor);
            return;
        }
        let far =
            |last: &Point| (last[0] - cursor[0]).hypot(last[1] - cursor[1]) > 4.0 * self.scale;
        if line.last().is_none_or(far) {
            line.push(cursor);
        }
    }

    /// With the mouse, something new replaces what was chosen, as in other programs. A finger
    /// has no key for that and adds. `true` if photos are taken away.
    pub(super) fn begin_choosing(&mut self) -> bool {
        let [shift, control] = self.held;
        let minus = self.choosing.minus || control && !self.touch;
        if !(minus || shift || self.touch) {
            self.choosing.clear();
        }
        minus
    }

    /// Photos were drawn around, or a rectangle over them.
    pub(super) fn choose_drawn(&mut self, line: &[Point]) {
        let found = match self.drawing_way() {
            Some(Way::Brush) => {
                self.choosing.line = Some(line.to_vec());
                self.paint();
                self.choosing.line = None;
                return;
            }
            Some(Way::Rectangle) => {
                let [a, b] = [line[0], line[line.len() - 1]];
                let within =
                    |at: Point| (0..2).all(|i| (a[i].min(b[i])..=a[i].max(b[i])).contains(&at[i]));
                self.photos_where(within)
            }
            // A dot has no inside.
            _ if line.len() < 3 => return,
            _ => {
                let inside = Lasso::new(line, self.size);
                self.photos_where(|at| inside.contains(at))
            }
        };
        match self.begin_choosing() {
            true => self.choosing.remove(found.into_iter(), &self.scene),
            false => self.choosing.add(found.into_iter(), &self.scene),
        }
    }

    /// Chooses what the brush went over since the last time.
    pub(super) fn paint(&mut self) {
        let Some(line) = &self.choosing.line else {
            return;
        };
        let from = self.choosing.painted;
        if self.drawing_way() != Some(Way::Brush) || line.len() < 2 || from + 1 >= line.len() {
            return;
        }
        let new = line[from..].to_vec();
        // A photo counts from the middle on.
        let size = 0.3 * self.camera.view.zoom as f32;
        let reach = choosing::BRUSH * self.scale + size.min(0.25 * self.size[0]);
        let found = self.photos_where(|[x, y]| {
            new.windows(2).any(|pair| {
                let [a, b] = [pair[0], pair[1]];
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let along = ((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy).max(1e-6);
                let t = along.clamp(0.0, 1.0);
                (a[0] + t * dx - x).hypot(a[1] + t * dy - y) <= reach
            })
        });
        self.choosing.painted = from + new.len() - 1;
        let minus = match from {
            0 => self.begin_choosing(),
            _ => self.choosing.minus || self.held[1] && !self.touch,
        };
        let known = |photo: &PhotoId| self.choosing.contains(*photo) != minus;
        let new: Vec<PhotoId> = found.into_iter().filter(|photo| !known(photo)).collect();
        match (new.is_empty(), minus) {
            (true, _) => {}
            (_, true) => self.choosing.remove(new.into_iter(), &self.scene),
            (_, false) => self.choosing.add(new.into_iter(), &self.scene),
        }
    }

    /// A click beside the chosen photos, on another one or on none, chooses them no longer.
    /// Returns whether it did.
    pub(super) fn lets_go(&mut self, at: Point) -> bool {
        let chosen = |index| self.choosing.contains(self.scene.photo_id(index));
        if self.choosing.is_empty() || self.photo_under(at).is_some_and(chosen) {
            return false;
        }
        self.choosing.clear();
        self.choosing.last = None;
        true
    }

    /// A tap or click while photos are chosen: takes one, or takes it away again. With shift,
    /// all from the last one to this one.
    pub(super) fn choose_at(&mut self, at: Point) {
        let held = self.held.map(|held| held && !self.touch);
        let minus = self.choosing.minus;
        if self.choosing.active && self.choosing.way == Way::Groups && held == [false; 2] {
            let group = group_at(&self.scene, &self.motion, self.camera.to_canvas(at));
            // Around everything is no group of its own.
            let Some(group) = group else {
                self.lets_go(at);
                return;
            };
            let photos = self.scene.photos_in(group);
            let all = photos.iter().all(|photo| self.choosing.contains(*photo));
            match minus || all {
                true => self.choosing.remove(photos.into_iter(), &self.scene),
                false => self.choosing.add(photos.into_iter(), &self.scene),
            }
            return;
        }
        // As with dragging: without a key, something new replaces what was chosen with the
        // mouse, and a finger adds. Beside all photos, both let go.
        let plain = held == [false; 2] && !minus;
        if plain && (!self.touch || self.photo_under(at).is_none()) {
            self.lets_go(at);
        }
        let Some(index) = self.photo_under(at) else {
            return;
        };
        self.motion.shake(index, CLICKED);
        let photo = self.scene.photo_id(index);
        // The one that was clicked before belongs to it.
        let selected = self.selected.filter(|_| self.choosing.is_empty());
        let selected = selected.filter(|_| held != [false; 2]);
        let selected = selected.map(|index| self.scene.photo_id(index));
        let last = self.choosing.last.or(selected);
        if let [true, _] = held {
            let place = |photo: PhotoId| {
                (0..self.scene.base.len()).find(|index| self.scene.photo_id(*index) == photo)
            };
            let from = last.and_then(place).unwrap_or(index);
            let range = from.min(index)..=from.max(index);
            let photos: Vec<PhotoId> = range.map(|i| self.scene.photo_id(i)).collect();
            match minus || held[1] {
                true => self.choosing.remove(photos.into_iter(), &self.scene),
                false => self.choosing.add(photos.into_iter(), &self.scene),
            }
            self.choosing.last = last.or(Some(photo));
            return;
        }
        if let Some(selected) = selected.filter(|other| *other != photo) {
            self.choosing.add(std::iter::once(selected), &self.scene);
        }
        match minus {
            true => self.choosing.remove(std::iter::once(photo), &self.scene),
            false => self.choosing.toggle(photo, &self.scene),
        }
        self.choosing.last = Some(photo);
    }

    pub(super) fn choose_all(&mut self) {
        let all = (0..self.scene.base.len()).map(|index| self.scene.photo_id(index));
        self.choosing.add(all, &self.scene);
    }

    /// The photos whose middle is at places in the window that `inside` accepts.
    pub(super) fn photos_where(&self, inside: impl Fn(Point) -> bool) -> Vec<PhotoId> {
        // Smaller ones do not visibly leave their places.
        let exact = self.camera.view.zoom * 0.83 > 12.0 * self.scale as f64;
        let shown = visible_photos(&self.scene, &self.motion, &self.camera, self.size, 0.0);
        let all = shown.into_iter();
        let found = all.filter(|&index| {
            let photo = &self.scene.base[index];
            let [x, y] = if exact {
                self.motion.photo(&self.scene, index)
            } else {
                let [x, y] = self.motion.group(photo.group as usize);
                [x + photo.x as f64, y + photo.y as f64]
            };
            inside(self.camera.to_window(x, y))
        });
        found.map(|index| self.scene.photo_id(index)).collect()
    }

    /// Returns whether the picker uses this key.
    pub(super) fn picker_key(&mut self, shared: &mut Shared, key: Key) -> bool {
        let known = &self.scene.snapshot.fields;
        let Some(picker) = &mut self.picker else {
            return false;
        };
        match key {
            // What was found stays. Once this is closed, Escape brings back everything.
            Key::Escape => picker.close(),
            Key::Search if picker.is_search() => picker.close(),
            Key::Backspace => picker.erase(known),
            Key::EraseWord => picker.erase_word(known),
            Key::Up | Key::Down => picker.select(key == Key::Down),
            Key::SelectAll => picker.select_text(true),
            // All of the text, also without selecting it first.
            Key::CopyFile | Key::Cut => {
                if !picker.text.is_empty() {
                    self.actions.push(Action::Copy(picker.text.clone()));
                }
                if key == Key::Cut {
                    picker.clear(known);
                }
            }
            Key::PasteEdit => self.actions.push(Action::Paste),
            // To the other controls, unless there is a word to complete.
            Key::Tab(backwards)
                if picker.is_search()
                    && (self.interaction.focus.is_some() || picker.text.trim().is_empty()) =>
            {
                self.interaction.move_focus(backwards);
                if let Some(rect) = self.interaction.focused_rect() {
                    self.finder.reveal(rect, self.scale);
                }
            }
            Key::Left | Key::Right if self.interaction.is_slider(self.interaction.focus) => {
                self.interaction.nudge += if key == Key::Left { -1 } else { 1 };
            }
            Key::Enter if picker.is_search() && self.interaction.focus.is_some() => {
                self.interaction.clicked = self.interaction.focus;
                self.interaction.pointer = None;
            }
            Key::Tab(_) => picker.complete(known),
            Key::Enter => {
                if let Some(answer) = picker.answer() {
                    self.answer(shared, answer);
                }
            }
            Key::Left | Key::Right => picker.select_text(false),
            // Would do something behind it.
            _ => {}
        }
        true
    }

    /// For tests, see `Viewer::renew_dialog`.
    #[doc(hidden)]
    pub fn renew_question(&mut self, shared: &Shared) {
        self.renew_dialog(shared);
    }

    /// What the question about consolidating tells may have changed.
    pub(crate) fn renew_dialog(&mut self, shared: &Shared) {
        if let Some(dialog) = self.dialog.as_mut().filter(|dialog| dialog.is_open()) {
            if dialog.offers(|answer| matches!(answer, Answer::Consolidate(_))) {
                let unique = dialog.switches().first() == Some(&true);
                dialog.renew(consolidate(shared, unique));
            }
        }
    }

    pub(super) fn answer(&mut self, shared: &mut Shared, mut answer: Answer) {
        if let (Answer::Consolidate(unique), Some(dialog)) = (&mut answer, &self.dialog) {
            *unique = dialog.switches().first() == Some(&true);
        }
        if let (Answer::Erase(_, backups), Some(dialog)) = (&mut answer, &self.dialog) {
            *backups = dialog.switches().first() == Some(&true);
        }
        // Only for the answer that goes ahead, or a "no" would mean "yes" from then on.
        let dialog = self.dialog.as_mut().filter(|_| answer != Answer::Nothing);
        if let Some((prompt, skip)) = dialog.and_then(Dialog::take_skip) {
            shared.set_asked(prompt, Some(skip));
        }
        if let Answer::Search(text) = answer {
            // To choose one that is offered is to search for it, with or without Enter.
            let picker = self.picker.as_ref();
            if picker.is_some_and(|picker| picker.is_offered(&text)) {
                self.made = Some(text.clone());
            }
            if let Some(picker) = &mut self.picker {
                picker.set_text(text, &self.scene.snapshot.fields);
            }
            return self.search_as_typed(shared);
        }
        self.finish_typing(shared);
        if let Answer::Assign { more: true, .. } | Answer::Unassign(..) = answer {
            // The list stays where it is, unless it is only what fits a name.
            let picker = self.picker.as_mut();
            if let Some(picker) = picker.filter(|picker| !picker.text.is_empty()) {
                picker.clear(&self.scene.snapshot.fields);
            }
        } else if let Answer::AddKeyword(..)
        | Answer::RemoveKeyword(..)
        | Answer::AddPerson(..)
        | Answer::AddToCategory(..)
        | Answer::RemovePerson(..) = answer
        {
            // Stays open for more of them, and shows what there is.
            if let Some(picker) = &mut self.picker {
                picker.clear(&self.scene.snapshot.fields);
            }
        } else {
            self.close_picker();
        }
        self.close_dialog();
        match answer {
            // It is counted once the search has closed.
            Answer::Found | Answer::Search(_) => {}
            Answer::ClearHistory => {
                let title = "Clear search history".to_owned();
                self.pick(Purpose::ForgetSearches, title, String::new());
            }
            Answer::AskForget(what) => {
                let ask = Ask::new("Delete this part of your search history?", "Keep")
                    .text("Your photos stay as they are")
                    .text("It cannot be undone")
                    .button("Delete", Answer::Forget(what));
                self.ask(shared, ask);
            }
            Answer::Forget(what) => {
                shared.engine.forget_searches(what);
                self.examples = Default::default();
                self.wants_examples = true;
                self.show_message("The search history is cleared".into());
            }
            Answer::AskName(text) => {
                let title = format!("Group for “{text}”");
                self.pick(Purpose::SaveSearch(text), title, String::new());
            }
            Answer::Nothing => {}
            Answer::StartAgain => self.actions.push(Action::StartAgain),
            Answer::Discard => {
                if let Some(editor) = &mut self.editor {
                    editor.close();
                }
                if let Some(own) = &mut self.merges {
                    own.close();
                }
            }
            Answer::SaveMerges => {
                if let Some(own) = &mut self.merges {
                    shared.engine.change_merges(own.save(&self.scene));
                }
            }
            Answer::Faces(faces, name) => {
                shared.engine.tell_faces(faces, AboutFaces::Are(name));
                if let Some(own) = &mut self.people {
                    own.act(people::Act::ChooseNone, &self.scene);
                }
            }
            Answer::PeopleOff => {
                let mut new = shared.preferences.clone();
                new.people = false;
                shared.set_preferences(new);
            }
            Answer::AskErase(what) => self.ask_to_erase(what),
            Answer::Erase(what, backups) => {
                self.actions.push(Action::EraseFaces(what, backups));
            }
            Answer::ForgetTexts => shared.engine.forget_texts(),
            Answer::ForgetLooks => shared.engine.forget_looks(),
            Answer::RecognizeAgain => shared.engine.recognize_again(),
            Answer::Consolidate(unique) => shared.consolidate(unique),
            Answer::Do(photos, deed) => do_to(shared, photos, deed),
            Answer::Delete(value) => shared.engine.remove_value(value),
            Answer::Restore(backup) => self.actions.push(Action::Restore(backup)),
            Answer::RemoveDuplicates(files, identical) => {
                // Only from the review, whose question named their number and size.
                if let Some(review) = &mut self.review {
                    review.sent();
                    shared.engine.remove_duplicates(files, identical);
                }
            }
            Answer::FindFolder(folder) => self.actions.push(Action::PickFolder(Some(folder))),
            Answer::ForgetFolder(folder) => shared.engine.remove_folder(folder),
            Answer::SaveSearch(text, name, false) if self.taken(fields::GROUP, &name).is_some() => {
                let known = self.taken(fields::GROUP, &name).unwrap_or_default();
                let question = format!("There is a group “{known}”. It would get these photos too");
                let merge = Answer::SaveSearch(text, name, true);
                let ask = Ask::new("Add to this group?", "Leave it")
                    .text(question)
                    .text(CAN_UNDO)
                    .button("Add", merge)
                    .unless(Prompt::Extend);
                self.ask(shared, ask);
            }
            Answer::SaveSearch(text, name, _) => {
                shared
                    .notices
                    .confirm(&format!("Saved as the group {name}"));
                shared.engine.save_search(&text, &name);
            }
            Answer::AddKeyword(Target::Photo(files), name) => {
                let deed = Deed::Assign(fields::KEYWORD.into(), name);
                self.do_to_all(shared, files, deed);
            }
            Answer::AddKeyword(Target::Thing(thing), name) => shared.engine.tag(thing, &name),
            Answer::RemoveKeyword(Target::Photo(files), value) => {
                self.do_to_all(shared, files, Deed::Unassign(value));
            }
            Answer::RemoveKeyword(Target::Thing(thing), value) => {
                shared.engine.untag(thing, value);
            }
            Answer::Category { photos, name, new } => {
                if new {
                    shared.engine.add_category(&name);
                }
                match photos {
                    Some(photos) => {
                        let title = name.clone();
                        self.pick(Purpose::InCategory(photos, name), title, String::new());
                    }
                    None => {
                        // Typed in the search, it was not meant to be searched for.
                        if !self.typed_search.is_empty() {
                            self.search_for(shared, "");
                        }
                        let title = format!("Category {name} is ready. Add photos in their menu");
                        shared.notices.confirm(&title);
                    }
                }
            }
            Answer::AddToCategory(files, category, name) => {
                self.do_to_all(shared, files, Deed::Assign(category, name));
            }
            Answer::Unassign(files, value) => {
                let known = self.scene.snapshot.fields.value(value);
                let name = known.map_or("", |known| known.name.as_str());
                self.added_to.retain(|other| other != name);
                self.remember_groups(shared);
                self.do_to_all(shared, files, Deed::Unassign(value));
            }
            Answer::AddPerson(files, name) => {
                let deed = Deed::Assign(PEOPLE_FIELD.into(), name);
                self.do_to_all(shared, files, deed);
            }
            Answer::RemovePerson(files, value) => {
                self.do_to_all(shared, files, Deed::Unassign(value));
            }
            Answer::Assign {
                photos,
                field,
                value,
                more,
            } => {
                if field == "Group" {
                    self.added_to.retain(|other| *other != value);
                    self.added_to.push(value.clone());
                    self.remember_groups(shared);
                }
                // It goes on to the next photo after the last group.
                if let Some(sorter) = self.sorter.as_mut().filter(|_| !more) {
                    sorter.grouped(&self.scene, &value);
                }
                self.do_to_all(shared, photos, Deed::Assign(field, value));
            }
            Answer::AddToTrip(photos, name) => {
                shared.engine.add_to_trip(photos.clone(), &name);
                if self.trips.as_ref().is_some_and(|own| own.trip().is_none()) {
                    self.new_trip = Some(name.clone());
                }
                if !photos.is_empty() {
                    let title = match photos.len() {
                        1 => format!("Photo added to the trip {name}"),
                        count => format!("{count} photos added to the trip {name}"),
                    };
                    shared.notices.confirm_photos(&title, &photos);
                    // The next ones go there with one press.
                    self.added_to = vec![name];
                    self.remember_groups(shared);
                }
            }
            Answer::CorrectClock(photo, taken, only_day) => {
                shared.engine.correct_clock(photo, taken, only_day);
            }
            Answer::Nest(value, outer) => shared.engine.nest(value, outer.as_deref()),
            Answer::Tell(photos, telling) => shared.engine.tell(photos, telling),
            Answer::WriteTimes(photos) => shared.engine.write_times(photos),
            Answer::RestoreTimes => shared.engine.restore_times(),
            Answer::WriteSideFiles(photos, add) => shared.engine.write_side_files(photos, add),
            Answer::CopyToSecondDisk(folder, files) => {
                shared.second_disk_busy = true;
                shared.engine.copy_to_second_disk(folder, files);
            }
            Answer::BurstTop(shots, best) => self.show_for_burst(shared, &shots, best),
            Answer::ShowShot(photo) => {
                self.show_list(shared, "Suggested shot", vec![photo]);
            }
            Answer::ShowList(title, photos) => self.show_list(shared, title, photos),
            Answer::FindDuplicates => shared.engine.find_duplicates(),
            Answer::ShowPhotos(photos) => self.show_photos(shared, &photos),
            Answer::UndoSideFiles => shared.engine.undo_side_files(),
            Answer::Note(photos, text) => shared.engine.note(photos, text),
            Answer::ResetClock(device) => shared.engine.reset_clock(device),
            Answer::Rename(value, name, merge) => {
                let known = self.scene.snapshot.fields.value(value);
                let (old, field) = known.map_or(("", 0), |v| (v.name.as_str(), v.field));
                let other = self.scene.snapshot.fields.with_name(field, &name);
                match other.filter(|other| other.id != value && !merge) {
                    Some(other) => {
                        let question = format!("“{old}” would become part of “{}”", other.name);
                        let merge = Answer::Rename(value, name, true);
                        let ask = Ask::new("Merge the two?", "Keep both")
                            .text(question)
                            .text(CAN_UNDO)
                            .button("Merge", merge)
                            .unless(Prompt::Merge);
                        self.ask(shared, ask);
                    }
                    None => {
                        let mut new = shared.preferences.clone();
                        if field == fields::GROUP && new.last_groups.iter().any(|one| one == old) {
                            new.last_groups.retain(|one| one != old && *one != name);
                            new.last_groups.push(name.clone());
                            shared.set_preferences(new);
                        }
                        let mut new = shared.preferences.clone();
                        if let Some(field) = self.scene.snapshot.fields.field(field) {
                            crate::picker::rename_recent(
                                &mut new.recent_values,
                                &format!("{}: {old}", field.name),
                                &format!("{}: {name}", field.name),
                            );
                        }
                        if new != shared.preferences {
                            shared.set_preferences(new);
                        }
                        shared.engine.rename_value(value, &name, merge);
                    }
                }
            }
        }
    }

    /// The groups of the last time as the menu names them, without those that are gone.
    pub(super) fn last_known(&self) -> Vec<String> {
        let names = self.last_groups.iter();
        names
            .filter_map(|name| self.taken(fields::GROUP, name))
            .collect()
    }

    /// The menu offers them for the next photo.
    fn remember_groups(&self, shared: &mut Shared) {
        if !self.added_to.is_empty() && self.added_to != shared.preferences.last_groups {
            let mut new = shared.preferences.clone();
            new.last_groups.clone_from(&self.added_to);
            shared.set_preferences(new);
        }
    }

    /// Goes ahead at once if the user does not want to be asked.
    pub(super) fn ask(&mut self, shared: &mut Shared, ask: Ask) {
        if ask.prompt.is_some_and(|prompt| !shared.asks(prompt)) {
            return self.answer(shared, ask.usual());
        }
        self.open_dialog(ask);
    }

    /// Also for questions that cannot be switched off.
    pub(super) fn open_dialog(&mut self, ask: Ask) {
        self.close_picker();
        self.interaction.focus = None;
        self.dialog = Some(Dialog::new(ask));
    }

    pub(super) fn close_dialog(&mut self) -> bool {
        let open = self.dialog.as_mut().filter(|dialog| dialog.is_open());
        let found = open.is_some();
        if let Some(dialog) = open {
            dialog.close();
        }
        found
    }

    /// Keys while there is a question. Nothing behind it can be reached.
    pub(super) fn dialog_key(&mut self, shared: &mut Shared, key: Key) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        // Another key lets go of a button that is held.
        dialog.hold(false);
        match key {
            Key::Escape => dialog.close(),
            Key::Up | Key::Down => dialog.select(key == Key::Down),
            Key::Tab(backwards) => self.interaction.move_focus(backwards),
            Key::Fullscreen => self.actions.push(Action::ToggleFullscreen),
            Key::Enter | Key::Space if self.interaction.focus.is_some() => {
                dialog.select_focused(self.interaction.focus);
                if !dialog.hold(true) {
                    self.interaction.clicked = self.interaction.focus;
                    self.interaction.pointer = None;
                }
            }
            Key::Enter | Key::Space if dialog.hold(true) => {}
            Key::Enter | Key::Space => {
                if let Some(answer) = dialog.answer() {
                    self.answer(shared, answer);
                }
            }
            _ => {}
        }
    }

    /// Facial recognition is turned off, or was. What is known can be destroyed as well.
    pub(super) fn ask_about_faces(&mut self, shared: &Shared) {
        let mut ask = match shared.preferences.people {
            true => Ask::new("Turn off facial recognition?", "Keep it on")
                .button("Just turn it off", Answer::PeopleOff),
            false => Ask::new("Delete facial data?", "Keep all of it"),
        };
        for what in EraseFaces::ALL {
            ask = ask.button(erased(what)[0], Answer::AskErase(what));
        }
        self.open_dialog(ask);
    }

    pub(super) fn ask_to_erase(&mut self, what: EraseFaces) {
        let [title, text] = erased(what);
        let ask = Ask::new("Are you really sure?", "Cancel")
            .text("This action is destructive and cannot be undone.")
            .text(format!("{title}: {text}"))
            .text("Your photos stay as they are. Memories starts again afterwards")
            .button("Okay", Answer::Erase(what, false))
            .hold();
        let in_backups = !matches!(what, EraseFaces::Model | EraseFaces::Training);
        let ask = match in_backups {
            true => ask
                .warn(Some(
                    "Your backups may still contain this information. Going back to one brings \
                     it back"
                        .into(),
                ))
                .switch(
                    "Delete it in my backups too",
                    "Otherwise no backup is touched",
                    false,
                ),
            false => ask,
        };
        self.open_dialog(ask);
    }

    pub fn ask_to_restore(&mut self, backup: PathBuf, date: Option<&str>) {
        let name = || backup.file_name().unwrap_or_default().to_string_lossy();
        let when = date.map_or_else(|| name().into_owned(), str::to_owned);
        self.panel.side.drawer.open = false;
        let ask = Ask::new("Restore a backup?", "Cancel")
            .text(format!("Go back to the backup {when}?"))
            .text(
                "Groups, stars and settings will be as they were then. The state of now is \
                 kept as a backup",
            )
            .button("Go back", Answer::Restore(backup));
        self.open_dialog(ask);
    }

    pub(super) fn ask_to_forget(&mut self, folder: FolderId) {
        let known = self.scene.snapshot.folder(folder);
        let name = known.and_then(|folder| folder.path.file_name());
        let name = name.map_or("the folder".into(), |name| name.to_string_lossy());
        let ask = Ask::new("Remove this folder?", "Keep")
            .text(format!(
                "Remove {name} from Memories? Files stay on the disk"
            ))
            .text("Groups and stars of its photos are forgotten. There is no undo")
            .button("Remove", Answer::ForgetFolder(folder));
        self.open_dialog(ask);
    }

    /// At once for some photos. For many the user is asked, because a wrong key or
    /// forgotten choice is easily made.
    pub(super) fn do_to_all(&mut self, shared: &mut Shared, photos: Vec<PhotoId>, deed: Deed) {
        let count = photos.len();
        if count <= MANY {
            return do_to(shared, photos, deed);
        }
        let known = &self.scene.snapshot.fields;
        let text = match &deed {
            Deed::Edit(EditChange::Turn(_)) => format!("Turn {count} photos"),
            Deed::Edit(EditChange::Flip(_)) => format!("Flip {count} photos"),
            Deed::Edit(EditChange::Reset) => format!("Take back the changes of {count} photos"),
            Deed::Edit(_) => format!("Paste the changes to {count} photos"),
            Deed::Assign(_, value) => format!("{value} for {count} photos"),
            Deed::Group(names) => format!("{} for {count} photos", names.join(", ")),
            Deed::Unassign(value) => {
                let name = known.value(*value).map_or("", |value| value.name.as_str());
                format!("Take {name} from {count} photos")
            }
            Deed::Clear(field) => {
                let name = known.field(*field).map_or("", |field| field.shown());
                format!("Take the {} from {count} photos", name.to_lowercase())
            }
        };
        let ask = Ask::new("Are you sure?", "No")
            .text(text)
            .text(CAN_UNDO)
            .button("Yes", Answer::Do(photos, deed))
            .unless(Prompt::Many);
        self.ask(shared, ask);
    }

    /// The name of the value that has this name already.
    pub(super) fn taken(&self, field: u32, name: &str) -> Option<String> {
        let known = self.scene.snapshot.fields.with_name(field, name);
        known.map(|value| value.name.clone())
    }

    pub(super) fn pick(&mut self, purpose: Purpose, title: String, text: String) {
        let known = &self.scene.snapshot.fields;
        self.added_to.clear();
        // No keys on the screen for who has typed on others.
        let touch = self.touch && !self.typed;
        let mut picker = Picker::new(purpose, title, text, known, touch);
        picker.begin_with(self.recent_values.clone(), known);
        self.picker = Some(picker);
        self.interaction.focus = None;
    }

    /// "photo", or how many of them.
    pub(super) fn named(photos: &[PhotoId]) -> String {
        match photos.len() {
            1 => "this photo".into(),
            count => format!("{count} photos"),
        }
    }

    /// Asks where new photos come from, and looks for devices meanwhile.
    pub(super) fn open_importing(&mut self, shared: &Shared) {
        // Phones have no folders and no devices to choose from.
        if cfg!(any(target_os = "android", target_os = "ios")) {
            self.actions.push(Action::PickFolder(None));
            return;
        }
        self.close_panels();
        self.close_menu();
        self.importing = Some(Importing::new());
        shared.engine.find_devices();
    }

    pub(crate) fn devices_found(&mut self, devices: &[(Camera, usize)]) {
        if let Some(own) = &mut self.importing {
            own.found(devices);
        }
    }

    pub(super) fn importing_key(&mut self, key: Key) {
        match key {
            Key::Escape => {
                if let Some(own) = &mut self.importing {
                    own.close();
                }
            }
            _ => {
                self.usual_key(key);
            }
        }
    }

    pub(super) fn import_from(&mut self, shared: &mut Shared, source: Source) {
        let action = match source {
            Source::LookAgain => {
                self.importing = Some(Importing::new());
                return shared.engine.find_devices();
            }
            Source::Folder => Some(Action::PickImport),
            Source::Files => Some(Action::PickFiles),
            Source::Lightroom => Some(Action::PickLightroom),
            Source::Device(camera) => {
                shared.bring(camera.folders, Bring::Camera);
                None
            }
        };
        self.actions.extend(action);
        if let Some(own) = &mut self.importing {
            own.close();
        }
    }

    pub(super) fn open_metadata(&mut self, index: usize) {
        self.close_panels();
        let photos = self.acted_on(index);
        self.metadata = Some(Metadata::new(self.scene.photo_id(index), photos));
    }

    /// Keys while that window is open and no picker is in front of it.
    pub(super) fn metadata_key(&mut self, shared: &mut Shared, key: Key) {
        match key {
            Key::Escape => {
                if let Some(own) = &mut self.metadata {
                    own.close();
                }
            }
            Key::Undo | Key::Redo => self.key(shared, key),
            _ => {
                self.usual_key(key);
            }
        }
    }

    /// A line of the window with everything about photos was pressed.
    pub(super) fn edit_line(&mut self, line: Line) {
        let Some(metadata) = &self.metadata else {
            return;
        };
        let (scene, photo) = (&self.scene, metadata.photo);
        let found = (0..scene.base.len()).find(|index| scene.photo_id(*index) == photo);
        // It may be gone, after a change that the search does not find.
        let Some(index) = found else {
            self.metadata = None;
            return;
        };
        match line {
            // One photo can also have the clock of its camera corrected.
            Line::Taken if self.acted_on(index).len() < 2 && self.scene.has_clock(index) => {
                self.pick_time(index);
            }
            Line::Taken => self.pick_shift(index),
            Line::Place => self.pick_place(self.acted_on(index), Vec::new()),
            Line::Device => self.pick_device_name(index),
            Line::Lens => self.pick_lens(index),
            Line::Status => self.pick_status(index),
            Line::Note => self.pick_note(index),
            Line::Keywords => self.pick_keywords(index),
        }
    }

    pub(super) fn pick_note(&mut self, index: usize) {
        let photos = self.acted_on(index);
        let notes = &self.scene.snapshot.photos.notes;
        // Of several, only if all have the same.
        let first = photos.first().and_then(|photo| notes.get(photo));
        let same = photos.iter().all(|photo| notes.get(photo) == first);
        let text = first.filter(|_| same);
        let text = text.map(|text| text.to_string()).unwrap_or_default();
        let title = format!("Note about {}", Self::named(&photos));
        self.pick(Purpose::Note(photos), title, text);
    }

    pub(super) fn pick_status(&mut self, index: usize) {
        let photos = self.acted_on(index);
        let known = &self.scene.snapshot.fields;
        let Some(field) = known.status() else {
            return;
        };
        let given = known.values_of(field).into_iter().any(|value| {
            let has = |photo: &PhotoId| value.photos.binary_search(photo).is_ok();
            photos.iter().any(has)
        });
        let title = format!("Status of {}", Self::named(&photos));
        self.pick(Purpose::Status(photos, field, given), title, String::new());
    }

    /// Changing files of the user is asked for each time, and cannot be switched off.
    pub(super) fn ask_to_write(&mut self, shared: &mut Shared, index: usize) {
        let photos: Vec<PhotoId> = self
            .acted_on(index)
            .into_iter()
            .flat_map(|photo| {
                let files = self.scene.versions.get(&photo).cloned();
                files.unwrap_or(vec![photo])
            })
            .collect();
        let known = &self.scene.snapshot.photos;
        let jpeg = memories_engine::Kind::of("a.jpg");
        let is_jpeg = |photo: &&PhotoId| {
            let row = known.position(**photo);
            row.is_some_and(|row| known.kinds[row][0] == jpeg)
        };
        let changed = photos.iter().filter(is_jpeg).count();
        let others = photos.len() - changed;
        let ask = Ask::new("Write the time into the files?", "Cancel")
            .text(format!(
                "JPEG files that are changed: {changed}. Memories keeps the old date, and \
                 you can put it back in the library settings."
            ))
            .text(format!(
                "Other files: {others}. They are not changed. Each gets a new .xmp file \
                 beside it, if it has none."
            ))
            .button("Write", Answer::WriteTimes(photos));
        self.ask(shared, ask);
    }

    /// For these photos, or all. Asked for each time, as for all files of the user.
    pub(super) fn ask_to_write_beside(
        &mut self,
        shared: &mut Shared,
        photos: Option<Vec<PhotoId>>,
    ) {
        let which = match &photos {
            Some(photos) if photos.len() == 1 => "1 photo".to_owned(),
            Some(photos) => format!("{} photos", photos.len()),
            None => "all photos in the library".to_owned(),
        };
        let ask = Ask::new("Export to .xmp files?", "Cancel")
            .text(format!(
                "Memories writes stars, colors, flags, tags, groups and people of {which} into \
                 small .xmp files beside them. Other programs can read these files."
            ))
            .text("The photos do not change. Locations are not written")
            .text("If another program made an .xmp file for a photo, Memories asks you later")
            .button("Export", Answer::WriteSideFiles(photos, false));
        self.ask(shared, ask);
    }

    /// Once nothing else is asked: what to do with photos that were left out.
    pub(super) fn ask_about_others_files(&mut self, shared: &mut Shared) {
        if shared.others_files.is_empty() || !self.is_main() || self.has_popup() {
            return;
        }
        let photos = std::mem::take(&mut shared.others_files);
        let title = match photos.len() {
            1 => "1 photo has an .xmp file already".to_owned(),
            count => format!("{count} photos have an .xmp file already"),
        };
        let ask = Ask::new(&title, "Leave them")
            .text("Another program made these files, so Memories did not change them")
            .text(
                "Memories can add what is missing in them, such as your tags and groups. All that \
                 is in them now stays, also if it is different",
            )
            .text("It keeps a copy of each old file. You can undo this in the settings")
            .button("Add to them", Answer::WriteSideFiles(Some(photos), true));
        self.ask(shared, ask);
    }
    fn show_list(&mut self, shared: &mut Shared, title: &str, photos: Vec<PhotoId>) {
        let view = memories_engine::View {
            title: title.into(),
            photos,
            value: None,
            criteria: Vec::new(),
        };
        self.open_view(shared, view, false);
    }

    /// Once nothing else is asked: what the user could do without.
    pub(super) fn suggest_cleanup(&mut self, shared: &mut Shared) {
        if shared.spare.is_none() || !self.is_main() || self.has_popup() {
            return;
        }
        let Some(found) = shared.spare.take() else {
            return;
        };
        self.panel.side.drawer.open = false;
        let numbers = &self.scene.numbers;
        let lots = [
            ("Blurred photos", found.blurred),
            ("Screenshots", found.screenshots),
            ("Videos of more than 500 MB", found.videos),
        ];
        let some = numbers.copies > 0 || lots.iter().any(|(_, lot)| !lot.0.is_empty());
        let mut ask = match some {
            true => Ask::new("Clean up", "Close").text(
                "These are only suggestions. Memories removes nothing. Press X to reject a photo, \
                 and search for is:rejected to find all of them",
            ),
            false => Ask::new("There is nothing to clean up", "Close"),
        };
        if found.unseen > 0 {
            ask = ask.text(format!(
                "Memories has not looked at {} yet, because there is no thumbnail",
                counted(found.unseen, "photo")
            ));
        }
        for (title, (photos, size)) in lots {
            if !photos.is_empty() {
                let label = format!("{title}: {} ({})", photos.len(), bytes(size));
                ask = ask.button(&label, Answer::ShowList(title, photos));
            }
        }
        if numbers.copies > 0 {
            let size = bytes(numbers.copies_size);
            let label = format!("Duplicates: {} ({size})", numbers.copies);
            ask = ask.button(&label, Answer::FindDuplicates);
        }
        self.ask(shared, ask);
    }

    /// Once nothing else is asked: which shot of a burst may be the best.
    pub(super) fn suggest_shot(&mut self, shared: &mut Shared) {
        if shared.best_shot.is_none() || !self.is_main() || self.has_popup() {
            return;
        }
        let Some(found) = shared.best_shot.take() else {
            return;
        };
        let place = found
            .shots
            .iter()
            .position(|shot| Some(*shot) == found.best);
        let Some((best, place)) = found.best.zip(place) else {
            return self.show_message("The shots cannot be compared: they cannot be read".into());
        };
        let count = found.shots.len();
        let mut ask = Ask::new(&format!("Shot {} may be the best", place + 1), "Close");
        ask = ask.text(match found.closed {
            0 => format!("It seems to be the sharpest of {count} shots"),
            _ => format!("It seems to be the sharpest of {count} shots without closed eyes"),
        });
        if found.closed > 0 {
            let shots = counted(found.closed, "shot");
            ask = ask.text(format!("Somebody seems to have closed the eyes in {shots}"));
        }
        if found.unread > 0 {
            let shots = counted(found.unread, "shot");
            ask = ask.text(format!("Memories could not read {shots}"));
        }
        let ask = ask
            .text("This is only a suggestion. Nothing changes until you choose")
            .button("Show it", Answer::ShowShot(best))
            .button("Show it for the burst", Answer::BurstTop(found.shots, best));
        self.ask(shared, ask);
    }

    /// Once nothing else is asked: which photos have no copy on the second disk.
    pub(super) fn tell_of_second_disk(&mut self, shared: &mut Shared) {
        if shared.second_disk.is_none() || !self.is_main() || self.has_popup() {
            return;
        }
        let Some(found) = shared.second_disk.take() else {
            return;
        };
        self.panel.side.drawer.open = false;
        let alone = found.alone.len();
        let title = match (alone, found.photos) {
            (_, 0) => "There was nothing to compare".to_owned(),
            (0, _) if found.away > 0 => "All photos that are here have a copy".to_owned(),
            (0, _) => "All photos have a copy".to_owned(),
            (1, _) => "1 photo has no copy".to_owned(),
            _ => format!("{alone} photos have no copy"),
        };
        let mut ask = Ask::new(&title, "Close").text(format!(
            "Memories looked for {} in {}",
            counted(found.photos, "photo"),
            found.folder.display()
        ));
        if found.away > 0 {
            ask = ask.text(format!(
                "{} could not be compared and has no copy there. The disk is not connected, or \
                 the file is gone",
                counted(found.away, "photo")
            ));
        }
        if found.there > 0 {
            ask = ask.text(format!(
                "Photos of the library that are in this folder themselves: {}. Memories did not \
                 look for a copy of them",
                found.there
            ));
        }
        if found.same_disk {
            ask = ask.text(
                "Careful: this folder is on a disk that also has photos of the library. If the \
                 disk breaks, you lose both",
            );
        }
        if alone > 0 {
            ask = ask
                .text(format!(
                    "To copy them, the second disk needs {}. Memories replaces nothing there",
                    bytes(found.bytes)
                ))
                .button("Show them", Answer::ShowPhotos(found.alone))
                .button(
                    "Copy them",
                    Answer::CopyToSecondDisk(found.folder, found.files),
                );
        }
        self.ask(shared, ask);
    }

    /// Asks by how much the time of the chosen photos was wrong.
    pub(super) fn pick_shift(&mut self, index: usize) {
        let photos = self.acted_on(index);
        let pointed = self.scene.photo_id(index);
        self.ask_shift(photos, Some(pointed));
    }

    /// The right time of `pointed` says by how much all of `photos` are moved.
    pub(super) fn ask_shift(&mut self, photos: Vec<PhotoId>, pointed: Option<PhotoId>) {
        let known = &self.scene.snapshot.photos;
        let told = photos
            .iter()
            .any(|photo| known.fact(*photo).taken.is_some());
        let row = pointed.and_then(|photo| known.position(photo));
        let taken = row.map(|row| known.taken[row]);
        let taken = taken.filter(|taken| *taken != memories_engine::NO_DATE);
        let title = match taken {
            Some(taken) => format!(
                "One photo says {}. When was it?",
                memories_engine::time_text(taken)
            ),
            None => "When were these photos taken?".into(),
        };
        let purpose = Purpose::Time(photos, taken, told);
        self.pick(purpose, title, String::new());
    }

    pub(super) fn pick_device_name(&mut self, index: usize) {
        let photos = self.acted_on(index);
        let known = &self.scene.snapshot.fields;
        let named = |field: &&memories_engine::Field| field.name == fields::DEVICE_NAME;
        let field = known.fields.iter().find(named).map_or(0, |field| field.id);
        let given = known.values_of(field).into_iter().any(|value| {
            let has = |photo: &PhotoId| value.photos.binary_search(photo).is_ok();
            photos.iter().any(has)
        });
        let title = format!("Which camera took {}?", Self::named(&photos));
        self.pick(
            Purpose::DeviceName(photos, field, given),
            title,
            String::new(),
        );
    }

    pub(super) fn pick_lens(&mut self, index: usize) {
        let photos = self.acted_on(index);
        let known = &self.scene.snapshot.photos;
        let told = photos.iter().any(|photo| known.fact(*photo).lens.is_some());
        let title = match photos.len() {
            1 => "Which lens took this photo?".into(),
            count => format!("Which lens took these {count} photos?"),
        };
        self.pick(
            Purpose::Lens(photos, lens_names(), told),
            title,
            String::new(),
        );
    }

    pub(super) fn pick_trip(&mut self, photos: Vec<PhotoId>) {
        let title = match photos.len() {
            0 => "Make a trip of a group".into(),
            1 => "Add photo to a trip".into(),
            count => format!("Add {count} photos to a trip"),
        };
        let photos = InPhotos::new(photos, false);
        self.pick(Purpose::Trip(photos), title, String::new());
    }

    /// `near` are likely places: a name, why, and where.
    pub(super) fn pick_place(
        &mut self,
        photos: Vec<PhotoId>,
        near: Vec<(String, String, [i32; 2])>,
    ) {
        let known = &self.scene.snapshot.photos;
        let told = photos
            .iter()
            .any(|photo| known.fact(*photo).place.is_some());
        let title = match photos.len() {
            1 => "Where was this photo taken?".into(),
            count => format!("Where were these {count} photos taken?"),
        };
        self.pick(Purpose::Place(photos, near, told), title, String::new());
    }

    pub(super) fn pick_for_photo(&mut self, index: usize) {
        let photos = self.acted_on(index);
        let title = match photos.len() {
            1 => "Add photo to a group".into(),
            count => format!("Add {count} photos to a group"),
        };
        let photos = InPhotos::new(photos, false);
        self.pick(Purpose::Assign(photos), title, String::new());
    }

    /// Asks for a new name for the group under the mouse, or for that of the selected
    /// photo. Years, places and so on have the names that they have.
    pub(super) fn rename_group(&mut self) {
        let under = self.interaction.hover.and_then(|at| {
            let canvas = self.camera.to_canvas(at);
            group_at(&self.scene, &self.motion, canvas)
        });
        let of_photo = self.subject().map(|index| self.scene.base[index].group);
        let mut groups = [under, of_photo].into_iter().flatten();
        let found = groups.find_map(|group| {
            let group = own_group(&self.scene, group)?;
            own_value(&self.scene, group)
        });
        match found {
            Some(value) => {
                self.close_menu();
                self.pick_name(value);
            }
            None => self.show_message("Only groups that you made can be renamed".into()),
        }
    }

    pub(super) fn pick_name(&mut self, value: u32) {
        let known = self.scene.snapshot.fields.value(value);
        let name = known.map(|v| v.name.clone()).unwrap_or_default();
        self.pick(Purpose::Rename(value), format!("Rename {name}"), name);
    }

    /// Asks when a photo was really taken.
    pub(super) fn pick_time(&mut self, index: usize) {
        if !self.scene.has_clock(index) {
            return;
        }
        let (snapshot, photo) = (&self.scene.snapshot, self.scene.photo_id(index));
        let (photos, row) = (
            &snapshot.photos,
            self.scene.layout.photos[index].row as usize,
        );
        let (device, taken) = (photos.device[row], photos.taken[row]);
        let day = |taken: i64| taken.div_euclid(24 * 60 * 60);
        let mut counts = [0; 2];
        for (other, at) in photos.device.iter().zip(photos.taken.iter()) {
            if *other == device && *at != memories_engine::NO_DATE {
                counts[0] += 1;
                counts[1] += (day(*at) == day(taken)) as usize;
            }
        }
        let known = snapshot.devices.iter().find(|other| other.id == device);
        let name = known.map_or(String::new(), |device| device.name.clone());
        let wrong = WrongClock {
            photo,
            device,
            taken,
            photos: counts,
            is_corrected: snapshot.clocks.iter().any(|clock| clock.device == device),
        };
        let title = format!("When was this photo of {name} taken?");
        let text = memories_engine::time_text(taken);
        self.pick(Purpose::Clock(Box::new(wrong)), title, text);
    }

    pub(super) fn pick_keywords(&mut self, index: usize) {
        let (files, title) = match self.acted_on(index) {
            photos if photos.len() > 1 => {
                let title = format!("Tags of {} photos", photos.len());
                (photos, title)
            }
            _ => (self.scene.copies_of(index), "Tags of this photo".into()),
        };
        let target = Target::Photo(files);
        self.pick(Purpose::Keywords(target), title, String::new());
    }

    /// Asks who is in a photo, or in all that are chosen.
    pub(super) fn pick_people(&mut self, index: usize) {
        let (photos, title) = match self.acted_on(index) {
            photos if photos.len() > 1 => {
                let title = format!("People in {} photos", photos.len());
                (InPhotos::new(photos, false), title)
            }
            _ => {
                let files = self.scene.copies_of(index);
                (InPhotos::new(files, true), "People in this photo".into())
            }
        };
        self.pick(Purpose::People(photos), title, String::new());
    }

    /// Asks which category these photos go into, or only for the name of a new one.
    pub(super) fn pick_category(&mut self, photos: Option<InPhotos>) {
        let title = match photos {
            Some(_) => "Which category?",
            None => "New category",
        };
        self.pick(Purpose::Category(photos), title.into(), String::new());
    }

    /// Picks or rejects photos. `None` takes both away.
    pub(super) fn set_flag(&mut self, shared: &mut Shared, index: usize, flag: Option<bool>) {
        let photos = self.acted_on(index);
        match (flag, self.scene.snapshot.fields.flags()) {
            (None, Some(field)) => self.do_to_all(shared, photos, Deed::Clear(field)),
            (None, None) => {}
            (Some(picked), _) => {
                let value = if picked {
                    fields::PICKED
                } else {
                    fields::REJECTED
                };
                let deed = Deed::Assign(fields::FLAG.into(), value.into());
                self.do_to_all(shared, photos, deed);
            }
        }
    }

    /// 0 takes the stars away.
    pub(super) fn set_stars(&mut self, shared: &mut Shared, index: usize, stars: u8) {
        let photos = self.acted_on(index);
        match stars {
            0 => self.do_to_all(shared, photos, Deed::Clear(fields::RATING)),
            _ => {
                let value = "★".repeat(stars.min(5).into());
                self.do_to_all(shared, photos, Deed::Assign("Rating".into(), value));
            }
        }
    }

    /// At once if there is a folder for it, and otherwise the user is asked for one.
    pub(super) fn export(
        &mut self,
        shared: &mut Shared,
        photos: Vec<PhotoId>,
        format: ExportFormat,
    ) {
        match shared.preferences.export.folder.clone() {
            Some(folder) => shared.engine.export(photos, format, folder),
            None => {
                let what = Some((photos, format));
                self.actions.push(Action::PickExportFolder(what));
            }
        }
    }

    pub(super) fn set_color(&mut self, shared: &mut Shared, index: usize, color: Option<u8>) {
        let photos = self.acted_on(index);
        let colors = self.scene.snapshot.fields.values_of(fields::COLOR);
        let deed = match color.and_then(|n| colors.get(n as usize)) {
            None => Deed::Clear(fields::COLOR),
            Some(value) => Deed::Assign("Color".into(), value.name.clone()),
        };
        self.do_to_all(shared, photos, deed);
    }
}

/// Whether a space at the end finishes a word that can be searched for. In quotes it is part
/// of a name, and behind "or" the next word is still missing.
fn completes_word(text: &str) -> bool {
    let word = text.split_whitespace().next_back().unwrap_or_default();
    let joins = ["and", "or", "xor", "not"];
    text.ends_with(char::is_whitespace)
        && text.matches('"').count().is_multiple_of(2)
        && !word.is_empty()
        && !word.ends_with([':', '(', '!', '&', '|', '^'])
        && !joins.iter().any(|join| word.eq_ignore_ascii_case(join))
}
