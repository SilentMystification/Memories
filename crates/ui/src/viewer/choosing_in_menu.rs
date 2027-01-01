//! What a choice in a menu does.

use super::*;

/// So many random photos can be gone back to.
const MOST_RANDOMS: usize = 500;

impl Viewer {
    /// Picks this shot, and no other of the same burst.
    pub(super) fn show_for_burst(&mut self, shared: &mut Shared, shots: &[PhotoId], best: PhotoId) {
        let marks = &self.scene.marks;
        let picked = |id: &&PhotoId| marks.get(id).is_some_and(|m| m.picked == Some(true));
        let others = shots.iter().filter(|id| **id != best).filter(picked);
        let others: Vec<PhotoId> = others.copied().collect();
        if let Some(field) = self.scene.snapshot.fields.flags() {
            if !others.is_empty() {
                shared.engine.clear(others, field);
            }
        }
        let (field, value) = (fields::FLAG, fields::PICKED);
        shared.engine.assign(vec![best], field, value);
        self.show_message("It stands for the burst now".into());
    }

    pub(super) fn choose(&mut self, shared: &mut Shared, choice: Choice) {
        let window = matches!(choice, Choice::PhotoWindow(_) | Choice::GroupWindow(_));
        if Self::leaves_show(&choice) {
            self.show = None;
        }
        match choice {
            Choice::AssignPhoto(index) => self.pick_for_photo(index),
            Choice::AssignGroup(index) => {
                let photos = self.scene.photos_in(index);
                let name = &self.scene.labels[index as usize];
                let title = format!("Add {} photos of {name} to a group", photos.len());
                let photos = InPhotos::new(photos, false);
                self.pick(Purpose::Assign(photos), title, String::new());
            }
            Choice::AssignPhotoAgain(index) => {
                let photos = self.acted_on(index);
                self.do_to_all(shared, photos, Deed::Group(self.last_known()));
            }
            Choice::AssignGroupAgain(index) => {
                let photos = self.scene.photos_in(index);
                self.do_to_all(shared, photos, Deed::Group(self.last_known()));
            }
            Choice::UnassignLast(index) => {
                let names = self.last_known();
                let photo = self.scene.photo_id(index);
                let known = &self.scene.snapshot.fields;
                for name in &names {
                    if let Some(value) = known.with_name(fields::GROUP, name) {
                        shared.engine.unassign(vec![photo], value.id);
                    }
                }
                let title = format!("Photo removed from {}", names.join(", "));
                shared.notices.confirm_photo(&title, photo);
                shared.engine.locate(photo);
            }
            Choice::PeopleInPhoto(index) => self.pick_people(index),
            Choice::PeopleInGroup(index) => {
                let photos = self.scene.photos_in(index);
                let name = &self.scene.labels[index as usize];
                let title = format!("People in {} photos of {name}", photos.len());
                let photos = InPhotos::new(photos, false);
                self.pick(Purpose::People(photos), title, String::new());
            }
            Choice::TagPhoto(index) => self.pick_keywords(index),
            Choice::NewCategory => self.pick_category(None),
            Choice::CategoryOfPhoto(index) => {
                let photos = self.acted_on(index);
                let photos = match photos.len() {
                    1 => InPhotos::new(self.scene.copies_of(index), true),
                    _ => InPhotos::new(photos, false),
                };
                self.pick_category(Some(photos));
            }
            Choice::CategoryOfGroup(index) => {
                let photos = InPhotos::new(self.scene.photos_in(index), false);
                self.pick_category(Some(photos));
            }
            Choice::Unassign(index, value) => {
                let photos = vec![self.scene.photo_id(index)];
                shared.engine.unassign(photos, value);
            }
            Choice::ColorGroup(value, color) => shared.engine.color_group(value, color),
            Choice::EmblemGroup(value, emblem) => shared.engine.emblem_of_group(value, emblem),
            Choice::Groups(value) => self.open_groups(value),
            Choice::Trips(value) => {
                if let Some(own) = &mut self.groups {
                    own.close();
                }
                self.open_trips(shared, value);
            }
            Choice::PhotoToTrip(index) => {
                let photos = self.acted_on(index);
                self.pick_trip(photos);
            }
            Choice::GroupToTrip(index) => self.pick_trip(self.scene.photos_in(index)),
            Choice::SortChosen(_) => self.open_usual_sorter(),
            Choice::Sort(index) => {
                let name = self.scene.layout.groups[index as usize].name;
                self.open_sorter(slideshow::Source::Group(name), None);
            }
            Choice::OnMap(index) => {
                let photo = self.scene.photo_id(index);
                self.open_map(shared, Some(photo));
            }
            Choice::SlidesChosen(_) => self.start_usual_show(shared),
            Choice::Random(index) => self.open_random(Some(index)),
            Choice::RandomBack => self.random_back(),
            Choice::OpenLibrary { new_window } => {
                self.actions.push(Action::OpenLibrary { new_window });
            }
            Choice::UsualLibrary => self.actions.push(Action::NewPlace),
            Choice::Recent(i) => {
                let folder = shared.recent.get(i).cloned();
                self.actions.extend(folder.map(Action::OpenRecent));
            }
            Choice::BackUp => shared.engine.back_up(),
            Choice::Rescan => shared.rescan(),
            Choice::CleanUp => shared.clean_up(),
            Choice::FindDuplicates => shared.engine.find_duplicates(),
            Choice::Metadata(index) => self.open_metadata(index),
            Choice::Slides(index) => {
                let group = &self.scene.layout.groups[index as usize];
                let name = group.name;
                let title = self.scene.labels[index as usize].clone();
                if !self.windows {
                    return self.start_show(shared, slideshow::Source::Group(name), None);
                }
                // In a window of its own, which can go to another screen.
                let value = whole_value(&self.scene, index);
                let view = View {
                    title: title.clone(),
                    photos: match value {
                        Some(_) => Vec::new(),
                        None => self.scene.photos_in(index),
                    },
                    value,
                    criteria: Vec::new(),
                };
                let id = shared.new_view();
                self.actions.push(Action::OpenSlides(id, title));
                shared.open_view(id, view);
            }
            Choice::Turn(index, clockwise) => {
                self.change_photos(shared, index, EditChange::Turn(clockwise));
            }
            Choice::Flip(index, flip) => {
                self.change_photos(shared, index, EditChange::Flip(flip));
            }
            Choice::Edit(index) => self.open_editor(shared, index),
            Choice::CopyEdit(index) => self.copy_edit(shared, index),
            Choice::PasteEdit(index) => self.paste_edit(shared, index),
            Choice::CorrectLens(index) => {
                let photos = self.acted_on(index);
                shared.engine.correct_lenses(photos);
            }
            Choice::ResetEdit(index) => self.change_photos(shared, index, EditChange::Reset),
            Choice::ExportPhoto(index, format) => {
                let photos = self.acted_on(index);
                self.export(shared, photos, format);
            }
            Choice::ExportGroup(index, format) => {
                let photos = self.scene.photos_in(index);
                self.export(shared, photos, format);
            }
            Choice::FindOriginal(index) => {
                self.show_message("Looking for the original…".into());
                shared.engine.find_original(self.scene.photo_id(index));
            }
            Choice::WriteTime(index) => self.ask_to_write(shared, index),
            Choice::WriteBeside(index) => {
                let photos = self.acted_on(index);
                self.ask_to_write_beside(shared, Some(photos));
            }
            Choice::CorrectGroupTime(index) => {
                let photos = self.scene.photos_in(index);
                let known = &self.scene.snapshot.photos;
                let dated = |photo: &PhotoId| {
                    let taken = known.taken[known.position(*photo)?];
                    (taken != memories_engine::NO_DATE).then_some(*photo)
                };
                let first = photos.iter().find_map(dated);
                self.ask_shift(photos, first);
            }
            Choice::TagGroup(index) => {
                let title = format!("Tags of {}", self.scene.labels[index as usize]);
                if let Some(thing) = self.scene.thing(index) {
                    let purpose = Purpose::Keywords(Target::Thing(thing));
                    self.pick(purpose, title, String::new());
                }
            }
            Choice::Keyword(value) => {
                let known = self.scene.snapshot.fields.value(value);
                let view = View {
                    title: known.map_or(String::new(), |value| value.name.clone()),
                    photos: Vec::new(),
                    value: Some(value),
                    criteria: self.scene.criteria.clone(),
                };
                self.open_view(shared, view, window);
            }
            Choice::Clock(index) => self.pick_time(index),
            Choice::Rename(value) => {
                self.pick_name(value);
            }
            Choice::Nest(value) => {
                let known = &self.scene.snapshot.fields;
                let name = known.value(value).map_or("", |value| value.name.as_str());
                let title = format!("Which group should {name} be in?");
                let inside = groups_around(known, fields::GROUP).contains_key(&value);
                self.pick(Purpose::Nest(value, inside), title, String::new());
            }
            Choice::MergeGroup(value) => {
                let known = &self.scene.snapshot.fields;
                let name = known.value(value).map_or("", |value| value.name.as_str());
                let title = format!("Which group should {name} become part of?");
                self.pick(Purpose::MergeInto(value), title, String::new());
            }
            Choice::Merges(value) => self.open_merges(value),
            Choice::CopyFiles(index) => self.copy_original(shared, index),
            Choice::GoToFile(index) => self.ask_for_file(shared, index, Wanted::Shown),
            Choice::CopyPath(index) => self.ask_for_file(shared, index, Wanted::Path),
            Choice::CopyFolder(index) => self.ask_for_file(shared, index, Wanted::Folder),
            Choice::CopyJpeg(index) => self.copy_as_jpeg(shared, index),
            Choice::CopyFile(which) => {
                let files = std::mem::take(&mut self.to_copy).into_iter();
                let files = files.map(|(path, _)| path).enumerate();
                let chosen = files.filter(|(i, _)| which.is_none_or(|which| which == *i));
                self.copy_files(chosen.map(|(_, path)| path).collect());
            }
            Choice::CopyText(index) => {
                let page = self.scene.words.pages.get(&self.scene.photo_id(index));
                if let Some(page) = page {
                    self.actions.push(Action::Copy(page.text()));
                    self.show_message("The text is copied".into());
                }
            }
            Choice::Faces(index) => {
                let photo = self.scene.photo_id(index);
                self.open_people(shared, Some(photo));
            }
            Choice::Delete(value) => {
                let known = self.scene.snapshot.fields.value(value);
                let name = known.map_or("", |value| value.name.as_str());
                let ask = Ask::new("Delete this group?", "Keep")
                    .text(format!("Delete {name}? The photos stay"))
                    .text(CAN_UNDO)
                    .button("Delete", Answer::Delete(value))
                    .unless(Prompt::DeleteGroup);
                self.ask(shared, ask);
            }
            Choice::Stars(index, stars) => self.set_stars(shared, index, stars),
            Choice::Color(index, color) => self.set_color(shared, index, color),
            Choice::Photo(index) => self.open_photo(Some(index)),
            Choice::PhotoWindow(index) if self.acted_on(index).len() < 2 => {
                let photo = self.scene.photo_id(index);
                let view = View {
                    title: self.photo_text(index),
                    photos: self.around(index),
                    value: None,
                    criteria: Vec::new(),
                };
                self.open_view(shared, view, window);
                shared.begin_at(photo);
            }
            Choice::PhotoWindow(index) | Choice::PhotoTab(index) => {
                let photos = self.acted_on(index);
                let view = View {
                    title: match photos.len() {
                        1 => self.photo_text(index),
                        count => format!("{count} photos"),
                    },
                    photos,
                    value: None,
                    criteria: Vec::new(),
                };
                self.open_view(shared, view, window);
            }
            Choice::Details(index) => {
                self.show_message(self.photo_text(index));
                let photo = self.scene.photo_id(index);
                self.asked = Some(photo);
                shared.engine.locate(photo);
            }
            Choice::Flag(index, flag) => self.set_flag(shared, index, flag),
            Choice::Burst(index) => {
                let shots = self.scene.bursts.get(&self.scene.photo_id(index));
                let view = View {
                    title: "Burst".into(),
                    photos: shots.cloned().unwrap_or_default(),
                    value: None,
                    criteria: Vec::new(),
                };
                self.open_view(shared, view, window);
                shared.burst_opened();
            }
            Choice::BestShot(index) => {
                let shots = self.scene.bursts.get(&self.scene.photo_id(index)).cloned();
                let shots = shots.unwrap_or_default();
                self.show_message(format!("Comparing {} shots", shots.len()));
                shared.engine.best_shot(shots);
            }
            Choice::BurstTop(index) => {
                let photo = self.scene.photo_id(index);
                let shown = (0..self.scene.layout.photos.len()).map(|i| self.scene.photo_id(i));
                self.show_for_burst(shared, &shown.collect::<Vec<_>>(), photo);
            }
            Choice::Merge(index, true) => {
                let mut photos = self.acted_on(index);
                photos.retain(|photo| {
                    let merged = self.scene.snapshot.photos.edit(*photo).merged;
                    self.scene.brackets.contains_key(photo) && !merged
                });
                let what = match photos.len() {
                    1 => "Merging the exposures".to_owned(),
                    count => format!("Merging the exposures of {count} pictures"),
                };
                self.show_message(format!("{what}. The files stay as they are"));
                shared.engine.merge(photos);
            }
            Choice::Merge(index, false) => {
                let mut photos = self.acted_on(index);
                photos.retain(|photo| self.scene.snapshot.photos.edit(*photo).merged);
                shared.engine.edit(photos, EditChange::Merged(false));
            }
            Choice::More => {}
            Choice::Bracket(index) => {
                let shots = self.scene.brackets.get(&self.scene.photo_id(index));
                let view = View {
                    title: "Exposures".into(),
                    photos: shots.cloned().unwrap_or_default(),
                    value: None,
                    criteria: Vec::new(),
                };
                self.open_view(shared, view, window);
            }
            Choice::Copies(index) => {
                let view = View {
                    title: "Versions".into(),
                    photos: self.scene.copies_of(index),
                    value: None,
                    criteria: Vec::new(),
                };
                self.open_view(shared, view, window);
            }
            Choice::Review(index) => {
                if let Some(photo) = self.scene.photo_at(index) {
                    self.open_review(shared, Some(photo));
                }
            }
            Choice::Group(index) => {
                self.focused = None;
                self.show_group(index);
            }
            Choice::GroupWindow(index) | Choice::GroupTab(index) => {
                let group = &self.scene.layout.groups[index as usize];
                // One of the user keeps up with what is added to it.
                let value = whole_value(&self.scene, index);
                let photos = match value {
                    Some(_) => Vec::new(),
                    None => self.scene.photos_in(index),
                };
                // What is grouped inside stays grouped in a tab. A window shows one photo after
                // the other, through all of them.
                let depth = if window {
                    usize::MAX
                } else {
                    group.depth as usize
                };
                let inner = self.scene.criteria.iter().skip(depth);
                let first = (window && !group.photos.is_empty())
                    .then(|| self.scene.photo_id(group.photos.start as usize));
                let view = View {
                    title: self.scene.labels[index as usize].clone(),
                    photos,
                    value,
                    criteria: inner.copied().collect(),
                };
                self.open_view(shared, view, window);
                if let Some(photo) = first {
                    shared.begin_at(photo);
                }
            }
        }
    }

