//! The slideshow, the editor, and what changes photos.

use super::*;

impl Viewer {
    /// Shows photos one after the other, beginning with one of them.
    pub(super) fn start_show(
        &mut self,
        shared: &Shared,
        source: slideshow::Source,
        first: Option<PhotoId>,
    ) {
        let slides = &shared.preferences.slides;
        // Several windows that begin together must not have the same order.
        let random =
            (self.now.to_bits() ^ (self.id as u64) << 40).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut show = Show::new(source, slides.seconds, slides.shuffled, random);
        show.begin(&self.scene, first);
        if show.is_empty() {
            return self.show_message("There are no photos to show".into());
        }
        self.close_panels();
        self.close_menu();
        self.close_picker();
        self.interaction.focus = None;
        self.show = Some(show);
    }

    pub(super) fn start_usual_show(&mut self, shared: &Shared) {
        let source = match self.choosing.len() {
            0 | 1 => slideshow::Source::All,
            _ => slideshow::Source::Some(self.choosing.photos()),
        };
        let first = self.subject().map(|index| self.scene.photo_id(index));
        self.start_show(shared, source, first);
    }

    /// Begins a slideshow of the window as soon as there are photos in it.
    pub fn begin_slides(&mut self) {
        (self.show_begins, self.strip) = (true, true);
    }

    /// The group whose slideshow runs here, `None` for all photos. For remembering it.
    pub fn slides(&self) -> Option<Option<u32>> {
        let show = self.show.as_ref().filter(|show| show.is_open())?;
        let whole = show.source == slideshow::Source::All;
        (whole && (self.bound.is_some() || self.is_main())).then_some(self.bound)
    }

    /// What was sent to it can be seen. Very many photos take several frames.
    pub fn has_arrived(&self) -> bool {
        self.arriving.is_none()
    }

    /// The photo that a slideshow is at.
    pub fn slide(&self) -> Option<PhotoId> {
        self.show.as_ref()?.current()
    }

    /// A slideshow runs, so the screen must stay on.
    pub fn keeps_awake(&self) -> bool {
        self.show
            .as_ref()
            .is_some_and(|show| show.is_open() && !show.paused)
    }

    /// The mouse would only be in the way.
    pub fn hides_cursor(&self) -> bool {
        self.show.as_ref().is_some_and(Show::is_quiet) && !self.show_waits()
    }

    pub(super) fn show_wish(&mut self, shared: &mut Shared, wish: slideshow::Wish) {
        match wish {
            slideshow::Wish::Close if self.strip => self.actions.push(Action::CloseWindow),
            slideshow::Wish::Close => self.end_show(),
            slideshow::Wish::Fullscreen => self.actions.push(Action::ToggleFullscreen),
            slideshow::Wish::Pace(seconds, shuffled) => {
                if let Some(show) = &mut self.show {
                    show.set_pace(&self.scene, seconds, shuffled);
                }
                // The next one begins like this one.
                let mut new = shared.preferences.clone();
                (new.slides.seconds, new.slides.shuffled) = (seconds, shuffled);
                shared.set_preferences(new);
            }
        }
    }

    /// In a window for photos: the photo stays that the slideshow has come to.
    pub(super) fn end_show(&mut self) {
        let open = self.show.as_ref().is_some_and(Show::is_open);
        if let Some(index) = self.index_of_slide().filter(|_| self.strip && open) {
            self.open_photo(Some(index));
            self.camera.jump();
        }
        if let Some(show) = &mut self.show {
            show.close();
            self.interaction.focus = None;
        }
    }

    pub(super) fn show_key(&mut self, key: Key) {
        if key == Key::Escape && self.close_menu() {
            return;
        }
        if key == Key::Menu {
            return self.open_menu_of_slide([self.size[0] / 2.0, self.size[1] / 2.0]);
        }
        let Some(show) = &mut self.show else { return };
        show.stir();
        match key {
            Key::Tab(backwards) => self.interaction.move_focus(backwards),
            Key::Enter | Key::Space if self.interaction.focus.is_some() => {
                self.interaction.clicked = self.interaction.focus;
                self.interaction.pointer = None;
            }
            Key::Space => show.paused = !show.paused,
            Key::Left | Key::Right => show.step(key == Key::Right),
            Key::Fullscreen => self.actions.push(Action::ToggleFullscreen),
            _ => self.end_show(),
        }
    }

