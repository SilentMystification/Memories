//! Ties everything together: events and input in, frames out.

use crate::camera::Camera;
use crate::gesture::{Gesture, Input, Key, PointerKind, Recognizer};
use crate::icons::Icon;
use crate::panel::{progress_text, Change, Panel};
use crate::photos::{group_at, nearest_photo, photo_at, visit_groups, Look, Photos};
use crate::renderer::{FrameData, Globals, Renderer, Shaders};
use crate::shape::Shapes;
use crate::text::{Fonts, Text};
use crate::theme::{alpha, by_name, Theme};
use crate::widgets::{Interaction, Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::{
    Criterion, Engine, Event, FolderId, PhotoId, Preferences, Progress, Scene, Want,
};
use memories_gpu::{wgpu, Gpu};
use std::path::PathBuf;
use std::sync::Arc;

/// Shortest time between two lists of wanted images, in seconds.
const WANT_INTERVAL: f64 = 0.05;
/// Seconds a message stays visible.
const MESSAGE_TIME: f64 = 8.0;

/// Identifiers of the floating buttons. The panel uses its own.
const SETTINGS: u64 = 900;
const ADD_FOLDER: u64 = 901;
const SHOW_ALL: u64 = 902;
const FIRST_FOLDER: u64 = 903;
const LEAVE_DUPLICATES: u64 = 904;

/// What only the window system can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Ask for a folder and pass it to [`Viewer::folder_picked`]. With an ID, it
    /// is the new location of that folder.
    PickFolder(Option<FolderId>),
    ToggleFullscreen,
}

/// A pointer that went down on a control instead of the canvas.
struct UiPointer {
    id: u64,
    start: Point,
    last: Point,
    dragging: bool,
}

pub struct Viewer {
    gpu: Gpu,
    engine: Engine,
    renderer: Renderer,
    photos: Photos,
    tiny_group: Option<(u32, wgpu::BindGroup)>,
    text: Text,
    shapes: Shapes,

    size: [f32; 2],
    scale: f32,
    now: f64,
    camera: Camera,
    gestures: Recognizer,
    interaction: Interaction,
    ui_pointer: Option<UiPointer>,
    panel: Panel,
    cursor: Point,

    scene: Arc<Scene>,
    /// The first scene with photos shows all of them; later ones do not move.
    placed: bool,
    preferences: Preferences,
    progress: Progress,
    /// Photo last flown to, as an index into the scene.
    focused: Option<usize>,
    message: Option<(String, f64)>,
    /// Photo whose details are shown and whose path is on its way.
    asked: Option<PhotoId>,
    fatal: Option<String>,
    /// What makes thumbnails, if not simply the processor.
    importer: Option<String>,
    wants: Vec<Want>,
    wants_sent: f64,
    actions: Vec<Action>,
}

impl Viewer {
    /// `format` is the format of the textures passed to [`Viewer::frame`].
    pub fn new(
        gpu: Gpu,
        engine: Engine,
        format: wgpu::TextureFormat,
        size: [f32; 2],
        scale: f32,
    ) -> Self {
        Self {
            renderer: Renderer::new(&gpu, format),
            photos: Photos::new(&gpu),
            gpu,
            engine,
            tiny_group: None,
            text: Text::default(),
            shapes: Shapes::default(),
            size,
            scale,
            now: 0.0,
            camera: Camera::new(size),
            gestures: Recognizer::new(scale),
            interaction: Interaction::default(),
            ui_pointer: None,
            panel: Panel::default(),
            cursor: [size[0] / 2.0, size[1] / 2.0],
            scene: Default::default(),
            placed: false,
            preferences: Preferences::default(),
            progress: Progress::default(),
            focused: None,
            message: None,
            asked: None,
            fatal: None,
            importer: None,
            wants: Vec::new(),
            wants_sent: f64::MIN,
            actions: Vec::new(),
        }
    }

    pub fn set_fonts(&mut self, fonts: Fonts) {
        self.text.set_fonts(fonts);
    }

    pub fn resize(&mut self, size: [f32; 2], scale: f32) {
        self.size = size;
        self.scale = scale;
        self.gestures.scale = scale;
        self.camera.resize(size);
    }

    pub fn folder_picked(&self, folder: Option<FolderId>, path: PathBuf) {
        match folder {
            Some(folder) => self.engine.move_folder(folder, path),
            None => self.engine.add_folder(path),
        }
    }

    pub fn show_message(&mut self, text: String) {
        // One line only.
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.message = Some((text, self.now + MESSAGE_TIME));
    }