    pub(super) fn open_view(&mut self, shared: &mut Shared, view: View, window: bool) {
        let id = shared.new_view();
        let title = view.title.clone();
        self.actions.push(if window {
            Action::OpenWindow(id, title)
        } else {
            Action::OpenTab(id, title)
        });
        shared.open_view(id, view);
    }

    /// The photo and those of its group, for a window in which one goes on to them.
    fn around(&self, index: usize) -> Vec<PhotoId> {
        /// On each side. Nobody goes further by hand, and a window with a million takes long.
        const MOST: usize = 2_000;
        let group = self.scene.base[index].group as usize;
        let all = self.scene.layout.groups[group].photos.clone();
        let first = (all.start as usize).max(index.saturating_sub(MOST));
        let end = (all.end as usize).min(index + MOST);
        let mut photos: Vec<PhotoId> = (first..end).map(|i| self.scene.photo_id(i)).collect();
        // One that stands elsewhere for others is still among them.
        photos.push(self.scene.photo_id(index));
        photos.sort_unstable();
        photos.dedup();
        photos
    }

    pub(super) fn show_group(&mut self, index: u32) {
        if self.scene.layout.is_grid() {
            return self.show_group_in_grid(index as usize);
        }
        let group = &self.scene.layout.groups[index as usize];
        let ([x, y], size) = (self.motion.group(index as usize), group.radius * 2.1);
        self.camera.fly_to_round(x, y, size);
    }