    /// Of the photo that a slideshow is at.
    fn index_of_slide(&self) -> Option<usize> {
        let photo = self.show.as_ref()?.current()?;
        let row = self.scene.snapshot.photos.position(photo)?;
        let first = self.scene.near.places(row).first();
        first.map(|index| *index as usize)
    }

    /// The same, if it is a video.
    pub(super) fn film_of_show(&self) -> Option<usize> {
        let index = self.index_of_slide()?;
        self.scene.is_video(index).then_some(index)
    }

    /// A photo fills this window that was made for photos.
    pub(super) fn has_strip(&self) -> bool {
        self.strip && self.focused.is_some() && !self.is_covered()
    }

    /// Something was pressed in the controls below a photo that stays.
    pub(super) fn strip_pressed(&mut self, shared: &mut Shared, press: slideshow::Press) {
        match press {
            slideshow::Press::Step(forward) => {
                self.key(shared, if forward { Key::Right } else { Key::Left });
            }
            slideshow::Press::Play => {
                let first = self.focused.map(|index| self.scene.photo_id(index));
                self.start_show(shared, slideshow::Source::All, first);
            }
            slideshow::Press::Wish(wish) => self.show_wish(shared, wish),
        }
    }

    /// What a finger or the mouse does beside the controls of a slideshow.
    pub(super) fn show_gesture(&mut self, gesture: Gesture) {
        match gesture {
            Gesture::Tap(_) if self.close_picker() || self.close_menu() => {}
            Gesture::LongPress(at) => self.open_menu_of_slide(at),
            Gesture::Zoom(..) if self.strip => self.end_show(),
            _ => {}
        }
    }

    /// The same menu as for this photo among all others.
    pub(super) fn open_menu_of_slide(&mut self, at: Point) {
        let open = self.show.as_ref().is_some_and(Show::is_open);
        let Some(index) = self.index_of_slide().filter(|_| open) else {
            return;
        };
        let group = self.scene.base[index].group;
        let (offers, last) = (self.offers(), &self.last_groups);
        let group = Some(group).filter(|group| *group > 0);
        self.menu = Menu::new(at, &self.scene, Some(index), group, 0, offers, last);
        self.interaction.focus = None;
    }

    /// Something is asked in front of a slideshow, which waits for that.
    fn show_waits(&self) -> bool {
        self.menu.is_some()
            || self.picker.is_some()
            || self.dialog.is_some()
            || self.metadata.is_some()
    }

    /// Whether this choice in a menu leads to something else than the slideshow.
    pub(super) fn leaves_show(choice: &Choice) -> bool {
        matches!(
            choice,
            Choice::Photo(_)
                | Choice::Group(_)
                | Choice::Random(_)
                | Choice::Edit(_)
                | Choice::OnMap(_)
                | Choice::Faces(_)
                | Choice::Sort(_)
                | Choice::Merges(_)
                | Choice::Groups(_)
                | Choice::Trips(_)
                | Choice::Review(_)
                | Choice::ExportPhoto(..)
                | Choice::ExportGroup(..)
        )
    }

    pub(super) fn place_of_slide(&self, photo: PhotoId) -> Option<Place> {
        let photos = &self.scene.snapshot.photos;
        let row = photos.position(photo)?;
        Some(Place {
            photo,
            pixels: (photos.width[row].max(1), photos.height[row].max(1)),
            rect: self.stage(),
            part: None,
        })
    }

    pub(super) fn is_slide_ready(&self, shared: &Shared, photo: PhotoId) -> bool {
        self.place_of_slide(photo).is_none_or(|place| {
            let (w, h) = (place.pixels.0 as f32, place.pixels.1 as f32);
            let scale = (self.size[0] / w).min(self.size[1] / h);
            let max = shared.preferences.settings.max_thumb;
            shared
                .photos
                .is_sharp(photo, place.pixels, w.max(h) * scale, max)
        })
    }