    /// Reloads shaders from the source directory, for development.
    pub fn reload_shaders(&mut self) {
        let result = Shaders::from_source_dir()
            .map_err(|error| error.to_string())
            .and_then(|shaders| self.renderer.replace_shaders(&self.gpu, &shaders));
        match result {
            Ok(()) => self.show_message("Shaders reloaded".into()),
            Err(error) => {
                eprintln!("{error}");
                self.show_message("Shader error, see the terminal".into());
            }
        }
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    pub fn progress(&self) -> Progress {
        self.progress
    }

    fn theme(&self) -> &'static Theme {
        by_name(&self.preferences.theme)
    }

    fn handle_events(&mut self) {
        while let Some(event) = self.engine.poll() {
            match event {
                Event::Preferences(preferences) => self.preferences = preferences,
                Event::Scene(scene) => self.set_scene(scene),
                Event::Tiny(lines) => self.photos.add_tiny(&self.gpu, lines),
                Event::Thumbs(thumbs) => self.photos.add_thumbs(thumbs),
                Event::Original(original) => {
                    self.photos.add_original(&self.gpu, original, self.now)
                }
                Event::Unreadable(photo) => self.photos.set_unreadable(photo),
                Event::Progress(progress) => self.progress = progress,
                Event::Located(photo, path) => {
                    // Only if the details of that photo are still wanted.
                    if self.asked == Some(photo) {
                        let details = self.message.take().map(|(text, _)| text);
                        let path = path.display();
                        self.show_message(match details {
                            Some(text) => format!("{text} · {path}"),
                            None => path.to_string(),
                        });
                        self.asked = None;
                    }
                }
                Event::Importer(text) => self.importer = Some(text),
                Event::Problem(text) => self.show_message(text),
                Event::Fatal(text) => self.fatal = Some(text),
            }
        }
    }

    fn set_scene(&mut self, scene: Arc<Scene>) {
        let regrouped =
            scene.criteria != self.scene.criteria || scene.duplicates != self.scene.duplicates;
        // Keep the photo that was opened, wherever it is now.
        let focused = self.focused.map(|index| self.scene.photo_id(index));
        self.focused = focused.and_then(|photo| {
            let row = scene.snapshot.photos.position(photo)? as u32;
            scene.layout.photos.iter().position(|p| p.row == row)
        });
        self.photos.set_scene(&self.gpu, &scene);
        self.camera.extent = scene.layout.groups.first().map_or(1.0, |g| g.radius);
        self.scene = scene;
        if self.scene.base.is_empty() {
            self.placed = false;
        } else if !self.placed || (regrouped && self.focused.is_none()) {
            self.camera.show_all();
            if !self.placed {
                self.camera.jump();
            }
            self.placed = true;
        } else if regrouped {
            self.open_photo(self.focused);
        }
    }

    pub fn input(&mut self, input: Input) {
        match input {
            Input::Down(kind, id, at) => {
                self.cursor = at;
                self.interaction.focus = None;
                self.interaction.hover = (kind == PointerKind::Mouse).then_some(at);
                if self.ui_pointer.is_some() {
                    return;
                }
                if !self.gestures.is_active() && self.interaction.covers(at) {
                    self.interaction.pressed = self.interaction.target_at(at);
                    self.ui_pointer = Some(UiPointer {
                        id,
                        start: at,
                        last: at,
                        dragging: false,
                    });
                    return;
                }
                let gesture = self.gestures.down(kind, id, at, self.now);
                self.gesture(gesture);
            }
            Input::Move(kind, id, at) => {
                self.cursor = at;
                self.interaction.hover = (kind == PointerKind::Mouse).then_some(at);
                if let Some(pointer) = self.ui_pointer.as_mut().filter(|p| p.id == id) {
                    let moved = (at[0] - pointer.start[0]).hypot(at[1] - pointer.start[1]);
                    if !pointer.dragging && moved > 10.0 * self.scale {
                        // Sliding scrolls instead of pressing.
                        pointer.dragging = true;
                        self.interaction.pressed = None;
                    }
                    if pointer.dragging {
                        let dy = pointer.last[1] - at[1];
                        if self
                            .panel
                            .rect(self.size, self.scale)
                            .contains(pointer.start)
                        {
                            self.panel.scroll_by(dy);
                        }
                        pointer.last = at;
                    }
                    return;
                }
                for gesture in self.gestures.moved(id, at, self.now) {
                    self.gesture(gesture);
                }
            }
            Input::Up(kind, id, at) => {
                if self.ui_pointer.as_ref().is_some_and(|p| p.id == id) {
                    self.ui_pointer = None;
                    let pressed = self.interaction.pressed.take();
                    if pressed.is_some() && self.interaction.target_at(at) == pressed {
                        self.interaction.clicked = pressed;
                    }
                } else if let Some(gesture) = self.gestures.up(id, at, self.now) {
                    self.gesture(gesture);
                }
                if kind == PointerKind::Touch {
                    self.interaction.hover = None;
                }
            }
            Input::Cancel => {
                self.gestures.cancel();
                self.ui_pointer = None;
                self.interaction.pressed = None;
                self.interaction.hover = None;
            }
            Input::Wheel(at, notches) => {
                if self.over_panel(at) {
                    self.panel.scroll_by(-notches * 60.0 * self.scale);
                } else {
                    self.camera.zoom_to(at, 1.25f32.powf(notches));
                }
            }
            Input::Scroll(dx, dy) => {
                if self.over_panel(self.cursor) {
                    self.panel.scroll_by(-dy);
                } else {
                    self.camera.pan(dx, dy);
                }
            }
            Input::Magnify(at, factor) => self.camera.zoom_now(at, factor),
            Input::Secondary(at) => {
                if !self.interaction.covers(at) {
                    self.gesture(Gesture::LongPress(at));
                }
            }
            Input::Key(key) => self.key(key),
        }
    }

