//! What the app and the tests ask about.

use super::*;

impl Viewer {
    /// For tests: what was drawn for a photo in the last frame, bottom first.
    #[doc(hidden)]
    pub fn layers(&self, index: usize) -> Vec<(Layer, f32)> {
        let layers = self.drawn.layers(self.photo_position(index));
        layers
            .iter()
            .map(|(layer, quad)| (*layer, quad.alpha))
            .collect()
    }

    /// For tests: whether the camera moves on its own.
    #[doc(hidden)]
    pub fn is_heading(&self) -> bool {
        self.camera.view != self.camera.target()
    }

    /// For tests: how visible the numbers of the library are, from 0 to 1.
    #[doc(hidden)]
    pub fn numbers_shown(&self) -> f32 {
        self.library.shown()
    }

    /// For tests: center and zoom of the canvas.
    #[doc(hidden)]
    pub fn view(&self) -> crate::camera::View {
        self.camera.view
    }

    /// For tests: a place in a group near its edge, in the window.
    #[doc(hidden)]
    pub fn group_edge(&self, index: usize) -> Point {
        let [x, y] = self.motion.group(index);
        let radius = self.scene.layout.groups[index].radius * self.motion.scale(index);
        self.camera.to_window(x, y + 0.96 * radius)
    }

    /// For tests: where a place on the canvas is in the window.
    #[doc(hidden)]
    pub fn canvas_position(&self, [x, y]: [f64; 2]) -> Point {
        self.camera.to_window(x, y)
    }

    /// For tests: where a photo is in the window.
    #[doc(hidden)]
    pub fn photo_position(&self, index: usize) -> Point {
        let [x, y] = self.motion.photo(&self.scene, index);
        self.camera.to_window(x, y)
    }

    /// For tests: how many videos play at once.
    #[doc(hidden)]
    pub fn videos(&self) -> usize {
        self.others.len() + self.screen.plays() as usize
    }

    /// For tests: whether the original of this photo was asked for.
    #[doc(hidden)]
    pub fn is_loading(&self, photo: PhotoId) -> bool {
        self.loading.contains_key(&photo)
    }

    /// For tests: how the open video goes.
    #[doc(hidden)]
    pub fn video(&self) -> &memories_engine::VideoState {
        self.screen.state()
    }

    /// For tests: the question what to do with files that were dropped or chosen.
    #[doc(hidden)]
    pub fn is_asked_about_files(&self) -> bool {
        self.arrival
            .as_ref()
            .is_some_and(|arrival| arrival.is_open())
    }

    /// For tests: where the control for pictures for 3D is.
    #[doc(hidden)]
    pub fn eyes_rect(&self) -> Option<Rect> {
        self.eyes.rect
    }

    /// For tests: labels in the corners of the open picture for 3D.
    #[doc(hidden)]
    pub fn corner_labels(&self) -> &[Rect] {
        &self.corners
    }

    /// For tests: how much the badges can be seen, from 0 to 1.
    pub fn badges(&self) -> f32 {
        self.badges_shown()
    }

    /// For tests: whether there are letters between two pixels.
    pub fn has_moving_letters(&self) -> bool {
        self.shapes
            .list
            .iter()
            .any(|shape| shape.is_moving_letter())
    }

    /// For tests: what was chosen for pictures for 3D, and from where they are seen, from -1
    /// for the left eye to 1 for the right one.
    #[doc(hidden)]
    pub fn eyes(&self) -> (Option<Mode>, f32) {
        (self.eyes.mode, self.eyes.tilt())
    }

    /// For tests and pictures: looks at the open picture from there.
    #[doc(hidden)]
    pub fn look_from(&mut self, tilt: f32) {
        self.eyes.look_from(tilt);
    }

    /// For tests: where the debug overlay is.
    #[doc(hidden)]
    pub fn overlay_rect(&self) -> Option<Rect> {
        self.overlay
    }

    /// For tests: size of a photo as a share of its usual one.
    #[doc(hidden)]
    pub fn photo_swell(&self, index: usize) -> f64 {
        self.motion.swell(&self.scene, index)
    }

    /// For tests: by how much the view is turned, clockwise in radians.
    #[doc(hidden)]
    pub fn turn(&self) -> f64 {
        self.camera.turn()
    }

    /// For tests: by how much a photo is tilted, clockwise in radians.
    #[doc(hidden)]
    pub fn photo_angle(&self, index: usize) -> f64 {
        self.motion.angle(&self.scene, index)
    }

    /// For tests: everything that can be tapped.
    #[doc(hidden)]
    pub fn targets(&self) -> Vec<(u64, Rect)> {
        let targets = self.interaction.targets().iter();
        targets.map(|&(id, rect)| (id.0, rect)).collect()
    }

    /// For tests: pixels per logical pixel.
    #[doc(hidden)]
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// For tests: where the open menu is.
    #[doc(hidden)]
    pub fn menu_rect(&self) -> Option<Rect> {
        self.menu.as_ref().map(|menu| menu.area)
    }

    #[doc(hidden)]
    pub fn described(&self) -> Option<&str> {
        self.described.as_ref().map(|(_, text)| text.as_str())
    }

    #[doc(hidden)]
    pub fn message(&self) -> Option<&str> {
        self.message.as_ref().map(|(text, _)| text.as_str())
    }

    #[doc(hidden)]
    /// What the window to edit metadata shows, line by line. Empty while it is not open.
    #[doc(hidden)]
    pub fn metadata_lines(&self) -> Vec<&str> {
        let open = self.metadata.as_ref().filter(|own| own.is_open());
        open.map_or(Vec::new(), |own| own.texts())
    }

    pub fn focused(&self) -> Option<usize> {
        self.focused
    }

    /// For tests: the name of a control that is shown now.
    #[doc(hidden)]
    pub fn shown_name(&self) -> Option<&str> {
        self.interaction.named.as_deref()
    }

    /// For tests: the control chosen with the Tab key.
    #[doc(hidden)]
    pub fn focused_control(&self) -> Option<u64> {
        self.interaction.focus.map(|id| id.0)
    }

    /// For tests: sorted.
    #[doc(hidden)]
    pub fn chosen(&self) -> Vec<PhotoId> {
        let mut all = self.choosing.photos();
        all.sort_unstable();
        all
    }

    #[doc(hidden)]
    pub fn hovered(&self) -> Option<usize> {
        self.motion.hovered()
    }

    #[doc(hidden)]
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// For tests: every tappable area of the last frame.
    #[doc(hidden)]
    pub fn target_rect(&self, id: u64) -> Option<Rect> {
        self.interaction.rect_of(crate::widgets::Id(id))
    }
}