    pub(super) fn open_photo(&mut self, index: Option<usize>) {
        self.focused = index;
        self.selected = index;
        self.hold_grid();
        if let Some(photo) = index.and_then(|i| self.scene.base.get(i)) {
            let [x, y] = self.motion.photo(&self.scene, index.unwrap_or(0));
            self.camera
                .fly_to(x, y, photo.width as f64, photo.height as f64);
            self.opened_zoom = self.camera.target().zoom;
        }
    }

    /// Fills the window with any of the photos, or of those of a group, but the one that
    /// it shows already.
    pub(super) fn open_random(&mut self, group: Option<u32>) {
        let photos = match group {
            Some(group) => self.scene.layout.groups[group as usize].photos.clone(),
            None => 0..self.scene.base.len() as u32,
        };
        let shown = self.focused.map(|index| index as u32);
        let shown = shown.filter(|index| photos.contains(index));
        let others = photos.len() as u64 - shown.is_some() as u64;
        if others == 0 {
            return;
        }
        // The time differs from one press to the next, spread out over all bits.
        let random =
            (self.now.to_bits() ^ (self.id as u64) << 40).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut index = photos.start + ((random >> 32) % others) as u32;
        if shown.is_some_and(|shown| index >= shown) {
            index += 1;
        }
        if self.randoms.len() == MOST_RANDOMS {
            self.randoms.remove(0);
        }
        self.randoms.push(self.scene.photo_id(index as usize));
        self.open_photo(Some(index as usize));
    }