    fn over_panel(&self, at: Point) -> bool {
        self.panel.is_visible() && self.panel.rect(self.size, self.scale).contains(at)
    }

    fn gesture(&mut self, gesture: Gesture) {
        match gesture {
            Gesture::Touch => self.camera.settle(),
            Gesture::Pan(dx, dy) => self.camera.pan(dx, dy),
            Gesture::Fling(vx, vy) => self.camera.fling(vx, vy),
            Gesture::Zoom(at, factor) => self.camera.zoom_now(at, factor),
            Gesture::Tap(at) => {
                if self.panel.open {
                    self.panel.open = false;
                } else {
                    self.tap(at);
                }
            }
            Gesture::DoubleTap(at) => {
                // The first tap may have opened a photo already.
                if self.focused.is_none() {
                    self.camera.zoom_to(at, 2.5);
                }
            }
            Gesture::LongPress(at) => {
                let canvas = self.camera.to_canvas(at);
                if let Some(index) = photo_at(&self.scene, canvas) {
                    self.show_message(self.photo_text(index));
                    let photo = self.scene.photo_id(index);
                    self.asked = Some(photo);
                    self.engine.locate(photo);
                }
            }
        }
    }

    /// Opens what was tapped, or goes back out from an open photo.
    fn tap(&mut self, at: Point) {
        let canvas = self.camera.to_canvas(at);
        let photo = photo_at(&self.scene, canvas);
        let large_enough = self.camera.view.zoom * 0.83 >= 24.0 * self.scale as f64;
        match photo {
            Some(index) if self.focused == Some(index) => self.go_out(),
            Some(index) if large_enough => self.open_photo(Some(index)),
            _ => {
                self.focused = None;
                // The innermost group that is not already as large as the window.
                let mut group = group_at(&self.scene, canvas);
                while let Some(index) = group {
                    let parent = self.scene.layout.groups[index as usize].parent;
                    let visible = |i: u32| {
                        let radius = self.scene.layout.groups[i as usize].radius;
                        radius * self.camera.view.zoom > 24.0 * self.scale as f64
                    };
                    // Too small to aim at: take the group around it.
                    if visible(index) || !self.scene.layout.groups.get(parent as usize).is_some() {
                        break;
                    }
                    group = Some(parent);
                }
                if let Some(index) = group {
                    self.show_group(index);
                }
            }
        }
    }

    fn show_group(&mut self, index: u32) {
        let group = &self.scene.layout.groups[index as usize];
        let (x, y, size) = (group.x, group.y, group.radius * 2.1);
        self.camera.fly_to(x, y, size, size);
    }

    fn open_photo(&mut self, index: Option<usize>) {
        self.focused = index;
        if let Some(photo) = index.and_then(|i| self.scene.base.get(i)) {
            self.camera.fly_to(
                photo.x as f64,
                photo.y as f64,
                photo.width as f64,
                photo.height as f64,
            );
        }
    }