    pub(super) fn update_show(&mut self, shared: &Shared, seconds: f64) -> bool {
        if self.show_begins && !self.scene.base.is_empty() {
            self.show_begins = false;
            self.start_show(shared, slideshow::Source::All, None);
        }
        let film = self.film_of_show();
        let waits = self.show_waits();
        let ready =
            |photo: Option<PhotoId>| photo.is_some_and(|photo| self.is_slide_ready(shared, photo));
        let Some(show) = &self.show else {
            return false;
        };
        let (here, next) = (ready(show.current()), ready(show.coming()));
        let Some(show) = &mut self.show else {
            return false;
        };
        let mut plays = false;
        if film.is_some() && self.screen.index() == film && self.screen.is_ready() {
            let ended = self.screen.state().ended;
            if !show.started && !show.paused {
                show.started = true;
                self.screen.toggle();
            } else if show.started && ended {
                show.film_ended();
            } else if show.started && self.screen.state().playing == show.paused {
                self.screen.toggle();
            }
            plays = show.started && !ended;
        }
        show.update(seconds, here, next, plays || waits);
        let busy = show.is_busy();
        self.show.take_if(|show| show.is_gone());
        busy
    }

    pub(super) fn open_editor(&mut self, shared: &Shared, index: usize) {
        let photo = self.scene.photo_id(index);
        let photos = &self.scene.snapshot.photos;
        let row = self.scene.layout.photos[index].row as usize;
        let (whole, edit) = (photos.whole(row), photos.edit(photo));
        if self.scene.is_video(index) || whole.0 == 0 || whole.1 == 0 {
            return self.show_message("Only photos can be changed here".into());
        }
        self.close_panels();
        self.close_menu();
        self.close_picker();
        self.interaction.focus = None;
        self.editor = Some(Editor::new(photo, whole, edit));
        // Sharp enough for the window, and a little closer.
        let px = self.size[0].max(self.size[1]) as u32 * 5 / 4;
        shared.engine.plain(photo, px.max(1024));
        shared.engine.lens(photo);
    }

    /// What a search for a missing original has found. That it is back is told by a notice.
    pub(crate) fn original_searched(&mut self, shared: &mut Shared, found: &OriginalSearch) {
        match found {
            OriginalSearch::Back => {}
            OriginalSearch::Moved(1) => {
                self.show_message(
                    "Found at another place. All photos belong together again".into(),
                );
            }
            OriginalSearch::Moved(count) => self.show_message(format!(
                "{count} folders were found at other places. All photos belong together again"
            )),
            OriginalSearch::Nowhere(folder, path) => {
                let ask = Ask::new("The original was not found", "Close")
                    .text(format!("It was in {}", path.display()))
                    .text("If its drive is not connected, it comes back by itself later")
                    .button("It is in another folder…", Answer::FindFolder(*folder));
                self.ask(shared, ask);
            }
        }
    }

    pub(crate) fn lens_found(
        &mut self,
        photo: PhotoId,
        name: &Option<String>,
        known: Result<KnownLens, NoLens>,
    ) {
        if let Some(editor) = self.editor.as_mut().filter(|own| own.photo == photo) {
            editor.lens_found(name.clone(), known);
        }
    }

    pub(crate) fn plain_arrived(
        &mut self,
        gpu: &memories_gpu::Gpu,
        shrinker: &Shrinker,
        photo: PhotoId,
        original: Option<&Original>,
    ) {
        if let Some(editor) = self.editor.as_mut().filter(|own| own.photo == photo) {
            editor.arrived(gpu, shrinker, original);
        }
    }

    pub(super) fn end_editing(&mut self, shared: &mut Shared, verdict: Verdict) {
        let Some(editor) = self.editor.as_mut().filter(|own| own.is_open()) else {
            return;
        };
        match verdict {
            Verdict::Cancel if editor.is_changed() => {
                let ask = Ask::new("Discard your changes?", "Keep editing")
                    .text("The photo stays as it was before")
                    .button("Discard", Answer::Discard);
                self.ask(shared, ask);
            }
            Verdict::Done(edit) if editor.is_changed() => {
                editor.leave();
                let photos = vec![editor.photo];
                shared.engine.edit(photos, EditChange::Edited(edit));
            }
            _ => editor.close(),
        }
        self.interaction.focus = None;
    }