    /// The random photo to go back to: the last one that is shown here and not open now. Its
    /// place in the list, and in the scene.
    pub(super) fn random_before(&self) -> Option<(usize, usize)> {
        let open = self.focused.map(|index| self.scene.photo_id(index));
        let is_open = open.is_some() && self.randoms.last() == open.as_ref();
        let last = self.randoms.len() - is_open as usize;
        let known = self.randoms[..last].iter().enumerate();
        let places: HashMap<PhotoId, usize> = known.map(|(at, photo)| (*photo, at)).collect();
        if places.is_empty() {
            return None;
        }
        let all = 0..self.scene.base.len();
        let found = all.filter_map(|i| Some((*places.get(&self.scene.photo_id(i))?, i)));
        found.max().filter(|(_, i)| Some(*i) != self.focused)
    }

    /// Back to the random photo before, and with the next press to the one before that.
    pub(super) fn random_back(&mut self) {
        if let Some((at, index)) = self.random_before() {
            self.randoms.truncate(at + 1);
            self.open_photo(Some(index));
        }
    }

    /// One level up: from a photo to its group, from a group to its parent.
    pub(super) fn go_out(&mut self) {
        if self.scene.layout.is_grid() && !self.is_single() {
            return match self.focused {
                Some(_) => self.leave_photo(),
                None => self.camera.show_all(),
            };
        }
        let target = self.camera.target();
        if self.focused.take().is_some() {
            if let Some(group) = group_at(&self.scene, &self.motion, [target.x, target.y]) {
                return self.show_group(group);
            }
        }
        // The smallest group around the view that is larger than the window.
        let window = self.size[0].min(self.size[1]) as f64 / target.zoom;
        let mut group = group_at(&self.scene, &self.motion, [target.x, target.y]);
        while let Some(index) = group {
            let entry = &self.scene.layout.groups[index as usize];
            if entry.radius * 2.0 > window * 1.05 {
                return self.show_group(index);
            }
            group = (index > 0).then_some(entry.parent);
        }
        self.camera.show_all();
    }