    /// One level up: from a photo to its group, from a group to its parent.
    fn go_out(&mut self) {
        let target = self.camera.target();
        if self.focused.take().is_some() {
            if let Some(group) = group_at(&self.scene, [target.x, target.y]) {
                return self.show_group(group);
            }
        }
        // The smallest group around the view that is larger than the window.
        let window = self.size[0].min(self.size[1]) as f64 / target.zoom;
        let mut group = group_at(&self.scene, [target.x, target.y]);
        while let Some(index) = group {
            let entry = &self.scene.layout.groups[index as usize];
            if entry.radius * 2.0 > window * 1.05 {
                return self.show_group(index);
            }
            group = (index > 0).then_some(entry.parent);
        }
        self.camera.show_all();
    }

    fn photo_text(&self, index: usize) -> String {
        let snapshot = &self.scene.snapshot;
        let row = self.scene.layout.photos[index].row as usize;
        let photos = &snapshot.photos;
        let mut parts = Vec::new();
        let taken = photos.taken[row];
        if let Some(day) = Criterion::Day.date_label(day_of(taken)) {
            let minutes = taken.rem_euclid(86_400) / 60;
            parts.push(format!("{day} {:02}:{:02}", minutes / 60, minutes % 60));
        }
        parts.extend(snapshot.device_name(photos.device[row]).map(str::to_owned));
        parts.push(format!("{} × {}", photos.width[row], photos.height[row]));
        parts.join(" · ")
    }

