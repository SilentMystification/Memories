//! Forward again after going back. Back is the same as Escape, and each step of it that
//! moved the view or closed something notes where one was.

use super::*;
use crate::camera::View;

/// More steps back than this are not undone.
const MOST: usize = 32;

/// What going back can leave.
#[derive(PartialEq)]
pub(super) struct Place {
    view: View,
    focused: Option<PhotoId>,
    selected: Option<PhotoId>,
    settings: bool,
    help: bool,
    arrivals: bool,
    people: bool,
    map: bool,
    sorter: bool,
    editor: Option<PhotoId>,
    search: String,
}

impl Viewer {
    fn place(&self) -> Place {
        let id = |index: Option<usize>| {
            let index = index.filter(|i| *i < self.scene.base.len())?;
            Some(self.scene.photo_id(index))
        };
        let search = self
            .picker
            .as_ref()
            .filter(|p| p.is_search() && p.is_open());
        Place {
            view: self.camera.target(),
            focused: id(self.focused),
            selected: id(self.selected),
            settings: self.panel.side.drawer.open,
            help: self.help.side.drawer.open,
            arrivals: self.arrivals.side.drawer.open,
            people: self.people.as_ref().is_some_and(PeopleView::is_open),
            map: self.atlas.as_ref().is_some_and(Atlas::is_open),
            sorter: self.sorter.as_ref().is_some_and(Sorter::is_open),
            editor: (self.editor.as_ref())
                .filter(|editor| editor.is_open())
                .map(|editor| editor.photo),
            // What is searched for, or was before it was cleared.
            search: match search {
                Some(picker) => picker.text.clone(),
                None => String::new(),
            },
        }
    }

    /// What a notice is about: one photo in its place, and several in a view of their own.
    pub(crate) fn show_photos(&mut self, shared: &mut Shared, photos: &[PhotoId]) {
        if let [photo] = photos {
            return self.jump_to(shared, *photo);
        }
        let view = memories_engine::View {
            title: format!("{} photos", photos.len()),
            photos: photos.to_vec(),
            value: None,
            criteria: Vec::new(),
        };
        self.open_view(shared, view, false);
    }

    /// Fills the window with a photo, from wherever one is.
    pub(crate) fn jump_to(&mut self, shared: &mut Shared, photo: PhotoId) {
        self.close_panels();
        self.close_menu();
        self.close_picker();
        if let Some(own) = &mut self.people {
            own.close();
        }
        if let Some(own) = &mut self.groups {
            own.close();
        }
        if let Some(own) = &mut self.trips {
            own.close();
        }
        if let Some(own) = &mut self.atlas {
            own.close();
        }
        if let Some(own) = &mut self.sorter {
            own.close();
        }
        self.jumping_to = Some(photo);
        if !self.arrive_at_photo() {
            match self.scene.search.is_empty() {
                true => self.jumping_to = None,
                false => self.search_for(shared, ""),
            }
        }
    }

    /// Opens the photo that was jumped to, if it is among those shown.
    pub(super) fn arrive_at_photo(&mut self) -> bool {
        let Some(photo) = self.jumping_to else {
            return false;
        };
        let shown = |wanted: PhotoId| {
            (0..self.scene.base.len()).find(|i| self.scene.photo_id(*i) == wanted)
        };
        // Another file of the picture may stand for it.
        let index = shown(photo).or_else(|| {
            let mut sets = self.scene.versions.iter();
            let set = sets.find(|(_, files)| files.contains(&photo))?;
            shown(*set.0)
        });
        if index.is_some() {
            self.jumping_to = None;
            self.open_photo(index);
        }
        index.is_some()
    }

    /// Takes a step back and notes what it left.
    pub(super) fn go_back(&mut self, shared: &mut Shared, input: Input) {
        let before = self.place();
        let found = self.scene.search.clone();
        self.cleared_search = false;
        self.take_input(shared, input);
        let cleared = std::mem::take(&mut self.cleared_search);
        if before != self.place() || cleared {
            if self.ahead.len() == MOST {
                self.ahead.remove(0);
            }
            let found = cleared.then_some(found);
            self.ahead.push((before, found));
        }
    }

    /// Returns to where the last step back began.
    pub(super) fn go_forward(&mut self, shared: &mut Shared) {
        let Some((place, found)) = self.ahead.pop() else {
            return;
        };
        let find = |photo: Option<PhotoId>| {
            let photo = photo?;
            (0..self.scene.base.len()).find(|i| self.scene.photo_id(*i) == photo)
        };
        let [focused, selected, editor] = [place.focused, place.selected, place.editor].map(find);
        self.close_menu();
        if let Some(found) = found {
            self.search_for(shared, &found);
        }
        (self.focused, self.selected) = (focused, selected);
        self.camera.fly_view(place.view);
        let now = self.place();
        if place.settings && !now.settings {
            self.toggle_settings();
        }
        if place.help && !now.help {
            self.toggle_help();
        }
        self.arrivals.side.drawer.open |= place.arrivals;
        if place.people && !now.people {
            self.open_people(shared, None);
        }
        if place.map && !now.map {
            self.open_map_at_photo(shared);
        }
        if place.sorter && !now.sorter {
            self.open_usual_sorter();
        }
        if let Some(index) = editor.filter(|_| now.editor.is_none()) {
            self.open_editor(shared, index);
        }
        if !place.search.is_empty() && now.search.is_empty() {
            self.open_search_with(place.search);
        }
    }
}