    /// Keys while a photo is changed.
    pub(super) fn editor_key(&mut self, shared: &mut Shared, key: Key) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let focus = self.interaction.focus;
        if editor.only_original {
            match key {
                Key::Tab(backwards) => self.interaction.move_focus(backwards),
                Key::Fullscreen => self.actions.push(Action::ToggleFullscreen),
                Key::Enter | Key::Space if focus.is_some() => {
                    self.interaction.clicked = focus;
                    self.interaction.pointer = None;
                }
                Key::Escape | Key::Original => self.end_editing(shared, Verdict::Cancel),
                _ => {}
            }
            return;
        }
        match key {
            Key::Tab(backwards) => self.interaction.move_focus(backwards),
            Key::Fullscreen => self.actions.push(Action::ToggleFullscreen),
            Key::Left | Key::Right if self.interaction.is_slider(focus) => {
                self.interaction.nudge += if key == Key::Left { -1 } else { 1 };
            }
            Key::Enter | Key::Space if focus.is_some() => {
                self.interaction.clicked = focus;
                self.interaction.pointer = None;
            }
            Key::Escape if focus.is_some() => self.interaction.focus = None,
            Key::Escape => self.end_editing(shared, Verdict::Cancel),
            Key::Enter => {
                let verdict = Verdict::Done(editor.edit);
                self.end_editing(shared, verdict);
            }
            Key::Space => editor.compare(!editor.is_comparing()),
            Key::Turn(clockwise) => editor.turn(clockwise),
            _ => {}
        }
    }

    /// For tests: the groups of the import that is shown.
    #[doc(hidden)]
    pub fn arrivals(&self) -> Option<&[memories_engine::ImportGroup]> {
        self.arrivals.is_open().then(|| self.arrivals.groups())
    }

    /// For tests.
    #[doc(hidden)]
    pub fn figures(&self) -> Rect {
        self.library.rect()
    }

    #[doc(hidden)]
    pub fn editor(&self) -> Option<&Editor> {
        self.editor.as_ref()
    }

    pub(super) fn arrivals_wish(&mut self, shared: &mut Shared, wish: arrivals::Wish) {
        use arrivals::Wish;
        match wish {
            Wish::Close => self.arrivals.drawer.open = false,
            Wish::Other(later) => self.arrivals.turn(&self.scene.snapshot, later),
            Wish::Show(title, photos) => {
                let view = View {
                    title,
                    photos,
                    value: None,
                    criteria: Vec::new(),
                };
                self.open_view(shared, view, false);
            }
            Wish::Camera(photos, told) => {
                let devices = self.scene.snapshot.devices.iter();
                let mut names: Vec<String> = devices.map(|device| device.name.clone()).collect();
                names.sort_by_key(|name| name.to_lowercase());
                let title = match photos.len() {
                    1 => "Which camera took this photo?".into(),
                    count => format!("Which camera took these {count} photos?"),
                };
                let purpose = Purpose::Camera(photos, names, told);
                self.pick(purpose, title, String::new());
            }
            Wish::Taken(photos, told) => {
                let title = match photos.len() {
                    1 => "When was this photo taken?".into(),
                    count => format!("When was the first of these {count} photos taken?"),
                };
                self.pick(Purpose::Taken(photos, told), title, String::new());
            }
            Wish::Alone(on) => {
                let mut new = shared.preferences.clone();
                new.silenced.retain(|name| name != arrivals::NAME);
                if !on {
                    new.silenced.push(arrivals::NAME.into());
                }
                shared.set_preferences(new);
            }
        }
    }

    /// Asks for the files of the chosen photos, or of this one, to put them on the clipboard.
    pub(super) fn copy_original(&mut self, shared: &mut Shared, index: usize) {
        let many = self.choosing.len() > 1;
        let photos = match many {
            true => self.choosing.photos(),
            false => self.scene.copies_of(index),
        };
        self.copying = Some((self.cursor, many));
        shared.engine.files(self.id, photos);
    }

    /// The same with JPEG files, which are made of what is not one.
    pub(super) fn copy_as_jpeg(&mut self, shared: &mut Shared, index: usize) {
        let photos = match self.choosing.len() > 1 {
            true => self.choosing.photos(),
            false => vec![self.scene.photo_id(index)],
        };
        self.copying = Some((self.cursor, true));
        self.show_message("Converting to JPEG…".into());
        shared.engine.as_jpeg(self.id, photos);
    }

    /// The changed photo that is open, if one is, so that its original can be looked at.
    pub(super) fn open_changed(&self) -> Option<usize> {
        let index = self.fills()?;
        let edit = self.scene.snapshot.photos.edit(self.scene.photo_id(index));
        (!edit.is_none()).then_some(index)
    }

    pub(super) fn open_original(&mut self, shared: &Shared, index: usize) {
        self.open_editor(shared, index);
        let photos = &self.scene.snapshot.photos;
        if let Some(editor) = &mut self.editor {
            let row = self.scene.layout.photos[index].row as usize;
            let (photo, whole) = (editor.photo, photos.whole(row));
            *editor = Editor::original(photo, whole, photos.edit(photo));
        }
    }

    pub(super) fn copy_edit(&mut self, shared: &mut Shared, index: usize) {
        let edit = self.scene.snapshot.photos.edit(self.scene.photo_id(index));
        let text = match edit.is_none() {
            true => "Nothing was changed about this photo",
            false => "Copied. Choose other photos, and paste the changes",
        };
        self.show_message(text.into());
        if !edit.is_none() {
            shared.copied = Some(edit);
        }
    }

    pub(super) fn paste_edit(&mut self, shared: &mut Shared, index: usize) {
        match shared.copied {
            None => self.show_message("Copy the changes of a photo first".into()),
            Some(edit) => self.change_photos(shared, index, EditChange::Set(edit)),
        }
    }

    pub(super) fn change_photos(&mut self, shared: &mut Shared, index: usize, change: EditChange) {
        let photos = self.acted_on(index);
        self.do_to_all(shared, photos, Deed::Edit(change));
    }

    pub(crate) fn reviewed(&mut self, review: &Arc<Review>) {
        if let Some(own) = &mut self.review {
            own.reviewed(review);
        }
    }

    pub(crate) fn removed(&mut self, shared: &Shared, result: &Removed) {
        if let Some(own) = &mut self.review {
            own.removed(result);
            shared.engine.review_duplicates(own.only);
        }
    }

    pub(super) fn review_act(&mut self, shared: &mut Shared, act: review::Act) {
        let Some(own) = &mut self.review else { return };
        match own.act(act, &shared.progress) {
            None => {}
            Some(Order::Close) => {
                own.close();
                self.interaction.focus = None;
            }
            Some(Order::Stop) => shared.engine.stop_removing(),
            Some(Order::Look) => {
                own.close();
                shared.engine.find_duplicates();
            }
            Some(Order::Ask(files, size, identical)) => {
                let what = if identical {
                    "Each of them is the same as one that stays, byte by byte"
                } else {
                    "For each of them, another file of the same picture stays"
                };
                let question = format!("Move {} to the {}?", review::amount(size), review::BIN);
                let then = Answer::RemoveDuplicates(files, identical);
                let ask = Ask::new("Remove duplicates?", "Cancel")
                    .text(question)
                    .text(what)
                    .button("Move them", then);
                self.ask(shared, ask);
            }
        }
    }

    /// Keys while duplicates are reviewed. The photos behind cannot be reached.
    pub(super) fn review_key(&mut self, shared: &mut Shared, key: Key) {
        let Some(own) = &self.review else { return };
        let act = match key {
            Key::Tab(backwards) => return self.interaction.move_focus(backwards),
            Key::Fullscreen => return self.actions.push(Action::ToggleFullscreen),
            Key::Escape if self.interaction.focus.is_some() => {
                self.interaction.focus = None;
                return;
            }
            Key::Escape => review::Act::Close,
            Key::Enter | Key::Space => match self.interaction.focus {
                Some(id) => {
                    self.interaction.clicked = Some(id);
                    self.interaction.pointer = None;
                    return;
                }
                None => own.usual(),
            },
            Key::Left | Key::Right => review::Act::Turn(key == Key::Right),
            Key::Up | Key::Down => review::Act::Page(key == Key::Down),
            Key::Digit(n @ 1..) => review::Act::Toggle(n as usize - 1),
            Key::Remove => review::Act::Move,
            _ => return,
        };
        self.review_act(shared, act);
    }

    pub(super) fn close_panels(&mut self) {
        (self.panel.drawer.open, self.help.drawer.open) = (false, false);
        self.arrivals.drawer.open = false;
    }

    pub(super) fn over_panel(&self, at: Point) -> bool {
        self.panel.drawer.is_visible() && self.panel.rect(self.size, self.scale).contains(at)
    }
}