    fn key(&mut self, key: Key) {
        let center = [self.size[0] / 2.0, self.size[1] / 2.0];
        let step = 0.25 * self.size[0].min(self.size[1]);
        match key {
            Key::Left | Key::Right if self.focused.is_some() => {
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
            Key::Left => self.camera.glide(-step, 0.0),
            Key::Right => self.camera.glide(step, 0.0),
            Key::Up => self.camera.glide(0.0, -step),
            Key::Down => self.camera.glide(0.0, step),
            Key::Plus => self.camera.zoom_to(center, 1.6),
            Key::Minus => self.camera.zoom_to(center, 1.0 / 1.6),
            Key::Home => {
                self.focused = None;
                self.camera.show_all();
            }
            Key::Escape if self.interaction.focus.is_some() => self.interaction.focus = None,
            Key::Escape if self.panel.open => self.panel.open = false,
            Key::Escape => self.go_out(),
            Key::Enter => match self.interaction.focus {
                Some(id) => self.interaction.clicked = Some(id),
                // Opens the photo in the middle, for use without a pointer.
                None => {
                    let photo = nearest_photo(&self.scene, self.camera.to_canvas(center));
                    self.open_photo(photo);
                }
            },
            Key::Tab(backwards) => {
                self.interaction.move_focus(backwards);
                if let Some(rect) = self.interaction.focused_rect() {
                    if self.panel.open {
                        self.panel.reveal(rect, self.size, self.scale);
                    }
                }
            }
            Key::Settings => self.panel.open = !self.panel.open,
            Key::AddFolder => self.actions.push(Action::PickFolder(None)),
            Key::Rescan => self.engine.rescan(),
            Key::FindDuplicates => self.engine.find_duplicates(),
            Key::Fullscreen => self.actions.push(Action::ToggleFullscreen),
        }
    }

    /// Draws one frame. `now` is in seconds and never decreases. Returns whether
    /// another frame is needed even without new input or events.
    pub fn frame(&mut self, target: &wgpu::TextureView, now: f64) -> bool {
        // After a pause the first step is short, so nothing jumps.
        let seconds = (now - self.now).clamp(0.0, 0.05);
        self.now = now;
        self.handle_events();
        if let Some(gesture) = self.gestures.tick(now) {
            self.gesture(gesture);
        }
        let mut busy = self.camera.update(seconds);
        let moving = busy;
        busy |= self.panel.update(seconds);
        busy |= self.gestures.is_waiting();

        self.text.begin_frame();
        self.shapes.clear();
        self.draw_groups();
        let shapes_below = self.shapes.list.len() as u32;
        self.draw_labels();
        self.draw_controls();
        if self.text.changed {
            self.renderer.upload_glyphs(&self.gpu, &self.text.pixels);
            self.text.changed = false;
        }

        let look = Look {
            camera: &self.camera,
            size: self.size,
            cursor: self.cursor,
            max: self.preferences.settings.max_thumb,
            still: !moving,
            now,
        };
        let plan = self.photos.plan(&self.gpu, &self.scene, &look);
        busy |= plan.busy;
        if plan.wants != self.wants {
            if now - self.wants_sent >= WANT_INTERVAL {
                self.wants = plan.wants.clone();
                self.wants_sent = now;
                self.engine.want(plan.wants.clone());
            } else {
                busy = true;
            }
        }
        if let Some((_, until)) = &self.message {
            if now >= *until {
                self.message = None;
            }
            busy = true;
        }

        let theme = self.theme();
        let view = self.camera.view;
        let globals = Globals {
            size: self.size,
            center: [view.x as f32, view.y as f32],
            outside: theme.outside,
            inside: theme.inside,
            zoom: view.zoom as f32,
            stride: plan.stride,
            enlarge: plan.enlarge,
            neutral: self.neutral(),
        };
        self.renderer.upload_quads(&self.gpu, &plan.quads);
        let mut renderer_draws =
            self.photos
                .draws(&self.gpu, &self.renderer, &plan, &mut self.tiny_group);
        let frame = FrameData {
            globals,
            shapes: &self.shapes.list,
            shapes_below,
            base: renderer_draws.0.take().map(|group| (group, &plan.base[..])),
            draws: &renderer_draws.1,
        };
        self.renderer.render(&self.gpu, target, &frame);
        busy
    }

    /// 0 with many photos in view, 1 when one of them fills the window.
    fn neutral(&self) -> f32 {
        let shortest = self.size[0].min(self.size[1]).max(1.0);
        let share = self.camera.view.zoom as f32 * 0.83 / shortest;
        let t = ((share - 0.35) / 0.4).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// Soft discs behind each group.
    fn draw_groups(&mut self) {
        let ink = self.theme().ink;
        let (scale, shapes) = (self.scale, &mut self.shapes);
        let largest = 2.0 * self.size[0].max(self.size[1]);
        visit_groups(
            &self.scene,
            &self.camera,
            self.size,
            0.0,
            |index, at, radius| {
                if radius < 10.0 * scale {
                    return false;
                }
                // Rings much larger than the window are not recognizable as such.
                let visible = (1.0 - radius / largest).clamp(0.0, 1.0);
                if index > 0 && visible > 0.0 {
                    let fill = alpha(ink, 0.012 * visible);
                    let ring = alpha(ink, 0.1 * visible);
                    shapes.circle(at, radius, fill, scale.max(1.0), ring);
                }
                true
            },
        );
    }

    fn draw_labels(&mut self) {
        let theme = self.theme();
        let (s, size) = (self.scale, self.size);
        let mut labels = Vec::new();
        visit_groups(&self.scene, &self.camera, size, 0.0, |index, at, radius| {
            if radius < 34.0 * s {
                return false;
            }
            if index > 0 {
                labels.push((index, at, radius));
            }
            true
        });
        // Large groups first: they win where labels would overlap.
        labels.sort_by(|a, b| b.2.total_cmp(&a.2));
        let mut occupied: Vec<Rect> = Vec::new();
        for (index, at, radius) in labels {
            let group = &self.scene.layout.groups[index as usize];
            let height = (radius * 0.16).clamp(12.0 * s, 26.0 * s);
            let y = at[1] - radius - height * 0.8;
            if y < 0.0 || y > size[1] {
                continue;
            }
            let count = group.photos.len();
            let text = format!("{}  {count}", self.scene.labels[index as usize]);
            let width = self.text.width(&text, height);
            let rect = Rect::new(at[0] - width / 2.0, y - height * 0.6, width, height * 1.2);
            if width > radius * 2.4 || occupied.iter().any(|other| other.overlaps(&rect)) {
                continue;
            }
            self.text.draw(
                &mut self.shapes,
                &text,
                rect.x,
                y,
                height,
                alpha(theme.ink, 0.88),
            );
            occupied.push(rect);
        }
    }

    fn draw_controls(&mut self) {
        let theme = self.theme();
        let (s, [w, h]) = (self.scale, self.size);
        let photo_text = self.focused.map(|index| self.photo_text(index));
        let failed = self.fatal.is_some();
        let mut ui = Widgets::new(
            &mut self.shapes,
            &mut self.text,
            &mut self.interaction,
            theme,
            s,
        );
        let (margin, target) = (12.0 * s, TARGET * s);
        let mut pick = false;
        let place = |n: f32| Rect::new(margin + n * (target + 8.0 * s), margin, target, target);
        pick |= ui.icon_button(ADD_FOLDER, place(0.0), Icon::AddFolder);
        if ui.icon_button(SHOW_ALL, place(1.0), Icon::ShowAll) {
            self.focused = None;
            self.camera.show_all();
        }
        if !failed && self.scene.snapshot.folders.is_empty() {
            let size = [260.0 * s, 56.0 * s];
            let rect = Rect::new((w - size[0]) / 2.0, (h - size[1]) / 2.0, size[0], size[1]);
            pick |= ui.button(
                FIRST_FOLDER,
                rect,
                Some(Icon::AddFolder),
                "Choose a photo folder",
                true,
            );
            let text = "Memories only reads your photos. It never changes them.";
            let width = ui.text.width(text, 14.0 * s).min(w - 2.0 * margin);
            let y = rect.y + rect.h + 28.0 * s;
            ui.label(text, (w - width) / 2.0, y, width + 1.0, 14.0, 0.75);
        }

        if self.scene.duplicates {
            let sets = self.scene.layout.groups.len().saturating_sub(1);
            let label = format!("{sets} duplicated   ·   Show all photos");
            let left = place(2.0).x;
            let width = (260.0 * s).min(w - left - target - 2.0 * margin);
            let rect = Rect::new(left, margin, width, target);
            ui.surface(rect, 14.0);
            if ui.button(LEAVE_DUPLICATES, rect, None, &label, false) {
                self.engine.show_all_photos();
            }
        }

        // One line at the bottom: errors first, then messages, then the photo.
        let status = progress_text(&self.progress);
        let message = self.message.as_ref().map(|(text, _)| text.clone());
        let line = self.fatal.clone().or(message).or(photo_text).or(status);
        if let Some(text) = line {
            let padding = 16.0 * s;
            let width = ui
                .text
                .width(&text, 14.0 * s)
                .min(w - 2.0 * (margin + padding));
            let rect = Rect::new(
                (w - width) / 2.0 - padding,
                h - margin - 40.0 * s,
                width + 2.0 * padding,
                40.0 * s,
            );
            ui.surface(rect, 20.0);
            ui.label(
                &text,
                rect.x + padding,
                rect.center()[1],
                width + 1.0,
                14.0,
                1.0,
            );
        }

        let gear = Rect::new(w - margin - target, margin, target, target);
        if !self.panel.open && ui.icon_button(SETTINGS, gear, Icon::Settings) {
            self.panel.open = true;
        }
        let change = if self.panel.is_visible() {
            self.panel.draw(
                &mut ui,
                [w, h],
                &self.preferences,
                &self.scene.snapshot,
                &self.progress,
                [Some(&self.gpu.info.name), self.importer.as_ref()],
            )
        } else {
            None
        };
        ui.finish();
        match change {
            None => {}
            Some(Change::Close) => self.panel.open = false,
            Some(Change::Preferences(new)) => {
                self.preferences = new.clone();
                self.engine.set_preferences(new);
            }
            Some(Change::AddFolder) => pick = true,
            Some(Change::Rescan) => self.engine.rescan(),
            Some(Change::FindDuplicates) => {
                self.panel.open = false;
                self.engine.find_duplicates();
            }
            Some(Change::EnableFolder(id, on)) => self.engine.set_folder_enabled(id, on),
            Some(Change::FindFolder(id)) => self.actions.push(Action::PickFolder(Some(id))),
            Some(Change::ForgetFolder(id)) => self.engine.remove_folder(id),
        }
        if pick {
            self.actions.push(Action::PickFolder(None));
        }
    }

    /// For tests: center and zoom of the canvas.
    #[doc(hidden)]
    pub fn view(&self) -> crate::camera::View {
        self.camera.view
    }

    /// For tests: where a photo is in the window.
    #[doc(hidden)]
    pub fn photo_position(&self, index: usize) -> Point {
        let photo = &self.scene.base[index];
        self.camera.to_window(photo.x as f64, photo.y as f64)
    }

    #[doc(hidden)]
    pub fn message(&self) -> Option<&str> {
        self.message.as_ref().map(|(text, _)| text.as_str())
    }

    #[doc(hidden)]
    pub fn focused(&self) -> Option<usize> {
        self.focused
    }

    #[doc(hidden)]
    pub fn preferences(&self) -> &Preferences {
        &self.preferences
    }

    /// For tests: every tappable area of the last frame.
    #[doc(hidden)]
    pub fn target_rect(&self, id: u64) -> Option<Rect> {
        self.interaction.rect_of(id)
    }
}

fn day_of(taken: i64) -> i64 {
    if taken == i64::MIN {
        i64::MAX
    } else {
        taken.div_euclid(86_400)
    }
}
