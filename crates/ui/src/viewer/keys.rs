//! What keys do.

use super::*;
use crate::shared::Absence;

impl Viewer {
    /// What these keys do on every page and card: Tab goes to the next control, Enter and the
    /// space bar press it, Escape leaves it, and F11 fills the screen. Returns whether it was
    /// one of them.
    pub(super) fn usual_key(&mut self, key: Key) -> bool {
        let focus = self.interaction.focus;
        match key {
            Key::Tab(backwards) => self.interaction.move_focus(backwards),
            Key::Fullscreen => self.actions.push(Action::ToggleFullscreen),
            Key::Escape if focus.is_some() => self.interaction.focus = None,
            Key::Enter | Key::Space if focus.is_some() => {
                self.interaction.clicked = focus;
                self.interaction.pointer = None;
            }
            _ => return false,
        }
        true
    }

    pub(super) fn key(&mut self, shared: &mut Shared, key: Key) {
        let center = [self.size[0] / 2.0, self.size[1] / 2.0];
        let step = 0.25 * self.size[0].min(self.size[1]);
        match key {
            Key::Tab(_) | Key::Enter | Key::Fullscreen => {}
            // Taken before.
            Key::Forward => return,
            // There is nothing more to do about one that another window has.
            Key::Escape if matches!(shared.absence, Some(Absence::InUse(_))) => {
                shared.set_absence(Some(Absence::Closed));
            }
            _ if shared.absence.is_some() => return,
            _ => {}
        }
        if self.review.as_ref().is_some_and(Reviewing::is_open) {
            return self.review_key(shared, key);
        }
        if self.resolving.as_ref().is_some_and(Resolving::is_open) {
            return self.resolve_key(shared, key);
        }
        if self.merges.as_ref().is_some_and(Merges::is_open) {
            return self.merges_key(shared, key);
        }
        if self.people.as_ref().is_some_and(PeopleView::is_open) {
            return self.people_key(shared, key);
        }
        if self.groups.as_ref().is_some_and(GroupsView::is_open) {
            return self.groups_key(shared, key);
        }
        if self.trips.as_ref().is_some_and(TripsView::is_open) {
            return self.trips_key(shared, key);
        }
        if self.editor.as_ref().is_some_and(Editor::is_open) {
            return self.editor_key(shared, key);
        }
        if self.show.as_ref().is_some_and(Show::is_open) {
            return self.show_key(key);
        }
        if key == Key::Original {
            if let Some(index) = self.open_changed() {
                self.open_original(shared, index);
            }
            return;
        }
        if self.sorter().is_some() {
            return self.sort_key(shared, key);
        }
        if self.map().is_some() {
            return self.map_key(shared, key);
        }
        match key {
            Key::Left | Key::Right if self.interaction.is_slider(self.interaction.focus) => {
                self.interaction.nudge += if key == Key::Left { -1 } else { 1 };
            }
            Key::Left | Key::Right if self.focused.is_some() && !self.is_single() => {
                let index = self.focused.unwrap_or(0);
                let next = if key == Key::Left {
                    index.checked_sub(1)
                } else {
                    Some(index + 1).filter(|i| *i < self.scene.base.len())
                };
                if next.is_some() {
                    self.open_photo(next);
                }
            }
            Key::Tilt(right) if self.eyes.is_deep() => self.eyes.nudge(right),
            // As without shift.
            Key::Tilt(right) => self.key(shared, if right { Key::Right } else { Key::Left }),
            Key::Space if self.interaction.focus.is_none() && self.screen.is_ready() => {
                self.screen.toggle();
            }
            // As in most programs.
            Key::Space => self.key(shared, Key::Enter),
            Key::Eyes => {
                let ready = |(_, file)| shared.pairs.is_ready(file);
                if self.eyes.subject.is_some_and(ready) {
                    let mode = self.eyes.mode.unwrap_or(Mode::Left);
                    self.eyes.choose(mode.next());
                }
            }
            Key::Left => self.camera.glide(-step, 0.0),
            Key::Right => self.camera.glide(step, 0.0),
            Key::Up => self.camera.glide(0.0, -step),
            Key::Down => self.camera.glide(0.0, step),
            Key::Plus | Key::Minus if self.interaction.focus == Some(timeline::BAR) => {
                let by = if key == Key::Plus { 1 } else { -1 };
                if self.timeline.widen(by, &self.scene.timeline) {
                    self.show_marked();
                }
            }
            Key::Plus | Key::Minus if self.scrolls() => {
                self.close_menu();
                self.step_grid(shared, center, key == Key::Plus);
            }
            Key::Plus | Key::Minus => {
                self.close_menu();
                let by = if key == Key::Plus { 1.6 } else { 1.0 / 1.6 };
                self.camera.zoom_to(center, by);
            }
            Key::Fit => {
                self.close_menu();
                // What is large counts, then what was chosen, then what the mouse is on.
                let index = self.looked_at().or(self.subject());
                let index = index.or(self.motion.hovered()).or_else(|| {
                    let middle = self.camera.to_canvas(center);
                    nearest_photo(&self.scene, &self.motion, middle)
                });
                if index.is_some() {
                    self.open_photo(index);
                }
            }
            Key::Search if self.is_main() => self.open_search(),
            Key::Select if self.choosing.active => {
                self.ways_open = false;
                self.choosing.stop();
            }
            Key::Select if self.is_single() => self.choosing.active = false,
            Key::Select => self.start_choosing(shared),
            Key::SelectAll if !self.is_single() => self.choose_all(),
            Key::Invert if !self.is_single() => self.choosing.invert(&self.scene),
            Key::SelectAll | Key::Invert => {}
            Key::Flag(flag) => {
                let Some(index) = self.acted() else {
                    return;
                };
                self.motion.shake(index, CLICKED);
                let mark = self.scene.marks.get(&self.scene.photo_id(index));
                let same = mark.is_some_and(|mark| mark.picked == Some(flag));
                self.set_flag(shared, index, (!same).then_some(flag));
                // On to the next one, to go through many quickly.
                let next = Some(index + 1).filter(|i| *i < self.scene.base.len());
                if self.focused.is_some() && !same && next.is_some() && self.choosing.is_empty() {
                    self.open_photo(next);
                }
            }
            Key::Digit(n) if self.acted().is_some() => {
                let index = self.acted().unwrap_or(0);
                self.motion.shake(index, CLICKED);
                match n.checked_sub(6) {
                    None => self.set_stars(shared, index, n),
                    // The same key again takes it away.
                    Some(color) => {
                        let mark = self.scene.marks.get(&self.scene.photo_id(index));
                        let same = mark.is_some_and(|mark| mark.color == Some(color));
                        self.set_color(shared, index, (!same).then_some(color));
                    }
                }
            }
            Key::Turn(clockwise) => {
                if let Some(index) = self.acted() {
                    self.change_photos(shared, index, EditChange::Turn(clockwise));
                }
            }
            Key::Edit => {
                if let Some(index) = self.subject() {
                    self.open_editor(shared, index);
                }
            }
            Key::Slides => self.start_usual_show(shared),
            Key::Random if !self.is_single() => self.open_random(None),
            Key::Random => {}
            Key::RandomBack => self.random_back(),
            Key::Map if !self.is_single() => self.open_map_at_photo(shared),
            Key::Map => {}
            Key::Sort if !self.is_single() => self.open_usual_sorter(),
            Key::Sort => {}
            Key::CopyFile => {
                if let Some(index) = self.acted() {
                    self.copy_original(shared, index);
                }
            }
            Key::CopyJpeg => {
                if let Some(index) = self.acted() {
                    self.copy_as_jpeg(shared, index);
                }
            }
            // Taken above.
            Key::Original => {}
            Key::PasteEdit => {
                if let Some(index) = self.acted() {
                    self.paste_edit(shared, index);
                }
            }
            Key::Keywords => {
                if let Some(index) = self.acted() {
                    self.pick_keywords(index);
                }
            }
            Key::AddToGroup => {
                if let Some(index) = self.acted() {
                    self.pick_for_photo(index);
                }
            }
            Key::NextTab(backwards) if self.tabs.open => {
                let count = self.tabs.titles.len();
                let step = if backwards { count - 1 } else { 1 };
                let next = (self.tabs.active + step) % count;
                self.actions.push(Action::SelectTab(next));
            }
            Key::CloseTab if !self.is_main() => self.actions.push(Action::CloseWindow),
            Key::Digit(1..) | Key::Backspace | Key::EraseWord | Key::Cut => {}
            Key::NextTab(_) | Key::CloseTab => {}
            Key::Home | Key::Digit(0) => {
                (self.focused, self.selected) = (None, None);
                self.camera.show_all();
                self.camera.turn_upright();
            }
            Key::Escape if self.close_arrival() || self.close_menu() => {}
            Key::Escape if self.interaction.focus.is_some() => self.interaction.focus = None,
            Key::Escape if self.setup => self.setup = false,
            Key::Escape
                if self.panel.is_open() || self.help.is_open() || self.arrivals.is_open() =>
            {
                self.close_panels()
            }

            Key::Escape if self.choosing.is_on() => self.choosing.stop(),
            Key::Escape if self.timeline.is_marked() => self.timeline.clear(),
            // Back to everything.
            Key::Escape if !self.scene.search.is_empty() && self.shows_all() => {
                self.search_for(shared, "");
                self.cleared_search = true;
            }
            Key::Escape if !self.is_main() && self.shows_all() => {
                self.actions.push(Action::CloseWindow);
            }
            // An open photo stays selected.
            Key::Escape if self.focused.is_none() && self.selected.is_some() => {
                self.selected = None;
            }
            Key::Escape => self.go_out(),
            Key::Menu => {
                let at = self.subject().map(|index| self.photo_position(index));
                // It may have been moved out of the window since.
                let inside = |at: &Point| (0..2).all(|i| (0.0..self.size[i]).contains(&at[i]));
                self.open_menu(at.filter(inside).unwrap_or(center));
            }
            Key::Enter => match self.interaction.focus {
                Some(id) => {
                    self.interaction.clicked = Some(id);
                    self.interaction.pointer = None;
                }
                // Without a selection the photo in the middle, for use without a
                // pointer.
                None => {
                    let middle = self.camera.to_canvas(center);
                    let photo = self.subject();
                    let photo = photo.or_else(|| nearest_photo(&self.scene, &self.motion, middle));
                    self.open_photo(photo);
                }
            },
            Key::Tab(backwards) => {
                self.interaction.move_focus(backwards);
                if let Some(rect) = self.interaction.focused_rect() {
                    if self.panel.is_open() {
                        self.panel.reveal(rect, self.size, self.scale);
                    }
                }
            }
            Key::Rename => self.rename_group(),
            Key::Undo => shared.engine.undo(),
            Key::Redo => shared.engine.redo(),
            Key::Help => self.toggle_help(),
            Key::Debug => shared.set_overlay(!shared.overlay.is_on()),
            Key::Profile => shared.toggle_recording(),
            // The rest concerns the whole library.
            Key::Fullscreen => self.actions.push(Action::ToggleFullscreen),
            _ if !self.is_main() => {}
            Key::Settings => self.toggle_settings(),
            Key::Timeline => self.toggle_timeline(shared),
            Key::Grid if self.is_single() => {}
            Key::Grid => self.toggle_grid(shared),
            Key::GroupColors => self.toggle_group_colors(shared),
            Key::Groups => self.open_groups(None),
            Key::Trips => self.open_trips(shared, None),
            Key::AddFolder => self.actions.push(Action::PickFolder(None)),
            Key::Import => self.open_importing(shared),
            Key::People if shared.preferences.people => self.open_people(shared, None),
            Key::People => {}
            Key::Rescan => shared.rescan(),
            Key::FindDuplicates => shared.engine.find_duplicates(),
            // Only in the review, see `review_key`.
            Key::Remove => {}
            Key::Search | Key::Forward => {}
        }
    }
}