    /// There is nothing further out to go to.
    pub(super) fn shows_all(&self) -> bool {
        if self.scrolls() {
            return self.camera.is_at_top();
        }
        let target = self.camera.target();
        let window = self.size[0].min(self.size[1]) as f64 / target.zoom;
        self.scene.base.len() <= 1 || self.camera.extent * 2.0 <= window * 1.05
    }

    pub(super) fn photo_text(&self, index: usize) -> String {
        let snapshot = &self.scene.snapshot;
        let row = self.scene.layout.photos[index].row as usize;
        let photos = &snapshot.photos;
        let mut parts = Vec::new();
        let taken = photos.taken[row];
        if let Some(day) = Criterion::Day.date_label(day_of(taken)) {
            let minutes = taken.rem_euclid(86_400) / 60;
            parts.push(format!("{day} {:02}:{:02}", minutes / 60, minutes % 60));
        }
        parts.extend(metadata::place_of(photos, row));
        parts.extend(snapshot.device_name(photos.device[row]).map(str::to_owned));
        parts.push(format!("{} × {}", photos.width[row], photos.height[row]));
        parts.extend(exposure(&photos.shot[row]));
        let lens = snapshot
            .lenses
            .iter()
            .find(|lens| lens.id == photos.lens[row]);
        parts.extend(lens.map(|lens| lens.name.clone()));
        let imports = &snapshot.imports;
        let import = imports
            .iter()
            .find(|import| import.id == photos.import[row]);
        parts.extend(import.map(import_label));
        let values = self.scene.values(index);
        parts.extend(values.iter().map(|value| value.name.clone()));
        let kinds = self.scene.kinds(index);
        parts.extend((!kinds.is_empty()).then(|| kinds.join(" + ")));
        let length = self.scene.duration(index);
        parts.extend((length > 0).then(|| video::length(length)));
        // Long ones would hide the photo.
        let short = |text: &std::sync::Arc<str>| {
            let line: Vec<&str> = text.split_whitespace().collect();
            let line = line.join(" ");
            match line.char_indices().nth(120) {
                Some((end, _)) => format!("“{}…”", line[..end].trim_end()),
                None => format!("“{line}”"),
            }
        };
        parts.extend(photos.captions.get(&photos.id[row]).map(short));
        parts.extend(photos.notes.get(&photos.id[row]).map(short));
        if self.scene.is_absent(index) {
            parts.push("the original is missing: its drive is not connected".into());
        }
        let copies = self.scene.copies[index];
        if copies > 1 {
            let kind = if self.scene.is_identical(index) {
                "identical files"
            } else {
                "versions, this is the best"
            };
            parts.push(format!("{copies} {kind}"));
        }
        parts.extend(self.scene.troubles.get(&photos.id[row]).map(|trouble| {
            let text = match trouble {
                Trouble::Damaged => "this file is damaged",
                Trouble::OtherDamaged => "shown instead of a damaged file",
                Trouble::LargerMissing => "shown instead of a larger file that is missing",
                Trouble::NotConnected => "the best file is not connected",
            };
            text.to_owned()
        }));
        parts.join(" · ")
    }
}
