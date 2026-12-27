//! One window: input in, frames out.

use crate::appear::ease;
use crate::arrivals::{self, Arrivals};
use crate::atlas::{self, Atlas};
use crate::bring::{self, Arrival};
use crate::camera::{Camera, Frame, Movement};
use crate::choosing::{self, Choosing, Lasso, Way};
use crate::dialog::{Ask, Dialog};
use crate::editor::{self, Editor, Verdict};

/// Below the open photo, if it was changed.
pub const SHOW_ORIGINAL: crate::widgets::Id = 4065;
use crate::finder::{with_word, Find, Finder};
use crate::gesture::{Gesture, Input, Key, PointerKind, Recognizer, DOUBLE_TAP};
use crate::help::Help;
use crate::icons::Icon;
use crate::library::Library;
use crate::menu::{color_of, own_group, own_value, whole_value, Choice, Menu};
use crate::merges::{self, Merges};
use crate::motion::{Motion, CLICKED, OPENED};
use crate::notices::Offer;
use crate::originals;
use crate::panel::{amount_of, criterion_name, Change, Panel, Shown};
use crate::people::{self, PeopleView};
use crate::photos::{
    absent, group_at, nearest_photo, photo_at, stored_size, visible_leaves, visit_groups, Base,
    Layer, Look, Place, Plan,
};
use crate::picker::{Answer, Deed, Picker, Purpose, Target, WrongClock};
use crate::pointing::Pointing;
use crate::promise;
use crate::prompts::{Prompt, Skip};
use crate::renderer::{Draw, FrameData, Globals, PhotoQuad, Shrinker, BARE};
use crate::resolve::{self, Resolving};
use crate::review::{self, Order, Reviewing};
use crate::shape::{Effect, Shapes};
use crate::shared::Shared;
use crate::slideshow::{self, Show};
use crate::sorting::{self, Sorter};
use crate::stereo::{Eyes, Mode};
use crate::stops::Stops;
use crate::terms::Terms;
use crate::text::Style;
use crate::theme::{alpha, Color, GLOW, LABELS};
use crate::timeline::{self, Act, Bar, Goal};
use crate::toolbar::{Tool, Toolbar};
use crate::video::{Screen, Wish};
use crate::welcome::{self, Start};
use crate::widgets::{Interaction, Widgets, TARGET};
use crate::{video, workers, Point, Rect};
use memories_engine::{
    face_model, fields, groups_around, import_label, is_lightroom_catalog, lens_names, Backup,
    Compared, Criterion, EditChange, EraseFaces, ExportFormat, FolderId, KnownLens, NoLens, Opened,
    Original, OriginalSearch, PhotoId, Removed, Review, Scene, Shot, Source, Trouble, View, ViewId,
    CAN_REMOVE, MAIN_VIEW,
};
use memories_engine::{AboutFaces, Example, PeopleGuess};
use memories_gpu::wgpu;
use memories_log::{debug, log_enabled, trace, Level};
use memories_profile::scope;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Seconds that the first frame after a pause moves things on.
/// Of the pen that marks what was searched for.
const WRITTEN: Color = [1.0, 0.8, 0.1, 1.0];
const FIRST_STEP: f64 = 1.0 / 60.0;
/// Longest step, in seconds. Down to four frames per second, movement keeps its
/// speed.
const LONGEST_STEP: f64 = 0.25;
/// A canvas dragged by more than this share of the window's shortest side in a
/// second is passing photos, not looking at them.
const DRAGGED_FAST: f64 = 0.5;
/// Kept free by an opened photo beside it, and above and below, where the controls are.
const MARGIN: [f32; 2] = [24.0, 70.0];
/// Seconds a message stays visible.
const MESSAGE_TIME: f64 = 8.0;
/// An error is read more than once, and copied.
const ERROR_TIME: f64 = 25.0;
const COPY_MESSAGE: u64 = 1510;
/// The processor should need far less for a frame. Then it is in the log.
const SLOW: Duration = Duration::from_millis(30);

/// Identifiers of the floating buttons. The panel uses its own.
/// Tabs count up from here.
const TABS: u64 = 4000;
const CLOSE_TAB: u64 = 3999;
/// Height of the bar with the tabs, and least width of one, in logical pixels.
const TAB_BAR: f32 = 60.0;
const TAB_WIDTH: f32 = 120.0;

/// Logical size from which on everything grows with the window. Usual screens have
/// less, and there the scale of the system is the right one.
const LARGE: [f32; 2] = [2200.0, 1240.0];
/// Controls have their full size in windows of this logical size and more, which are
/// all that phones and computers normally have.
const SMALL: f32 = 320.0;

/// Pixels per logical pixel. The system's, but larger on very large screens that are
/// not scaled, and smaller where controls would not fit into the window.
fn faded(opacity: f32) -> Effect {
    Effect {
        opacity,
        ..Effect::NONE
    }
}

fn fitting_scale([w, h]: [f32; 2], system: f32) -> f32 {
    let system = if system.is_finite() && system > 0.0 {
        system
    } else {
        1.0
    };
    let (w, h) = (w.max(1.0) / system, h.max(1.0) / system);
    let grow = (w / LARGE[0]).min(h / LARGE[1]).max(1.0);
    let shrink = (w.min(h) / SMALL).min(1.0);
    system * grow * shrink
}

/// What the file of one photo is wanted for.
#[derive(Clone, Copy)]
enum Wanted {
    /// To be shown in the file browser.
    Shown,
    Path,
    Folder,
}

/// What only the window system can do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Put this text where other programs can paste it.
    Copy(String),
    /// The same with files, and what to say then.
    CopyFiles(Vec<PathBuf>, String),
    /// Ask for a folder and pass it to [`Shared::folder_picked`]. With an ID, it
    /// is the new location of that folder.
    PickFolder(Option<FolderId>),
    /// Ask for a folder and pass it to [`Viewer::dropped`].
    PickImport,
    /// Ask for a catalog of Lightroom, then pass it to [`Viewer::dropped`].
    PickLightroom,
    /// Ask for a folder, then call [`Shared::backup_picked`].
    PickBackupFolder,
    /// Ask for a backup, then call [`Viewer::ask_to_restore`].
    PickBackup,
    /// Opens the folder of a file, with the file marked.
    ShowFile(PathBuf),
    /// Ask for a folder for exports, then call [`Shared::export_picked`]. With photos,
    /// they are exported into it, and otherwise it is kept for all exports.
    PickExportFolder(Option<(Vec<PhotoId>, ExportFormat)>),
    /// End the program and start it again, because there is a new version.
    StartAgain,
    /// Destroys what is known about faces, with `true` also in backups, and starts the program
    /// again.
    EraseFaces(EraseFaces, bool),
    /// Close the library, go back to this backup, and open it again.
    Restore(PathBuf),
    /// Ask for a folder and pass it to [`Shared::library_picked`].
    PickLibrary,
    /// Ask for a folder for the library itself.
    PickPlace,
    /// Look again for the library where it was.
    FindPlace,
    /// Begin a new library in the usual place.
    NewPlace,
    /// Open a window with this title and give it [`Viewer::with_id`].
    OpenWindow(ViewId, String),
    /// The same, but as a tab of this window. It becomes the one in front.
    OpenTab(ViewId, String),
    /// By position, as in [`Viewer::set_tabs`].
    SelectTab(usize),
    CloseTab(usize),
    /// The tab in front, or the window if it is the only one.
    CloseWindow,
    ToggleFullscreen,
    /// The same as [`Action::OpenWindow`], and a slideshow begins there.
    OpenSlides(ViewId, String),
    /// Remember which group is shown on which screen now, or show all of that again.
    KeepSlides,
    StartSlides,
    /// Open this file in the program that the user has for it.
    OpenFile(PathBuf),
}

/// Changing more photos than this at once has to be confirmed.
const MANY: usize = 100;
const CAN_UNDO: &str = "You can undo it with Ctrl+Z or in the settings";

fn do_to(shared: &mut Shared, photos: Vec<PhotoId>, deed: Deed) {
    match deed {
        Deed::Edit(change) => shared.engine.edit(photos, change),
        Deed::Assign(field, value) => {
            // Stars and the like are seen at once.
            if ["Rating", "Color", fields::FLAG]
                .iter()
                .all(|name| field != *name)
            {
                let what = match photos.len() {
                    1 => "Photo".to_owned(),
                    count => format!("{count} photos"),
                };
                shared.notices.confirm(&format!("{what} added to {value}"));
            }
            shared.engine.assign(photos, &field, &value);
        }
        Deed::Unassign(value) => shared.engine.unassign(photos, value),
        Deed::Clear(field) => shared.engine.clear(photos, field),
    }
}

/// Chosen photos that get a line around them. More could not be told apart.
const MOST_OUTLINED: usize = 5000;
/// Height of a badge on a photo, which grows with the scale of the interface like all else.
const BADGE: f32 = 20.0;
/// Badges fade in while the longer side of photos grows from the first to the second, as
/// multiples of the height of a badge. So it looks the same on every screen.
const BADGES_ON: [f32; 2] = [8.5, 12.0];
/// A badge that hardly fits on its photo fades in with so many logical pixels of room.
const FITTING: f32 = 14.0;

/// When a window has to be drawn again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Now,
    /// Only slow movement, but as smooth as the screen can show it.
    Smooth,
    /// Only slow movement: thirty times per second is enough, and saves energy.
    Soon,
    /// Not before something happens.
    OnChange,
}

/// A pointer that went down on a control instead of the canvas.
struct UiPointer {
    id: u64,
    start: Point,
    last: Point,
    dragging: bool,
}

pub struct Viewer {
    id: ViewId,
    base: Base,
    /// The next scene, while it is copied to the GPU.
    arriving: Option<Arc<Scene>>,
    shapes: Shapes,

    size: [f32; 2],
    scale: f32,
    /// Parts of the window that the system covers: left, top, right, bottom.
    insets: [f32; 4],
    /// It shows all shots of one burst.
    of_burst: bool,
    /// Where the words that were searched for are, by photo. For this scene.
    written: HashMap<PhotoId, Vec<[Point; 4]>>,
    /// See [`Viewer::set_room`].
    room: Option<[f32; 2]>,
    /// Parts of the window beyond the edge of the screen, in the same order.
    off_screen: [f32; 4],
    /// The system can open more than one window.
    windows: bool,
    tabs: Tabs,
    now: f64,
    /// Nothing was moving in the last frame, so none followed it at once.
    paused: bool,
    camera: Camera,
    /// The view of the last frame.
    seen: crate::camera::View,
    /// Until when the canvas counts as dragged quickly.
    dragged_until: f64,
    /// Originals asked for in the last frame, with their sizes.
    loading: HashMap<PhotoId, u32>,
    /// What the last frame drew.
    drawn: Plan,
    motion: Motion,
    /// When the user last did anything.
    /// A tap that may still become a double tap, and when it no longer can.
    first_tap: Option<(f64, Point)>,
    /// Where the mouse was in the last frame.
    hovered_at: Option<Point>,
    /// The photo that the wheel zooms in on, and where the mouse was. It stays the
    /// same one while the view moves below the mouse.
    zooming_on: Option<(usize, Point)>,
    /// See [`Viewer::set_input_time`].
    input_time: f64,
    /// Seconds of movement, for icons.
    clock: f64,
    gestures: Recognizer,
    interaction: Interaction,
    ui_pointer: Option<UiPointer>,
    panel: Panel,
    help: Help,
    /// What came with an import.
    arrivals: Arrivals,
    /// The library in numbers.
    library: Library,
    timeline: Bar,
    /// A question in front of everything else.
    dialog: Option<Dialog>,
    /// Goes through duplicates, in front of everything but that.
    review: Option<Reviewing>,
    /// How far an opened photo whose file is missing is fully visible.
    opened: f32,
    /// What can be searched for in this library, as of the last time, and whether to ask.
    examples: Arc<Vec<Example>>,
    wants_examples: bool,
    /// How searches are drawn, for the fields of the library as of the last scene.
    terms: Terms,
    /// The user decides about photos that may be the same picture.
    resolving: Option<Resolving>,
    /// What was merged into a group, in front of everything.
    merges: Option<Merges>,
    /// Who is in the photos.
    people: Option<PeopleView>,
    /// Photos one after the other, in front of everything.
    show: Option<Show>,
    /// The photos on a map, in front of everything but a slideshow.
    atlas: Option<Atlas>,
    /// Photos one at a time, to decide about each.
    sorter: Option<Sorter>,
    /// A slideshow begins with the first photos.
    show_begins: bool,
    /// The group of the user that this window was opened for.
    bound: Option<u32>,
    /// The changes of a photo were copied, see [`Shared::copied`].
    has_copied: bool,
    /// Changes a photo, in front of everything but a question.
    editor: Option<Editor>,
    /// How many shapes of the last frame go below its pictures.
    review_shapes: u32,
    finder: Finder,
    /// Of the open photo, if it is for 3D.
    eyes: Eyes,
    /// The open video.
    /// The video that the user looks at.
    screen: Screen,
    /// Those that play as well, because they are still in the window.
    others: Vec<Screen>,
    /// The video that was opened at the last frame.
    film_opened: Option<PhotoId>,
    /// Labels in the corners of that photo.
    corners: Vec<Rect>,
    cursor: Point,

    scene: Arc<Scene>,
    /// The first scene with photos shows all of them; later ones do not move.
    placed: bool,
    /// Photo last flown to, as an index into the scene.
    focused: Option<usize>,
    /// The photo that keys act on while none is open.
    selected: Option<usize>,
    /// Photos chosen together. The menu and the keys act on all of them.
    choosing: Choosing,
    /// How far the ways to choose have grown out of their button.
    ways_shown: f32,
    /// Shift, and Control or Command, are held down.
    held: [bool; 2],
    /// The first-time setup is shown although there are photos.
    setup: bool,
    /// The promise of the author was read, up to this page.
    promised: bool,
    promise_page: usize,
    /// The zoom at which `focused` was opened.
    opened_zoom: f64,
    stops: Stops,
    /// Files were asked for to copy them: where the menu was, and whether they are of several
    /// photos, which are copied without asking which.
    copying: Option<(Point, bool)>,
    /// What the next file that is found is wanted for.
    wanted_file: Option<Wanted>,
    /// Those that a menu asks about.
    to_copy: Vec<(PathBuf, u64)>,
    pointing: Pointing,
    message: Option<(String, f64)>,
    /// It is about something that did not work.
    message_fails: bool,
    /// Until when the button says that it was copied.
    message_copied: f64,
    /// Photo whose details are shown and whose path is on its way.
    asked: Option<PhotoId>,
    /// Text for the photo that keys act on, by its place in the scene.
    described: Option<(usize, String)>,
    /// Opened by a right click or long press. Stays until it has faded out.
    menu: Option<Menu>,
    /// Asks for the name of a group. Stays until it has faded out.
    picker: Option<Picker>,
    /// Asks what to do with new files. Stays until it has faded out.
    arrival: Option<Arrival>,
    /// Files are held over the window, and how far the sign of that is visible.
    hovering: bool,
    hover_shown: f32,
    /// The last thing used to point was a finger.
    touch: bool,
    /// Where the debug overlay was drawn in the last frame.
    overlay: Option<Rect>,
    actions: Vec<Action>,
}

#[derive(Default)]
struct Tabs {
    titles: Vec<String>,
    active: usize,
    open: bool,
    /// 0 is hidden, 1 completely visible.
    shown: f32,
}

impl Viewer {
    /// The main window, showing the whole library.
    pub fn new(shared: &Shared, size: [f32; 2], scale: f32) -> Self {
        Self::with_id(shared, MAIN_VIEW, size, scale)
    }

    /// The window for an [`Action::OpenWindow`].
    pub fn with_id(shared: &Shared, id: ViewId, size: [f32; 2], scale: f32) -> Self {
        let scale = fitting_scale(size, scale);
        Self {
            id,
            of_burst: shared.is_burst(id),
            base: Base::new(&shared.gpu),
            arriving: None,
            shapes: Shapes::default(),
            size,
            scale,
            insets: [0.0; 4],
            written: HashMap::new(),
            room: None,
            off_screen: [0.0; 4],
            windows: true,
            tabs: Tabs::default(),
            now: 0.0,
            paused: true,
            camera: {
                let mut camera = Camera::new(size);
                camera.set_margin(MARGIN.map(|side| side * scale));
                camera
            },
            seen: Camera::new(size).view,
            dragged_until: f64::MIN,
            loading: HashMap::new(),
            drawn: Plan::default(),
            motion: Motion::default(),
            first_tap: None,
            hovered_at: None,
            zooming_on: None,
            input_time: 0.0,
            clock: 0.0,
            gestures: Recognizer::new(scale),
            interaction: Interaction::default(),
            ui_pointer: None,
            panel: Panel::default(),
            help: Help::default(),
            arrivals: Arrivals::default(),
            library: Library::default(),
            timeline: Bar::default(),
            dialog: None,
            review: None,
            opened: 0.0,
            resolving: None,
            merges: None,
            people: None,
            examples: Default::default(),
            wants_examples: false,
            terms: Terms::new(&Default::default()),
            editor: None,
            has_copied: false,
            show: None,
            atlas: None,
            sorter: None,
            show_begins: false,
            bound: shared.bound(id),
            review_shapes: 0,
            finder: Finder::default(),
            eyes: Eyes::default(),
            screen: Screen::default(),
            others: Vec::new(),
            film_opened: None,
            corners: Vec::new(),
            cursor: [size[0] / 2.0, size[1] / 2.0],
            scene: Default::default(),
            placed: false,
            focused: None,
            selected: None,
            choosing: Choosing::default(),
            ways_shown: 0.0,
            held: [false; 2],
            opened_zoom: 0.0,
            stops: Stops::default(),
            copying: None,
            wanted_file: None,
            to_copy: Vec::new(),
            pointing: Pointing::default(),
            setup: false,
            promised: false,
            promise_page: 0,
            message: None,
            message_fails: false,
            message_copied: 0.0,
            asked: None,
            described: None,
            menu: None,
            picker: None,
            arrival: None,
            hovering: false,
            hover_shown: 0.0,
            touch: false,
            overlay: None,
            actions: Vec::new(),
        }
    }

    pub fn id(&self) -> ViewId {
        self.id
    }

    pub(crate) fn is_main(&self) -> bool {
        self.id == MAIN_VIEW
    }

    pub fn resize(&mut self, size: [f32; 2], scale: f32) {
        let scale = fitting_scale(size, scale);
        self.size = size;
        self.scale = scale;
        self.gestures.scale = scale;
        self.camera.resize(size);
        self.camera.set_margin(MARGIN.map(|side| side * self.scale));
        if let Some(atlas) = &mut self.atlas {
            atlas.resize(size, scale);
        }
    }

    /// Keeps controls away from the edges, where a phone has its camera and the
    /// system its bars. Photos are still drawn there.
    pub fn set_insets(&mut self, insets: [f32; 4]) {
        self.insets = insets;
        self.panel.insets = insets;
        self.help.insets = insets;
        self.arrivals.insets = insets;
    }

    /// The window is larger than the screen in its middle, which the controls and an opened
    /// photo should fit into. See [`crate::screens`].
    pub fn set_room(&mut self, room: Option<[f32; 2]>) {
        self.room = room;
        self.camera.set_room(room);
        let apart = room.is_some();
        (self.panel.apart, self.help.apart, self.arrivals.apart) = (apart, apart, apart);
    }

    /// Where one photo at a time is shown.
    fn stage(&self) -> Rect {
        let [w, h] = self.size;
        let [own_w, own_h] = self.room.unwrap_or(self.size);
        Rect::new((w - own_w) / 2.0, (h - own_h) / 2.0, own_w, own_h)
    }

    /// A menu or question is open, for which [`Viewer::set_off_screen`] matters.
    pub fn has_popup(&self) -> bool {
        self.menu.is_some()
            || self.picker.is_some()
            || self.dialog.is_some()
            || self.arrival.is_some()
    }

    /// Keeps menus and questions on the screen when the window is partly beyond its
    /// edge. Everything else stays where it is in the window.
    pub fn set_off_screen(&mut self, sides: [f32; 4]) {
        self.off_screen = sides;
    }

    /// Whether the menu offers new windows besides new tabs.
    pub fn allow_windows(&mut self, allowed: bool) {
        self.windows = allowed;
    }

    /// The names of all tabs of the window, and which of them this one is.
    pub fn set_tabs(&mut self, titles: &[&str], active: usize) {
        let tabs = &mut self.tabs;
        tabs.open = titles.len() > 1;
        // The bar keeps its contents while it disappears.
        if tabs.open && (tabs.active != active || tabs.titles != titles) {
            tabs.titles = titles.iter().map(|title| title.to_string()).collect();
            tabs.active = active;
        }
    }

    /// A new tab does not make its bar appear again.
    pub fn follow(&mut self, other: &Viewer) {
        self.tabs.shown = other.tabs.shown;
    }

    /// The user holds files over the window, or does not any more.
    pub fn set_hovering(&mut self, hovering: bool) {
        self.hovering = hovering;
    }

    /// Asks what to do with these files and folders.
    pub fn dropped(&mut self, mut paths: Vec<PathBuf>) {
        self.hovering = false;
        // That needs another question.
        if paths.len() > 1 && paths.iter().any(|path| is_lightroom_catalog(path)) {
            paths.retain(|path| !is_lightroom_catalog(path));
            self.show_message("Drop a Lightroom catalog by itself to import it".into());
        }
        if paths.is_empty() {
            return;
        }
        self.close_menu();
        self.close_picker();
        self.panel.drawer.open = false;
        match self.arrival.as_mut().filter(|arrival| arrival.is_open()) {
            Some(arrival) => arrival.add(paths),
            None => self.arrival = Some(Arrival::new(paths)),
        }
    }

    pub fn show_message(&mut self, text: String) {
        // One line only.
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.message = Some((text, self.now + MESSAGE_TIME));
        (self.message_fails, self.message_copied) = (false, 0.0);
    }

    /// The same for something that did not work.
    pub fn show_error(&mut self, text: String) {
        self.show_message(text);
        self.message = self
            .message
            .take()
            .map(|(text, _)| (text, self.now + ERROR_TIME));
        self.message_fails = true;
    }

    /// For tests: as if the GPU had room for only this many photos in a buffer.
    #[doc(hidden)]
    pub fn set_piece(&mut self, shared: &Shared, size: u32) {
        self.base.set_piece(&shared.gpu, &self.scene, size);
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// This video is open here.
    pub(crate) fn watches(&self, video: PhotoId) -> bool {
        let index = self.screen.index();
        index.is_some_and(|index| self.scene.photo_at(index) == Some(video))
    }

    pub(crate) fn video_opened(&mut self, video: PhotoId, opened: Opened) {
        self.screen.opened(video, opened);
    }

    /// The window or tab is not in front any more. Nobody should hear a video then.
    pub fn leave(&mut self) {
        self.others.clear();
        self.screen.pause();
    }

    fn ask_for_file(&mut self, shared: &Shared, index: usize, wanted: Wanted) {
        self.wanted_file = Some(wanted);
        shared
            .engine
            .files(self.id, vec![self.scene.photo_id(index)]);
    }

    /// The files of the photos that the user wants to copy.
    pub(crate) fn files_found(&mut self, files: Vec<(PathBuf, u64)>) {
        if let Some(wanted) = self.wanted_file.take() {
            // The picture comes before a RAW file beside it.
            let Some((path, _)) = files.into_iter().next() else {
                return self.show_message("The file is not there".into());
            };
            let (text, said) = match wanted {
                Wanted::Shown => return self.actions.push(Action::ShowFile(path)),
                Wanted::Path => (path.as_path(), "The path of the file is copied"),
                Wanted::Folder => (
                    path.parent().unwrap_or(&path),
                    "The path of the folder is copied",
                ),
            };
            let text = text.to_string_lossy().into_owned();
            self.actions.push(Action::Copy(text));
            return self.show_message(said.into());
        }
        let Some((at, many)) = self.copying.take() else {
            return;
        };
        if files.is_empty() {
            return self.show_message("There is no file that can be copied now".into());
        }
        if many || files.len() == 1 {
            return self.copy_files(files.into_iter().map(|(path, _)| path).collect());
        }
        self.menu = Some(Menu::of_files(at, &files));
        self.interaction.focus = None;
        self.to_copy = files;
    }

    fn copy_files(&mut self, files: Vec<PathBuf>) {
        let said = match &*files {
            [file] => {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                format!("{name} is copied. Paste it wherever you like")
            }
            files => format!(
                "{} files are copied. Paste them wherever you like",
                files.len()
            ),
        };
        self.actions.push(Action::CopyFiles(files, said));
    }

    /// The path of a photo has arrived.
    pub(crate) fn located(&mut self, photo: PhotoId, path: &Path, has_raw: bool) {
        // Only if the details of that photo are still wanted.
        if self.asked == Some(photo) {
            let details = self.message.take().map(|(text, _)| text);
            let mut path = path.display().to_string();
            if has_raw {
                path += " · with RAW file";
            }
            self.show_message(match details {
                Some(text) => format!("{text} · {path}"),
                None => path,
            });
            self.asked = None;
        }
    }

    /// Shows a new scene, at once or when all of it is on the GPU.
    pub(crate) fn set_scene(&mut self, shared: &Shared, scene: Arc<Scene>) {
        let same = |other: &Arc<Scene>| Arc::ptr_eq(&other.base, &scene.base);
        if self
            .arriving
            .as_ref()
            .is_none_or(|arriving| !same(arriving))
        {
            self.base.start_again();
        }
        if self.base.is_large(&scene) && !same(&self.scene) {
            self.arriving = Some(scene);
        } else {
            self.arriving = None;
            self.take_scene(shared, scene);
        }
    }

    /// Goes on with one that is too large for one frame.
    fn receive(&mut self, shared: &Shared) {
        let ready = |scene: &mut Arc<Scene>| self.base.prepare(&shared.gpu, scene);
        if let Some(scene) = self.arriving.take_if(ready) {
            self.take_scene(shared, scene);
        }
    }

    fn take_scene(&mut self, shared: &Shared, scene: Arc<Scene>) {
        if self.is_main() && self.arrivals.look(&scene.snapshot) {
            let room = self.size[0] >= arrivals::ROOM * self.scale;
            let free = !self.panel.is_open() && !self.help.is_open() && !self.is_covered();
            if room && free && !shared.preferences.is_silenced(arrivals::NAME) {
                self.arrivals.drawer.open = true;
            }
        }
        let _scope = scope("take a new scene").of(scene.base.len());
        let regrouped = scene.criteria != self.scene.criteria
            || scene.duplicates != self.scene.duplicates
            || scene.search != self.scene.search;
        let respaced = scene.spacing != self.scene.spacing;
        let all_shown = self.shows_all();
        let radius = |scene: &Scene| scene.layout.groups.first().map_or(1.0, |g| g.radius);
        let share = radius(&scene) / radius(&self.scene).max(1e-9);
        let open_at = self.focused.map(|i| self.motion.photo(&self.scene, i));
        let open_before = self.focused.map(|index| self.scene.photo_id(index));
        let spot = |index: usize| {
            let group = self.scene.base.get(index)?.group;
            Some((self.scene.photo_id(index), name(&self.scene, group)))
        };
        let focused = self.focused.and_then(spot);
        let selected = self.selected.and_then(spot);
        // The same for an open menu, or it would close during every import.
        let open = self.menu.as_ref().filter(|menu| menu.is_open());
        let subject = open.map(|menu| {
            let group = menu.group.and_then(|group| name(&self.scene, group));
            (menu.photo.map(spot), menu.group.map(|_| group))
        });
        if !Arc::ptr_eq(&self.scene.base, &scene.base) {
            self.base.set_scene(&shared.gpu, &scene);
        }
        self.camera.extent = scene.layout.groups.first().map_or(1.0, |g| g.radius);
        // Keep the photo that was opened, wherever it is now.
        let find = |(photo, group): (PhotoId, Option<u64>)| {
            let places = |photo: PhotoId| {
                let row = scene.snapshot.photos.position(photo)? as u32;
                let photos = scene.layout.photos.iter().enumerate();
                let places = photos.filter(move |(_, p)| p.row == row).map(|(i, _)| i);
                // A photo can be in several groups. Stay in the same one.
                let same = |i: &usize| name(&scene, scene.base[*i].group) == group;
                places.clone().find(same).or(places.min())
            };
            // Another file of the picture may have taken its place.
            places(photo).or_else(|| {
                let mut sets = scene.versions.iter();
                let set = sets.find(|(_, files)| files.contains(&photo))?;
                places(*set.0)
            })
        };
        let place = |photo: PhotoId| find((photo, None));
        self.screen.follow(place);
        self.others.retain_mut(|own| own.follow(place));
        self.focused = focused.and_then(find);
        self.selected = selected.and_then(find);
        let old = &self.scene;
        // The next turn of the wheel goes on with the same photo, although another
        // one can be under the mouse by now.
        let zooming_on = self.zooming_on.filter(|_| !regrouped && !respaced);
        self.zooming_on = zooming_on.and_then(|(index, from)| Some((find(spot(index)?)?, from)));
        self.motion.renumber(|index| {
            let group = old.base.get(index)?.group;
            find((old.photo_id(index), name(old, group)))
        });
        let subject = subject.map(|(photo, group)| {
            let photo = photo.map(|spot| spot.and_then(find));
            (photo, group)
        });
        if let Some((photo, group)) = subject {
            let group = group.map(|name| name.and_then(|name| find_group(&scene, name)));
            // Gone, or in another place because of a new grouping.
            if regrouped || photo == Some(None) || group == Some(None) {
                self.close_menu();
            } else if let Some(menu) = &mut self.menu {
                menu.renew(&scene, photo.flatten(), group.flatten());
            }
        }
        if let Some(picker) = &mut self.picker {
            picker.renew(&scene.snapshot.fields);
            if picker.is_search() {
                picker.found(&scene);
            }
        }
        self.written.clear();
        self.choosing.renew(&scene);
        self.terms = Terms::new(&scene.snapshot.fields);
        if let Some(own) = &mut self.merges {
            own.renew(&scene);
        }
        if let Some(own) = &mut self.people {
            own.renew(&scene);
        }
        self.described = None;
        // Giving back the memory of a large one takes long.
        shared
            .engine
            .take_back(std::mem::replace(&mut self.scene, scene));
        if let Some(show) = &mut self.show {
            show.follow(&self.scene);
            if show.is_empty() {
                show.close();
            }
        }
        if let Some(sorter) = &mut self.sorter {
            sorter.follow(&self.scene);
        }
        self.motion.place(&self.scene);
        if self.scene.base.is_empty() {
            // What is found next comes from where the view is.
            self.placed &= !self.scene.search.is_empty();
        } else if !self.placed || (regrouped && self.focused.is_none()) {
            if !self.is_main() && self.scene.base.len() == 1 {
                self.open_photo(Some(0));
            } else {
                self.camera.show_all();
            }
            if !self.placed {
                self.camera.jump();
                self.seen = self.camera.view;
            }
            self.placed = true;
        } else if regrouped {
            self.open_photo(self.focused);
        } else if let (true, Some(index), Some([x, y])) = (respaced, self.focused, open_at) {
            // It stays where it is in the window, and the others move.
            let [new_x, new_y] = self.motion.photo(&self.scene, index);
            self.camera.follow(1.0, [new_x - x, new_y - y]);
        } else if respaced && all_shown {
            self.camera.show_all();
        } else if respaced {
            // The same part of the library stays in the middle.
            self.camera.follow(share, [0.0; 2]);
        } else if let Some(index) = self.focused {
            // Another file has taken its place, and is somewhere else. It shows
            // the same, so the user should not notice the move.
            if open_before != Some(self.scene.photo_id(index)) {
                self.open_photo(Some(index));
                self.camera.jump();
                self.seen = self.camera.view;
            }
        }
    }

    /// When the next input happens, on the clock of [`Viewer::frame`]. Without it,
    /// input counts as happening at the last frame, which can be long ago.
    pub fn set_input_time(&mut self, now: f64) {
        self.input_time = now;
    }

    pub fn input(&mut self, shared: &mut Shared, input: Input) {
        let time = self.now.max(self.input_time);
        if !matches!(input, Input::Down(..) | Input::Move(..) | Input::Up(..)) {
            // The user has gone on to something else.
            self.first_tap = None;
        }
        self.screen.stir();
        // Notices only count down while somebody is there.
        shared.notices.used();
        if let Some(show) = &mut self.show {
            show.stir();
        }
        match input {
            Input::Down(kind, id, at) => {
                self.cursor = at;
                self.touch = kind == PointerKind::Touch;
                self.interaction.focus = None;
                self.interaction.hover = (kind == PointerKind::Mouse).then_some(at);
                if self.ui_pointer.is_some() {
                    return;
                }
                if !self.gestures.is_active() && self.interaction.covers(at) {
                    self.interaction.pressed = self.interaction.target_at(at);
                    self.interaction.pointer = Some(at);
                    self.interaction.began = Some(at);
                    self.interaction.sliding = false;
                    self.ui_pointer = Some(UiPointer {
                        id,
                        start: at,
                        last: at,
                        dragging: false,
                    });
                    return;
                }
                let gesture = self.gestures.down(kind, id, at, time);
                if self.gestures.count() == 2 {
                    self.stops.pinch_begins();
                }
                self.gesture(shared, gesture, time);
            }
            Input::Move(kind, id, at) => {
                self.cursor = at;
                self.interaction.hover = (kind == PointerKind::Mouse).then_some(at);
                if let Some(pointer) = self.ui_pointer.as_mut().filter(|p| p.id == id) {
                    let moved = (at[0] - pointer.start[0]).hypot(at[1] - pointer.start[1]);
                    self.interaction.pointer = Some(at);
                    let far = !self.interaction.sliding && moved > 10.0 * self.scale;
                    let sideways =
                        (at[0] - pointer.start[0]).abs() > (at[1] - pointer.start[1]).abs();
                    if far
                        && !pointer.dragging
                        && (sideways || self.interaction.pressed.is_some_and(editor::is_free))
                        && self.interaction.is_slider(self.interaction.pressed)
                    {
                        self.interaction.sliding = true;
                    } else if far && !pointer.dragging {
                        // Sliding scrolls instead of pressing.
                        pointer.dragging = true;
                        self.interaction.pressed = None;
                    }
                    if pointer.dragging {
                        let dy = pointer.last[1] - at[1];
                        if shared.notices.contains(pointer.start) {
                            shared.notices.scroll_by(dy);
                        } else if self.finder.contains(pointer.start) {
                            self.finder.drawer.scroll_by(dy);
                        } else if self
                            .panel
                            .rect(self.size, self.scale)
                            .contains(pointer.start)
                        {
                            self.panel.drawer.scroll_by(dy);
                        } else if self
                            .help
                            .rect(self.size, self.scale)
                            .contains(pointer.start)
                        {
                            self.help.drawer.scroll_by(dy);
                        } else if self
                            .arrivals
                            .rect(self.size, self.scale)
                            .contains(pointer.start)
                        {
                            self.arrivals.drawer.scroll_by(dy);
                        }
                        pointer.last = at;
                    }
                    return;
                }
                for gesture in self.gestures.moved(id, at, time) {
                    self.gesture(shared, gesture, time);
                }
            }
            Input::Up(kind, id, at) => {
                if self.ui_pointer.take_if(|p| p.id == id).is_some() {
                    let sliding = std::mem::take(&mut self.interaction.sliding);
                    self.interaction.pointer = Some(at);
                    let pressed = self.interaction.pressed.take();
                    // A slider follows the pointer beyond its area.
                    let on_it = sliding || self.interaction.target_at(at) == pressed;
                    if pressed.is_some() && on_it {
                        self.interaction.clicked = pressed;
                    }
                } else if let Some(gesture) = self.gestures.up(id, at, time) {
                    self.gesture(shared, gesture, time);
                }
                if !self.gestures.is_active() {
                    self.eyes.release();
                }
                if let Some(line) = self.choosing.line.take().filter(|line| line.len() > 1) {
                    self.choose_drawn(&line);
                }
                if kind == PointerKind::Touch {
                    self.interaction.hover = None;
                }
            }
            Input::Cancel => {
                self.choosing.line = None;
                self.eyes.release();
                self.gestures.cancel();
                self.ui_pointer = None;
                self.interaction.pressed = None;
                self.interaction.hover = None;
            }
            Input::Wheel(at, notches) if self.sorter().is_some() => {
                let (scene, inside, s) = (self.scene.clone(), self.inside(), self.scale);
                if let Some(sorter) = self.sorter() {
                    sorter.zoom_by(&scene, inside, s, at, 1.25f32.powf(notches));
                }
            }
            Input::Scroll(dx, dy) if self.sorter().is_some() => {
                self.sort_gesture(Gesture::Pan(dx, dy));
            }
            Input::Magnify(at, factor) if self.sorter().is_some() => {
                self.sort_gesture(Gesture::Zoom(at, factor));
            }
            Input::Wheel(at, notches) if self.map().is_some() => {
                let free = !self.interaction.covers(at);
                if let Some(atlas) = self.map().filter(|_| free) {
                    atlas.zoom_to(at, 1.25f32.powf(notches));
                }
            }
            Input::Wheel(at, notches) => {
                if shared.notices.contains(at) {
                    shared.notices.scroll_by(-notches * 60.0 * self.scale);
                } else if self.finder.contains(at) {
                    self.finder.drawer.scroll_by(-notches * 60.0 * self.scale);
                } else if self.over_panel(at) {
                    self.panel.drawer.scroll_by(-notches * 60.0 * self.scale);
                } else if self.over_help(at) {
                    self.help.drawer.scroll_by(-notches * 60.0 * self.scale);
                } else if self.over_arrivals(at) {
                    self.arrivals.drawer.scroll_by(-notches * 60.0 * self.scale);
                } else {
                    self.wheel(at, 1.25f32.powf(notches), time);
                }
            }
            Input::Scroll(dx, dy) if self.map().is_some() => {
                if let Some(atlas) = self.map() {
                    atlas.pan(dx, dy);
                }
            }
            Input::Scroll(dx, dy) => {
                if self.finder.contains(self.cursor) {
                    self.finder.drawer.scroll_by(-dy);
                } else if self.over_panel(self.cursor) {
                    self.panel.drawer.scroll_by(-dy);
                } else if self.over_help(self.cursor) {
                    self.help.drawer.scroll_by(-dy);
                } else if self.over_arrivals(self.cursor) {
                    self.arrivals.drawer.scroll_by(-dy);
                } else if !self.is_covered() {
                    self.zooming_on = None;
                    self.camera.pan(dx, dy);
                }
            }
            Input::Magnify(at, factor) if self.map().is_some() => {
                if let Some(atlas) = self.map() {
                    atlas.zoom_now(at, factor);
                }
            }
            Input::Magnify(..) if self.is_covered() => {}
            Input::Magnify(at, factor) => self.pinch(at, factor, time),
            Input::Secondary(at) => {
                if !self.interaction.covers(at) {
                    self.gesture(shared, Gesture::LongPress(at), time);
                }
            }
            Input::Modifiers { shift, control } => self.held = [shift, control],
            Input::Key(key) if self.dialog.as_ref().is_some_and(Dialog::is_open) => {
                self.dialog_key(shared, key);
            }
            Input::Key(key) if self.wants_text() && self.picker_key(shared, key) => {
                self.search_as_typed(shared);
            }
            Input::Key(key) => {
                trace!("key {key:?}");
                self.zooming_on = None;
                self.stops = Stops::default();
                self.key(shared, key);
            }
            Input::Text(text) => {
                let known = &self.scene.snapshot.fields;
                if let Some(picker) = self.picker.as_mut().filter(|p| p.is_open()) {
                    picker.typed(&text, known);
                }
                self.search_as_typed(shared);
            }
        }
    }

    fn size_of(&self, index: usize) -> [f64; 2] {
        let photo = &self.scene.base[index];
        [photo.width as f64, photo.height as f64]
    }

    /// The zoom at which a photo is shown pixel by pixel.
    fn exact_zoom(&self, index: usize) -> f64 {
        let (width, height) = self.scene.photo_size(index);
        width.max(height) as f64 / self.size_of(index)[0].max(self.size_of(index)[1])
    }

    /// The next zoom at which one that comes from here stops: where the photo fills the window,
    /// and once more where each of its pixels has one of the window.
    fn stop_after(&self, index: usize, zoom: f64) -> Option<f64> {
        let [w, h] = self.size_of(index);
        let (fit, exact) = (self.camera.fit(w, h), self.exact_zoom(index));
        let exact = (exact > fit * 1.1).then_some(exact);
        let stops = [Some(fit), exact].into_iter().flatten();
        let mut stops = stops.filter(|stop| self.stops.holds_at(*stop));
        stops.find(|stop| zoom < stop * 0.999)
    }

    /// Fingers are followed exactly, until one of the stops of the photo below them.
    fn pinch(&mut self, at: Point, factor: f32, time: f64) {
        self.close_menu();
        let zoom = self.camera.target().zoom;
        let lets = match self.gestures.count() > 1 {
            true => self.stops.lets_fingers(factor, zoom, time),
            false => self.stops.lets(factor, zoom, time),
        };
        if !lets {
            return;
        }
        let photo = self.photo_under(at).filter(|_| factor > 1.0);
        let zoom = self.camera.view.zoom;
        let stop = photo.and_then(|index| Some((index, self.stop_after(index, zoom)?)));
        if let Some(index) = photo {
            self.camera.set_exact(self.exact_zoom(index));
        }
        let Some((index, stop)) = stop.filter(|(_, stop)| zoom * factor as f64 >= stop * 0.999)
        else {
            return self.camera.zoom_now(at, factor);
        };
        self.camera.zoom_now(at, (stop / zoom) as f32);
        let [w, h] = self.size_of(index);
        if stop <= self.camera.fit(w, h) {
            let [x, y] = self.motion.photo(&self.scene, index);
            self.camera.fly_to(x, y, w, h);
        }
        self.stops.reached(stop);
    }

    /// Zooms in on the photo under the mouse or the closest one, and out around the mouse.
    fn wheel(&mut self, mut at: Point, mut factor: f32, time: f64) {
        if self.is_covered() {
            return;
        }
        // It is about what was under it.
        self.close_menu();
        if !self.stops.lets(factor, self.camera.target().zoom, time) {
            return;
        }
        let near = 24.0 * self.scale;
        let same = |from: Point| (from[0] - at[0]).hypot(from[1] - at[1]) < near;
        let closer = factor > 1.0;
        let known = self.zooming_on.filter(|(_, from)| closer && same(*from));
        self.zooming_on = known.or_else(|| {
            // Nobody wants to see what is between photos.
            let place = self.camera.to_canvas(at);
            let nearest = || nearest_photo(&self.scene, &self.motion, place);
            let photo = self.photo_under(at).or_else(nearest);
            Some((photo.filter(|_| closer)?, at))
        });
        if let Some((index, _)) = self.zooming_on {
            let size = self.size_of(index);
            let center = self.motion.photo(&self.scene, index);
            self.camera.set_exact(self.exact_zoom(index));
            if !self.is_single() && self.camera.zoom_on(at, center, size, factor) {
                let fit = self.camera.fit(size[0], size[1]);
                if self.camera.target().zoom >= fit * 0.999 && self.stops.holds_at(fit) {
                    self.stops.reached(fit);
                }
                return;
            }
            let zoom = self.camera.target().zoom;
            let stop = self.stop_after(index, zoom);
            if let Some(stop) = stop.filter(|stop| zoom * factor as f64 >= stop * 0.999) {
                factor = (stop / zoom) as f32;
                self.stops.reached(stop);
            }
            // It fills the window. Beside it, its edge is what is looked at.
            let (middle, zoom) = (
                self.camera.to_window(center[0], center[1]),
                self.camera.view.zoom,
            );
            at = std::array::from_fn(|i| {
                let half = (size[i] * zoom) as f32 * 0.45;
                at[i].clamp(middle[i] - half, middle[i] + half)
            });
        }
        self.camera.zoom_to(at, factor);
    }

    fn over_help(&self, at: Point) -> bool {
        self.help.drawer.is_visible() && self.help.rect(self.size, self.scale).contains(at)
    }

    fn over_arrivals(&self, at: Point) -> bool {
        let visible = self.arrivals.drawer.is_visible();
        visible && self.arrivals.rect(self.size, self.scale).contains(at)
    }

    /// One at a time, because both hardly fit beside each other.
    fn toggle_help(&mut self) {
        self.arrivals.drawer.open = false;
        self.help.drawer.open = !self.help.drawer.open;
        self.panel.drawer.open &= !self.help.drawer.open;
    }

    fn toggle_settings(&mut self) {
        self.arrivals.drawer.open = false;
        self.panel.drawer.open = !self.panel.drawer.open;
        self.help.drawer.open &= !self.panel.drawer.open;
    }

    /// Whether the user wants the bar with all months in this window.
    fn has_timeline(&self, shared: &Shared) -> bool {
        let usual = || timeline::fits(self.size.map(|side| side / self.scale));
        self.is_main() && shared.preferences.timeline.unwrap_or_else(usual)
    }

    fn toggle_timeline(&mut self, shared: &mut Shared) {
        let mut new = shared.preferences.clone();
        new.timeline = Some(!self.has_timeline(shared));
        shared.set_preferences(new);
    }

    /// Goes to the photos of the marked months.
    fn show_marked(&mut self) {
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
    fn open_review(&mut self, shared: &Shared, only: Option<PhotoId>) {
        self.close_panels();
        self.close_menu();
        self.close_picker();
        self.interaction.focus = None;
        self.review = Some(Reviewing::new(only));
        shared.engine.review_duplicates(only);
    }

    /// Asks about the photos that may be the same picture.
    fn open_resolving(&mut self) {
        self.close_panels();
        self.close_menu();
        self.close_picker();
        self.interaction.focus = None;
        self.resolving = Some(Resolving::new(&self.scene));
    }

    fn go_on_with_update(&mut self, shared: &mut Shared) {
        if shared.go_on_with_update() {
            self.actions.push(Action::StartAgain);
        }
    }

    /// Shows what was merged into a group.
    fn open_merges(&mut self, value: u32) {
        self.close_panels();
        self.close_menu();
        self.close_picker();
        self.interaction.focus = None;
        self.merges = Some(Merges::new(&self.scene, value));
    }

    /// Shows everyone who is known, or the faces of one photo.
    fn open_people(&mut self, shared: &Shared, photo: Option<PhotoId>) {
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

    fn people_act(&mut self, shared: &mut Shared, act: people::Act) {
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
            Some(people::Order::Search(text)) => shared.engine.search(&text),
            Some(people::Order::Rename(value)) => self.pick_name(value),
            Some(people::Order::Same(value)) => {
                let title = format!("Who is the same person as {}?", name(value));
                self.pick(Purpose::MergeInto(value), title, String::new());
            }
            Some(people::Order::Merges(value)) => self.open_merges(value),
        }
    }

    fn people_key(&mut self, shared: &mut Shared, key: Key) {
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

    fn merges_act(&mut self, shared: &mut Shared, act: merges::Act) {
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

    fn merges_key(&mut self, shared: &mut Shared, key: Key) {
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

    fn resolve_act(&mut self, shared: &Shared, act: resolve::Act) {
        let Some(own) = &mut self.resolving else {
            return;
        };
        if let Some((photos, same)) = own.act(act) {
            shared.engine.tell_same(photos, Some(same));
        }
        self.interaction.focus = None;
    }

    fn resolve_key(&mut self, shared: &Shared, key: Key) {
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
    fn is_covered(&self) -> bool {
        let map = self.atlas.is_some() || self.sorter.is_some() || self.resolving.is_some();
        let map = map || self.merges.is_some() || self.people.is_some();
        self.review.is_some() || self.editor.is_some() || self.show.is_some() || map
    }

    /// Goes through photos one at a time, beginning with one of them.
    fn open_sorter(&mut self, source: slideshow::Source, first: Option<PhotoId>) {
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

    fn open_usual_sorter(&mut self) {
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

    fn sorter(&mut self) -> Option<&mut Sorter> {
        let sorter = self.sorter.as_mut();
        sorter.filter(|sorter| sorter.is_open())
    }

    /// Without what a phone covers.
    fn inside(&self) -> Rect {
        let [left, top, right, below] = self.insets;
        let [w, h] = self.size;
        Rect::new(left, top, w - left - right, h - top - below)
    }

    fn sort_act(&mut self, shared: &mut Shared, act: sorting::Act) {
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
            }
            sorting::Act::AskGroup(photo) => {
                let title = "Add photo to a group".into();
                self.pick(Purpose::Assign(vec![photo]), title, String::new());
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

    fn sort_key(&mut self, shared: &mut Shared, key: Key) {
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

    fn sort_gesture(&mut self, gesture: Gesture) -> Option<sorting::Act> {
        let (scene, inside, s) = (self.scene.clone(), self.inside(), self.scale);
        let sorter = self.sorter.as_mut()?;
        match gesture {
            Gesture::Pan(dx, dy) => sorter.pan(&scene, inside, s, [dx, dy]),
            Gesture::Zoom(at, factor) => sorter.zoom_by(&scene, inside, s, at, factor),
            Gesture::DoubleTap(at) => sorter.toggle_zoom(&scene, inside, s, Some(at)),
            Gesture::Fling(vx, vy) => return sorter.swipe(&scene, [vx, vy], s),
            Gesture::Touch | Gesture::Tap(_) | Gesture::LongPress(_) => {}
        }
        None
    }

    /// Shows where the photos of the window were taken, beginning with one of them.
    fn open_map(&mut self, shared: &mut Shared, first: Option<PhotoId>) {
        self.close_panels();
        self.close_menu();
        self.close_picker();
        self.interaction.focus = None;
        self.atlas = Some(Atlas::new(first, self.size, self.scale));
        shared.want_world();
    }

    fn open_map_at_photo(&mut self, shared: &mut Shared) {
        let photo = self.subject().map(|index| self.scene.photo_id(index));
        self.open_map(shared, photo);
    }

    pub(crate) fn pins_found(&mut self, pins: Arc<memories_engine::Pins>) {
        if let Some(atlas) = &mut self.atlas {
            atlas.located(pins);
        }
    }

    /// The map, if it is open and nothing is in front of it.
    fn map(&mut self) -> Option<&mut Atlas> {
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

    fn map_act(&mut self, shared: &mut Shared, act: atlas::Act) {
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

    fn map_key(&mut self, shared: &mut Shared, key: Key) {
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

    /// Shows photos one after the other, beginning with one of them.
    fn start_show(&mut self, shared: &Shared, source: slideshow::Source, first: Option<PhotoId>) {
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

    fn start_usual_show(&mut self, shared: &Shared) {
        let source = match self.choosing.len() {
            0 | 1 => slideshow::Source::All,
            _ => slideshow::Source::Some(self.choosing.photos()),
        };
        let first = self.subject().map(|index| self.scene.photo_id(index));
        self.start_show(shared, source, first);
    }

    /// Begins a slideshow of the window as soon as there are photos in it.
    pub fn begin_slides(&mut self) {
        self.show_begins = true;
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
        self.show.as_ref().is_some_and(Show::is_quiet)
    }

    fn show_wish(&mut self, shared: &mut Shared, wish: slideshow::Wish) {
        match wish {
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

    fn end_show(&mut self) {
        if let Some(show) = &mut self.show {
            show.close();
            self.interaction.focus = None;
        }
    }

    fn show_key(&mut self, key: Key) {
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

    /// Of the photo that a slideshow is at, if it is a video.
    fn film_of_show(&self) -> Option<usize> {
        let photo = self.show.as_ref()?.current()?;
        let photos = &self.scene.snapshot.photos;
        let row = photos.position(photo).filter(|row| photos.is_video(*row))?;
        let mut all = self.scene.layout.photos.iter();
        all.position(|placed| placed.row as usize == row)
    }

    fn place_of_slide(&self, photo: PhotoId) -> Option<Place> {
        let photos = &self.scene.snapshot.photos;
        let row = photos.position(photo)?;
        Some(Place {
            photo,
            pixels: (photos.width[row].max(1), photos.height[row].max(1)),
            rect: self.stage(),
            part: None,
        })
    }

    fn is_slide_ready(&self, shared: &Shared, photo: PhotoId) -> bool {
        self.place_of_slide(photo).is_none_or(|place| {
            let (w, h) = (place.pixels.0 as f32, place.pixels.1 as f32);
            let scale = (self.size[0] / w).min(self.size[1] / h);
            let max = shared.preferences.settings.max_thumb;
            shared
                .photos
                .is_sharp(photo, place.pixels, w.max(h) * scale, max)
        })
    }

    fn update_show(&mut self, shared: &Shared, seconds: f64) -> bool {
        if self.show_begins && !self.scene.base.is_empty() {
            self.show_begins = false;
            self.start_show(shared, slideshow::Source::All, None);
        }
        let film = self.film_of_show();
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
        show.update(seconds, here, next, plays);
        let busy = show.is_busy();
        self.show.take_if(|show| show.is_gone());
        busy
    }

    fn open_editor(&mut self, shared: &Shared, index: usize) {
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

    fn end_editing(&mut self, shared: &mut Shared, verdict: Verdict) {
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
    fn editor_key(&mut self, shared: &mut Shared, key: Key) {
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
    pub fn editor(&self) -> Option<&Editor> {
        self.editor.as_ref()
    }

    fn arrivals_wish(&mut self, shared: &mut Shared, wish: arrivals::Wish) {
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
    fn copy_original(&mut self, shared: &mut Shared, index: usize) {
        let many = self.choosing.len() > 1;
        let photos = match many {
            true => self.choosing.photos(),
            false => self.scene.copies_of(index),
        };
        self.copying = Some((self.cursor, many));
        shared.engine.files(self.id, photos);
    }

    /// The same with JPEG files, which are made of what is not one.
    fn copy_as_jpeg(&mut self, shared: &mut Shared, index: usize) {
        let photos = match self.choosing.len() > 1 {
            true => self.choosing.photos(),
            false => vec![self.scene.photo_id(index)],
        };
        self.copying = Some((self.cursor, true));
        self.show_message("Converting to JPEG…".into());
        shared.engine.as_jpeg(self.id, photos);
    }

    /// The changed photo that is open, if one is, so that its original can be looked at.
    fn open_changed(&self) -> Option<usize> {
        let index = self.fills()?;
        let edit = self.scene.snapshot.photos.edit(self.scene.photo_id(index));
        (!edit.is_none()).then_some(index)
    }

    fn open_original(&mut self, shared: &Shared, index: usize) {
        self.open_editor(shared, index);
        let photos = &self.scene.snapshot.photos;
        if let Some(editor) = &mut self.editor {
            let row = self.scene.layout.photos[index].row as usize;
            let (photo, whole) = (editor.photo, photos.whole(row));
            *editor = Editor::original(photo, whole, photos.edit(photo));
        }
    }

    fn copy_edit(&mut self, shared: &mut Shared, index: usize) {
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

    fn paste_edit(&mut self, shared: &mut Shared, index: usize) {
        match shared.copied {
            None => self.show_message("Copy the changes of a photo first".into()),
            Some(edit) => self.change_photos(shared, index, EditChange::Set(edit)),
        }
    }

    fn change_photos(&mut self, shared: &mut Shared, index: usize, change: EditChange) {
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

    fn review_act(&mut self, shared: &mut Shared, act: review::Act) {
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
    fn review_key(&mut self, shared: &mut Shared, key: Key) {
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

    fn close_panels(&mut self) {
        (self.panel.drawer.open, self.help.drawer.open) = (false, false);
        self.arrivals.drawer.open = false;
    }

    fn over_panel(&self, at: Point) -> bool {
        self.panel.drawer.is_visible() && self.panel.rect(self.size, self.scale).contains(at)
    }

    fn gesture(&mut self, shared: &mut Shared, gesture: Gesture, now: f64) {
        if self.sorter().is_some() {
            let asked = self.wants_text();
            if asked && matches!(gesture, Gesture::Tap(_)) {
                self.close_picker();
            } else if let Some(act) = self.sort_gesture(gesture).filter(|_| !asked) {
                self.sort_act(shared, act);
            }
            return;
        }
        if let Some(atlas) = self.map() {
            match gesture {
                Gesture::Touch => atlas.hold(),
                Gesture::Pan(dx, dy) => atlas.pan(dx, dy),
                Gesture::Fling(vx, vy) => atlas.fling(vx, vy),
                Gesture::Zoom(at, factor) => atlas.zoom_now(at, factor),
                Gesture::Tap(at) | Gesture::LongPress(at) => atlas.tap(at),
                Gesture::DoubleTap(at) => atlas.double_tap(at),
            }
            return;
        }
        // Shift and Control choose at any time, as in other programs.
        let held = self.held != [false; 2] && !self.touch && !self.is_single();
        if self.choosing.active || held || self.choosing.line.is_some() {
            match gesture {
                Gesture::Touch if self.drawing_way().is_some() => {
                    self.choosing.line = Some(vec![self.cursor]);
                    self.choosing.painted = 0;
                }
                Gesture::Pan(..) if self.choosing.line.is_some() => return self.draw_on(),
                // Two fingers move the view.
                Gesture::Zoom(..) => self.choosing.line = None,
                Gesture::Fling(..) if self.choosing.line.is_some() => return,
                Gesture::Tap(at)
                    if self.menu.is_none() && !self.panel.is_open() && !self.help.is_open() =>
                {
                    return self.choose_at(at);
                }
                Gesture::DoubleTap(_) => return,
                _ => {}
            }
        }
        if gesture != Gesture::Touch {
            self.first_tap = None;
        }
        self.zooming_on = None;
        match gesture {
            Gesture::Touch => {
                self.camera.settle();
                // One finger tilts a picture in 3D, and two move it like any other.
                let on_it = self.gestures.count() == 1
                    && self.eyes.is_deep()
                    && self.photo_under(self.cursor) == self.eyes.subject.map(|(i, _)| i);
                if on_it {
                    self.eyes.hold();
                } else {
                    self.eyes.release();
                }
            }
            Gesture::Pan(..) | Gesture::Zoom(..) if self.close_menu() => {}
            Gesture::Pan(dx, _) if self.eyes.is_held() => {
                let index = self.eyes.subject.map_or(0, |(index, _)| index);
                let width = self.scene.base[index].width * self.camera.view.zoom as f32;
                // Of the part that can be seen.
                self.eyes.drag(dx / width.min(self.size[0]).max(1.0));
            }
            Gesture::Fling(..) if self.eyes.is_held() => {}
            // Fingers that spread also move their middle. The photo stays where it has just
            // come to rest.
            Gesture::Pan(..) if self.stops.holds(now) => {}
            Gesture::Pan(dx, dy) => self.camera.pan(dx, dy),
            Gesture::Fling(vx, vy) => self.camera.fling(vx, vy),
            Gesture::Zoom(at, factor) => self.pinch(at, factor, now),
            Gesture::Tap(at) => {
                if self.close_arrival() || self.close_picker() || self.close_menu() {
                    // Tapping beside the menu only closes it.
                } else if self.panel.is_open() || self.help.is_open() {
                    self.close_panels();
                } else if self.screen.is_ready() && self.photo_under(at) == self.screen.index() {
                    self.screen.toggle();
                } else if !self.select(at) {
                    // This flies somewhere, so it waits until it is certain that no
                    // second tap follows.
                    self.first_tap = Some((now + DOUBLE_TAP, at));
                }
            }
            Gesture::DoubleTap(at) => {
                if self.is_single() {
                    self.camera.toggle_detail(at);
                } else if let Some(index) = self.photo_under(at) {
                    let max = shared.preferences.settings.max_thumb.px() as f64;
                    // There is nothing sharper to wait for, so it fills the window at once.
                    let absent = self.scene.is_absent(index);
                    if absent || self.focused == Some(index) && self.is_enlarged(index, max) {
                        self.open_photo(Some(index));
                    } else {
                        self.enlarge(index, max);
                    }
                }
            }
            Gesture::LongPress(_) if self.close_arrival() || self.close_picker() => {}
            Gesture::LongPress(at) => self.open_menu(at),
        }
    }

    /// A window for one photo, which can be moved and enlarged freely.
    fn is_single(&self) -> bool {
        !self.is_main() && self.scene.base.len() == 1
    }

    /// The photo that keys act on.
    fn subject(&self) -> Option<usize> {
        self.focused.or(self.selected)
    }

    /// The photo at a place in the window, if it is large enough to aim at.
    fn photo_under(&self, at: Point) -> Option<usize> {
        if self.camera.view.zoom * 0.83 < 4.0 * self.scale as f64 {
            return None;
        }
        photo_at(&self.scene, &self.motion, self.camera.to_canvas(at))
    }

    /// Tells behind photos whose files are missing that they are. The photos themselves let it
    /// through, see [`crate::photos::absent`]. It is like written on the photo: it moves, grows
    /// and turns with it.
    fn draw_absent(&mut self, shared: &mut Shared) {
        /// Letters are this part of the photo's width, or of its height if that is small.
        const LETTERS: [f32; 2] = [1.0 / 15.0, 1.0 / 6.0];
        /// Lines are broken in this size, so that they stay the same in every other one.
        const BROKEN_AT: f32 = 32.0;
        let zoom = self.camera.view.zoom as f32;
        if zoom < 60.0 || !self.scene.snapshot.folders.iter().any(|f| f.offline) {
            return;
        }
        let theme = shared.theme();
        let max = shared.preferences.settings.max_thumb;
        let ranges = visible_leaves(&self.scene, &self.motion, &self.camera, self.size, 0.0);
        for index in ranges.into_iter().flatten().map(|i| i as usize) {
            if !self.scene.is_absent(index) {
                continue;
            }
            let PhotoQuad {
                center,
                size,
                angle,
                ..
            } = self.whole_photo(index);
            let opened = match self.focused == Some(index) || self.is_single() {
                true => self.opened,
                false => 0.0,
            };
            let pixels = self.scene.photo_size(index);
            let strength = absent(size, pixels, max, self.size) * (1.0 - opened);
            if strength < 0.02 {
                continue;
            }
            self.shapes.effect(Effect {
                origin: center,
                turn: angle,
                ..Effect::NONE
            });
            // The same on any background. The photo covers its edge.
            let short = size[0].min(size[1]);
            let [w, h] = size.map(|side| side - 0.01 * short);
            let back = Rect::new(center[0] - w / 2.0, center[1] - h / 2.0, w, h);
            let color = alpha(theme.surface, strength);
            self.shapes.rounded(back, short * 0.02, color);
            let what = match self.scene.is_video(index) {
                true => "The original video is missing",
                false => "The original image is missing",
            };
            let height = (size[0] * LETTERS[0]).min(size[1] * LETTERS[1]);
            let room = size[0] * 0.86 / height * BROKEN_AT;
            let lines = shared.text.wrapped(what, BROKEN_AT, room, 3);
            // Letters are made in few sizes, and the rest is scaled, or they would jump
            // while the photo grows.
            let made = [16.0, 24.0, 36.0, 54.0, 80.0];
            let made = made
                .into_iter()
                .find(|made| *made >= height)
                .unwrap_or(80.0);
            self.shapes.effect(Effect {
                origin: center,
                scale: height / made,
                opacity: 1.0,
                turn: angle,
            });
            let step = made * 1.3;
            let mut y = center[1] - step * (lines.len() - 1) as f32 / 2.0;
            for line in lines {
                let width = shared.text.width(&line, made);
                let at = [center[0] - width / 2.0, y];
                let (ink, style) = (alpha(theme.ink, strength), Style::Regular);
                let shapes = &mut self.shapes;
                shared
                    .text
                    .draw_styled(shapes, &line, at, made, ink, style, true);
                y += step;
            }
        }
        self.shapes.effect(Effect::NONE);
    }

    /// Selects a photo and shows it as large as its largest thumbnail.
    fn enlarge(&mut self, index: usize, pixels: f64) {
        self.motion.shake(index, OPENED);
        self.focused = Some(index);
        self.selected = Some(index);
        let photo = &self.scene.base[index];
        let size = [photo.width as f64, photo.height as f64];
        let [x, y] = self.motion.photo(&self.scene, index);
        self.camera.fly_to_size(x, y, size, pixels);
        self.opened_zoom = self.camera.target().zoom;
    }

    /// Whether a photo is as large as [`Viewer::enlarge`] makes it, but does not fill the
    /// window yet.
    fn is_enlarged(&self, index: usize, pixels: f64) -> bool {
        let photo = &self.scene.base[index];
        let [width, height] = [photo.width as f64, photo.height as f64];
        let mut whole = self.camera.clone();
        whole.fly_to(0.0, 0.0, width, height);
        let zoom = self.camera.target().zoom;
        let size = zoom * width.max(height);
        size >= pixels * 0.9 && zoom < whole.target().zoom * 0.99
    }

    /// Selects a photo without moving anything. Returns false where a tap does
    /// something else, which has to wait because a second one may follow.
    fn select(&mut self, at: Point) -> bool {
        let photo = self.photo_under(at);
        if self.is_single() || photo.is_none() || photo == self.focused {
            return false;
        }
        self.focused = None;
        self.selected = photo;
        if let Some(index) = photo {
            self.motion.shake(index, CLICKED);
        }
        true
    }

    /// Goes back out from an open photo, or to the group that was tapped.
    fn tap(&mut self, at: Point) {
        // There is nowhere else to go.
        if self.is_single() {
            return;
        }
        if self.focused.is_some() && self.photo_under(at) == self.focused {
            return self.go_out();
        }
        (self.focused, self.selected) = (None, None);
        // The innermost group that is not already as large as the window.
        let mut group = group_at(&self.scene, &self.motion, self.camera.to_canvas(at));
        while let Some(index) = group {
            let parent = self.scene.layout.groups[index as usize].parent;
            let radius = self.scene.layout.groups[index as usize].radius;
            let visible = radius * self.camera.view.zoom > 24.0 * self.scale as f64;
            // Too small to aim at: take the group around it.
            if visible || self.scene.layout.groups.get(parent as usize).is_none() {
                break;
            }
            group = Some(parent);
        }
        if let Some(index) = group {
            self.show_group(index);
        }
    }

    /// For the photo and the innermost group at a place in the window.
    fn offers(&self) -> [bool; 3] {
        [self.windows, self.has_copied, self.of_burst]
    }

    fn open_menu(&mut self, at: Point) {
        self.camera.settle();
        let canvas = self.camera.to_canvas(at);
        let photo = photo_at(&self.scene, &self.motion, canvas);
        // All chosen photos together, unless this is about another one.
        let known = photo.is_none_or(|i| self.choosing.contains(self.scene.photo_id(i)));
        if let Some(index) = self.first_chosen().filter(|_| known) {
            return self.open_menu_for_chosen(at, photo.unwrap_or(index));
        }
        // A group of everything would only repeat this window.
        let group = group_at(&self.scene, &self.motion, canvas).filter(|index| *index > 0);
        self.menu = Menu::new(at, &self.scene, photo, group, 0, self.offers());
        self.interaction.focus = None;
    }

    fn open_menu_for_chosen(&mut self, at: Point, index: usize) {
        let many = self.choosing.len();
        self.menu = Menu::new(at, &self.scene, Some(index), None, many, self.offers());
        self.interaction.focus = None;
    }

    fn count_search(&mut self, shared: &Shared, text: &str) {
        shared.engine.searched(text);
        // Those that are known are old now. The new ones are asked for after it.
        self.examples = Default::default();
        self.wants_examples = true;
    }

    /// For tests: whether a control or a panel is at this place, so that a click does not
    /// reach the photos.
    #[doc(hidden)]
    pub fn is_over_interface(&self, at: Point) -> bool {
        self.interaction.covers(at)
    }

    /// Returns whether a menu was open.
    fn close_menu(&mut self) -> bool {
        let open = self.menu.as_mut().filter(|menu| menu.is_open());
        let found = open.is_some();
        if let Some(menu) = open {
            menu.close();
        }
        found
    }

    /// Letters go to [`Input::Text`] now instead of being shortcuts.
    pub fn wants_text(&self) -> bool {
        self.picker.as_ref().is_some_and(Picker::is_open)
    }

    /// The user is asked something, and nothing else can be reached.
    pub fn has_question(&self) -> bool {
        self.dialog.as_ref().is_some_and(Dialog::is_open)
    }

    fn close_arrival(&mut self) -> bool {
        let open = self.arrival.as_mut().filter(|arrival| arrival.is_open());
        let found = open.is_some();
        if let Some(arrival) = open {
            arrival.close();
        }
        found
    }

    fn close_picker(&mut self) -> bool {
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

    /// Shows what the text finds, while it is typed.
    fn search_as_typed(&mut self, shared: &Shared) {
        let picker = self.picker.as_ref().filter(|picker| picker.is_search());
        if let Some(picker) = picker.filter(|picker| picker.is_open()) {
            shared.engine.search(&picker.text);
        }
    }

    fn open_search(&mut self) {
        self.open_search_with(self.scene.search.clone());
    }

    fn open_search_with(&mut self, text: String) {
        self.close_panels();
        self.close_menu();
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
    fn acted_on(&self, index: usize) -> Vec<PhotoId> {
        let photo = self.scene.photo_id(index);
        if self.choosing.contains(photo) {
            self.choosing.photos()
        } else {
            vec![photo]
        }
    }

    /// Any of the chosen photos, by its place in the scene.
    fn first_chosen(&self) -> Option<usize> {
        self.choosing.places().first().copied()
    }

    /// The photo that keys act on, or one that stands for all that are chosen.
    fn acted(&self) -> Option<usize> {
        self.subject().or_else(|| self.first_chosen())
    }

    /// How dragging chooses photos now, if it does.
    fn drawing_way(&self) -> Option<Way> {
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
    fn draw_on(&mut self) {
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
    fn begin_choosing(&mut self) -> bool {
        let [shift, control] = self.held;
        let minus = self.choosing.minus || control && !self.touch;
        if !(minus || shift || self.touch) {
            self.choosing.clear();
        }
        minus
    }

    /// Photos were drawn around, or a rectangle over them.
    fn choose_drawn(&mut self, line: &[Point]) {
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
    fn paint(&mut self) {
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

    /// A tap or click while photos are chosen: takes one, or takes it away again. With shift,
    /// all from the last one to this one.
    fn choose_at(&mut self, at: Point) {
        let held = self.held.map(|held| held && !self.touch);
        let minus = self.choosing.minus;
        if self.choosing.active && self.choosing.way == Way::Groups && held == [false; 2] {
            let group = group_at(&self.scene, &self.motion, self.camera.to_canvas(at));
            // Around everything is no group of its own.
            let Some(group) = group else { return };
            let photos = self.scene.photos_in(group);
            let all = photos.iter().all(|photo| self.choosing.contains(*photo));
            match minus || all {
                true => self.choosing.remove(photos.into_iter(), &self.scene),
                false => self.choosing.add(photos.into_iter(), &self.scene),
            }
            return;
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

    fn choose_all(&mut self) {
        let all = (0..self.scene.base.len()).map(|index| self.scene.photo_id(index));
        self.choosing.add(all, &self.scene);
    }

    /// The photos whose middle is at places in the window that `inside` accepts.
    fn photos_where(&self, inside: impl Fn(Point) -> bool) -> Vec<PhotoId> {
        // Smaller ones do not visibly leave their places.
        let exact = self.camera.view.zoom * 0.83 > 12.0 * self.scale as f64;
        let ranges = visible_leaves(&self.scene, &self.motion, &self.camera, self.size, 0.0);
        let all = ranges.into_iter().flatten().map(|i| i as usize);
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
    fn picker_key(&mut self, shared: &mut Shared, key: Key) -> bool {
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

    fn answer(&mut self, shared: &mut Shared, mut answer: Answer) {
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
            let chosen = self.picker.as_mut();
            let chosen = chosen.filter(|picker| picker.is_offered(&text));
            if chosen.is_some_and(|picker| picker.count(&text)) {
                self.count_search(shared, &text);
            }
            if let Some(picker) = &mut self.picker {
                picker.set_text(text, &self.scene.snapshot.fields);
            }
            return self.search_as_typed(shared);
        }
        if let Answer::AddKeyword(..) | Answer::RemoveKeyword(..) = answer {
            // Stays open for more of them, and shows what there is.
            if let Some(picker) = &mut self.picker {
                picker.clear(&self.scene.snapshot.fields);
            }
        } else {
            self.close_picker();
        }
        self.close_dialog();
        match answer {
            Answer::Found => {
                let picker = self.picker.as_mut();
                let text = picker.and_then(|picker| {
                    let text = picker.completed()?.to_owned();
                    picker.count(&text).then_some(text)
                });
                if let Some(text) = text {
                    self.count_search(shared, &text);
                }
            }
            Answer::Search(_) => {}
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
            Answer::Assign {
                photos,
                field,
                value,
            } => {
                if let Some(sorter) = &mut self.sorter {
                    sorter.grouped(&self.scene, &value);
                }
                self.do_to_all(shared, photos, Deed::Assign(field, value));
            }
            Answer::CorrectClock(photo, taken, only_day) => {
                shared.engine.correct_clock(photo, taken, only_day);
            }
            Answer::Nest(value, outer) => shared.engine.nest(value, outer.as_deref()),
            Answer::Tell(photos, telling) => shared.engine.tell(photos, telling),
            Answer::WriteTimes(photos) => shared.engine.write_times(photos),
            Answer::RestoreTimes => shared.engine.restore_times(),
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
                    None => shared.engine.rename_value(value, &name, merge),
                }
            }
        }
    }

    /// Goes ahead at once if the user does not want to be asked.
    fn ask(&mut self, shared: &mut Shared, ask: Ask) {
        if ask.prompt.is_some_and(|prompt| !shared.asks(prompt)) {
            return self.answer(shared, ask.usual());
        }
        self.open_dialog(ask);
    }

    /// Also for questions that cannot be switched off.
    fn open_dialog(&mut self, ask: Ask) {
        self.close_picker();
        self.interaction.focus = None;
        self.dialog = Some(Dialog::new(ask));
    }

    fn close_dialog(&mut self) -> bool {
        let open = self.dialog.as_mut().filter(|dialog| dialog.is_open());
        let found = open.is_some();
        if let Some(dialog) = open {
            dialog.close();
        }
        found
    }

    /// Keys while there is a question. Nothing behind it can be reached.
    fn dialog_key(&mut self, shared: &mut Shared, key: Key) {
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
    fn ask_about_faces(&mut self, shared: &Shared) {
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

    fn ask_to_erase(&mut self, what: EraseFaces) {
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
        self.panel.drawer.open = false;
        let ask = Ask::new("Restore a backup?", "Cancel")
            .text(format!("Go back to the backup {when}?"))
            .text(
                "Groups, stars and settings will be as they were then. The state of now is \
                 kept as a backup",
            )
            .button("Go back", Answer::Restore(backup));
        self.open_dialog(ask);
    }

    fn ask_to_forget(&mut self, folder: FolderId) {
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
    fn do_to_all(&mut self, shared: &mut Shared, photos: Vec<PhotoId>, deed: Deed) {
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
            Deed::Unassign(value) => {
                let name = known.value(*value).map_or("", |value| value.name.as_str());
                format!("Take {name} from {count} photos")
            }
            Deed::Clear(field) => {
                let name = known.field(*field).map_or("", |field| field.name.as_str());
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
    fn taken(&self, field: u32, name: &str) -> Option<String> {
        let known = self.scene.snapshot.fields.with_name(field, name);
        known.map(|value| value.name.clone())
    }

    fn pick(&mut self, purpose: Purpose, title: String, text: String) {
        let known = &self.scene.snapshot.fields;
        self.picker = Some(Picker::new(purpose, title, text, known, self.touch));
        self.interaction.focus = None;
    }

    /// "photo", or how many of them.
    fn named(photos: &[PhotoId]) -> String {
        match photos.len() {
            1 => "this photo".into(),
            count => format!("{count} photos"),
        }
    }

    fn pick_note(&mut self, index: usize) {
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

    fn pick_status(&mut self, index: usize) {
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
    fn ask_to_write(&mut self, shared: &mut Shared, index: usize) {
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

    /// Asks by how much the time of the chosen photos was wrong.
    fn pick_shift(&mut self, index: usize) {
        let photos = self.acted_on(index);
        let pointed = self.scene.photo_id(index);
        self.ask_shift(photos, Some(pointed));
    }

    /// The right time of `pointed` says by how much all of `photos` are moved.
    fn ask_shift(&mut self, photos: Vec<PhotoId>, pointed: Option<PhotoId>) {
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

    fn pick_device_name(&mut self, index: usize) {
        let photos = self.acted_on(index);
        let known = &self.scene.snapshot.fields;
        let named = |field: &&memories_engine::Field| field.name == fields::DEVICE_NAME;
        let field = known.fields.iter().find(named).map_or(0, |field| field.id);
        let given = known.values_of(field).into_iter().any(|value| {
            let has = |photo: &PhotoId| value.photos.binary_search(photo).is_ok();
            photos.iter().any(has)
        });
        let title = format!("Which device took {}?", Self::named(&photos));
        self.pick(
            Purpose::DeviceName(photos, field, given),
            title,
            String::new(),
        );
    }

    fn pick_lens(&mut self, index: usize) {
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

    fn pick_for_photo(&mut self, index: usize) {
        let photos = self.acted_on(index);
        let title = match photos.len() {
            1 => "Add photo to a group".into(),
            count => format!("Add {count} photos to a group"),
        };
        self.pick(Purpose::Assign(photos), title, String::new());
    }

    /// Asks for a new name for the group under the mouse, or for that of the selected
    /// photo. Years, places and so on have the names that they have.
    fn rename_group(&mut self) {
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

    fn pick_name(&mut self, value: u32) {
        let known = self.scene.snapshot.fields.value(value);
        let name = known.map(|v| v.name.clone()).unwrap_or_default();
        self.pick(Purpose::Rename(value), format!("Rename {name}"), name);
    }

    /// Asks when a photo was really taken.
    fn pick_time(&mut self, index: usize) {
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

    fn pick_keywords(&mut self, index: usize) {
        let (files, title) = match self.acted_on(index) {
            photos if photos.len() > 1 => {
                let title = format!("Keywords of {} photos", photos.len());
                (photos, title)
            }
            _ => (self.scene.copies_of(index), "Keywords of this photo".into()),
        };
        let target = Target::Photo(files);
        self.pick(Purpose::Keywords(target), title, String::new());
    }

    /// Picks or rejects photos. `None` takes both away.
    fn set_flag(&mut self, shared: &mut Shared, index: usize, flag: Option<bool>) {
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
    fn set_stars(&mut self, shared: &mut Shared, index: usize, stars: u8) {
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
    fn export(&mut self, shared: &mut Shared, photos: Vec<PhotoId>, format: ExportFormat) {
        match shared.preferences.export.folder.clone() {
            Some(folder) => shared.engine.export(photos, format, folder),
            None => {
                let what = Some((photos, format));
                self.actions.push(Action::PickExportFolder(what));
            }
        }
    }

    fn set_color(&mut self, shared: &mut Shared, index: usize, color: Option<u8>) {
        let photos = self.acted_on(index);
        let colors = self.scene.snapshot.fields.values_of(fields::COLOR);
        let deed = match color.and_then(|n| colors.get(n as usize)) {
            None => Deed::Clear(fields::COLOR),
            Some(value) => Deed::Assign("Color".into(), value.name.clone()),
        };
        self.do_to_all(shared, photos, deed);
    }

    fn choose(&mut self, shared: &mut Shared, choice: Choice) {
        let window = matches!(choice, Choice::PhotoWindow(_) | Choice::GroupWindow(_));
        match choice {
            Choice::AssignPhoto(index) => self.pick_for_photo(index),
            Choice::AssignGroup(index) => {
                let photos = self.scene.photos_in(index);
                let name = &self.scene.labels[index as usize];
                let title = format!("Add {} photos of {name} to a group", photos.len());
                self.pick(Purpose::Assign(photos), title, String::new());
            }
            Choice::Unassign(index, value) => {
                let photos = vec![self.scene.photo_id(index)];
                shared.engine.unassign(photos, value);
            }
            Choice::ColorGroup(value, color) => shared.engine.color_group(value, color),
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
            Choice::TagPhoto(index) => self.pick_keywords(index),
            Choice::FindOriginal(index) => {
                self.show_message("Looking for the original…".into());
                shared.engine.find_original(self.scene.photo_id(index));
            }
            Choice::Note(index) => self.pick_note(index),
            Choice::Status(index) => self.pick_status(index),
            Choice::DeviceName(index) => self.pick_device_name(index),
            Choice::CorrectTime(index) => self.pick_shift(index),
            Choice::WriteTime(index) => self.ask_to_write(shared, index),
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
            Choice::Lens(index) => self.pick_lens(index),
            Choice::TagGroup(index) => {
                let title = format!("Keywords of {}", self.scene.labels[index as usize]);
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
            Choice::BurstTop(index) => {
                let photo = self.scene.photo_id(index);
                // Only one of them can be.
                let marks = &self.scene.marks;
                let picked = |id: &PhotoId| marks.get(id).is_some_and(|m| m.picked == Some(true));
                let shown = (0..self.scene.layout.photos.len()).map(|i| self.scene.photo_id(i));
                let others: Vec<PhotoId> = shown.filter(|id| *id != photo && picked(id)).collect();
                if let Some(field) = self.scene.snapshot.fields.flags() {
                    if !others.is_empty() {
                        shared.engine.clear(others, field);
                    }
                }
                let (field, value) = (fields::FLAG, fields::PICKED);
                shared.engine.assign(vec![photo], field, value);
                self.show_message("It stands for the burst now".into());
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
                // What is grouped inside stays grouped.
                let inner = self.scene.criteria.iter().skip(group.depth as usize);
                let view = View {
                    title: self.scene.labels[index as usize].clone(),
                    photos,
                    value,
                    criteria: inner.copied().collect(),
                };
                self.open_view(shared, view, window);
            }
        }
    }

    fn open_view(&mut self, shared: &mut Shared, view: View, window: bool) {
        let id = shared.new_view();
        let title = view.title.clone();
        self.actions.push(if window {
            Action::OpenWindow(id, title)
        } else {
            Action::OpenTab(id, title)
        });
        shared.open_view(id, view);
    }

    fn show_group(&mut self, index: u32) {
        let group = &self.scene.layout.groups[index as usize];
        let ([x, y], size) = (self.motion.group(index as usize), group.radius * 2.1);
        self.camera.fly_to(x, y, size, size);
    }

    fn open_photo(&mut self, index: Option<usize>) {
        self.focused = index;
        self.selected = index;
        if let Some(photo) = index.and_then(|i| self.scene.base.get(i)) {
            let [x, y] = self.motion.photo(&self.scene, index.unwrap_or(0));
            self.camera
                .fly_to(x, y, photo.width as f64, photo.height as f64);
            self.opened_zoom = self.camera.target().zoom;
        }
    }

    /// One level up: from a photo to its group, from a group to its parent.
    fn go_out(&mut self) {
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
    fn shows_all(&self) -> bool {
        let target = self.camera.target();
        let window = self.size[0].min(self.size[1]) as f64 / target.zoom;
        self.scene.base.len() <= 1 || self.camera.extent * 2.0 <= window * 1.05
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

    fn key(&mut self, shared: &mut Shared, key: Key) {
        let center = [self.size[0] / 2.0, self.size[1] / 2.0];
        let step = 0.25 * self.size[0].min(self.size[1]);
        match key {
            Key::Tab(_) | Key::Enter | Key::Fullscreen => {}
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
            Key::Select if self.choosing.active => self.choosing.stop(),
            Key::Select => self.choosing.active = !self.is_single(),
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
            Key::Digit(1..) | Key::Backspace | Key::EraseWord => {}
            Key::NextTab(_) | Key::CloseTab => {}
            Key::Home | Key::Digit(0) => {
                (self.focused, self.selected) = (None, None);
                self.camera.show_all();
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
                shared.engine.search("");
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
            Key::AddFolder => self.actions.push(Action::PickFolder(None)),
            Key::Import => self.actions.push(Action::PickImport),
            Key::People if shared.preferences.people => self.open_people(shared, None),
            Key::People => {}
            Key::Rescan => shared.rescan(),
            Key::FindDuplicates => shared.engine.find_duplicates(),
            // Only in the review, see `review_key`.
            Key::Remove => {}
            Key::Search => {}
        }
    }

    /// Draws one frame. `now` is in seconds and never decreases. Returns when
    /// the next one is needed without new input or events.
    pub fn frame(&mut self, shared: &mut Shared, target: &wgpu::TextureView, now: f64) -> Next {
        let _scope = scope("frame");
        let started = shared.overlay.frame_started();
        let logged = log_enabled!(Level::Debug).then(Instant::now);
        self.receive(shared);
        let moving_things = scope("frame: move");
        // Everything moves by the time that has passed, so its speed does not
        // depend on the frame rate. After a pause that time says nothing, and
        // the limit is for when the whole computer was stuck.
        let longest = if self.paused {
            FIRST_STEP
        } else {
            LONGEST_STEP
        };
        let seconds = (now - self.now).clamp(0.0, longest);
        self.now = now;
        self.has_copied = shared.copied.is_some();
        if let Some(gesture) = self.gestures.tick(now) {
            self.gesture(shared, gesture, now);
        }
        // Not while the pointer is down, as that may be the second tap.
        let certain = |(until, _): &mut (f64, Point)| now > *until;
        if !self.gestures.is_active() {
            if let Some((_, at)) = self.first_tap.take_if(certain) {
                self.tap(at);
            }
        }
        self.camera.frame = self.is_single().then(|| Frame {
            center: self.motion.photo(&self.scene, 0),
            size: [self.scene.base[0].width, self.scene.base[0].height].map(f64::from),
            pixels: self.scene.photo_size(0).0 as f64,
        });
        let mut busy = self.camera.update(seconds);
        busy |= self.arriving.is_some();
        let moving = busy;
        self.library.open = self.is_main()
            && self.placed
            && !self.setup
            && !self.scene.base.is_empty()
            && self.camera.sees_all();
        busy |= self.library.update(seconds);
        // Not in front of a photo that fills the window.
        self.timeline.open = self.has_timeline(shared)
            && self.placed
            && !self.setup
            && self.focused.is_none()
            && shared.absence.is_none()
            && !self.scene.timeline.counts.is_empty();
        if !self.has_timeline(shared) {
            // Nothing would tell why the others are faint.
            self.timeline.clear();
        }
        busy |= self.timeline.update(seconds);
        busy |= self.camera.is_pinching();
        let desktop = !cfg!(any(target_os = "android", target_os = "ios"));
        if self.is_main() && self.panel.is_open() && desktop {
            shared.look_outside();
        }
        busy |= self.panel.drawer.update(seconds);
        busy |= self.help.drawer.update(seconds);
        busy |= self.arrivals.drawer.update(seconds);
        if let Some(menu) = &mut self.menu {
            busy |= menu.update(seconds);
        }
        self.menu.take_if(|menu| menu.is_gone());
        if let Some(picker) = &mut self.picker {
            busy |= picker.update(seconds);
        }
        if let Some(dialog) = &mut self.dialog {
            busy |= dialog.update(seconds);
        }
        self.dialog.take_if(|dialog| dialog.is_gone());
        if std::mem::take(&mut self.wants_examples) {
            shared.engine.suggest_searches();
        }
        if let Some(review) = &mut self.review {
            busy |= review.update(seconds);
        }
        self.review.take_if(|review| review.is_gone());
        if let Some(own) = &mut self.resolving {
            busy |= own.update(seconds);
            if let Some(photos) = own.wish() {
                shared.engine.compare(photos);
            }
        }
        self.resolving.take_if(|own| own.is_gone());
        if let Some(own) = &mut self.merges {
            busy |= own.update(seconds);
        }
        self.merges.take_if(|own| own.is_gone());
        if let Some(own) = &mut self.people {
            busy |= own.update(seconds);
        }
        self.people.take_if(|own| own.is_gone());
        if let Some(editor) = &mut self.editor {
            // The photo behind it looks the same once it has arrived.
            let photo = editor.photo;
            let same = self.scene.snapshot.photos.edit(photo) == editor.edit;
            let ready =
                same && (shared.photos.is_here(photo) || !self.loading.contains_key(&photo));
            busy |= editor.update(seconds, ready);
        }
        self.editor.take_if(|editor| editor.is_gone());
        let finding = self.picker.as_ref().filter(|picker| picker.is_search());
        self.finder.drawer.open = finding.is_some_and(Picker::is_open);
        busy |= self.finder.drawer.update(seconds);
        // The search stays until what it is in has slid away.
        let sliding = self.finder.drawer.is_visible();
        self.picker
            .take_if(|picker| picker.is_gone() && !(picker.is_search() && sliding));
        if let Some(arrival) = &mut self.arrival {
            busy |= arrival.update(seconds);
        }
        self.arrival.take_if(|arrival| arrival.is_gone());
        let open = self.focused.filter(|index| self.scene.is_absent(*index));
        let goal = (open.is_some() || self.is_single()) as u32 as f32;
        let step = (seconds / 0.25) as f32;
        self.opened += (goal - self.opened).clamp(-step, step);
        busy |= self.opened != goal;
        let goal = self.choosing.active as u32 as f32;
        let step = (seconds / 0.18) as f32;
        self.ways_shown += (goal - self.ways_shown).clamp(-step, step);
        busy |= self.ways_shown != goal;
        self.paint();
        let goal = self.hovering as u32 as f32;
        let step = (seconds / 0.15) as f32;
        self.hover_shown += (goal - self.hover_shown).clamp(-step, step);
        busy |= self.hover_shown != goal;
        busy |= self.gestures.is_waiting() || self.first_tap.is_some();
        let goal = self.tabs.open as u32 as f32;
        let step = (seconds / 0.2) as f32;
        self.tabs.shown += (goal - self.tabs.shown).clamp(-step, step);
        busy |= self.tabs.shown != goal;
        // The cursor of the picker blinks.
        // The next photo of a slideshow comes by time.
        let waiting = self.picker.is_some() || self.show.is_some();
        // Zoomed out by hand: it is one of many again, and only selected.
        if !self.is_single() && self.camera.target().zoom < self.opened_zoom / 3.0 {
            self.focused = None;
        }
        // Nothing moves away from a finger. It goes on during a zoom, because it would be seen
        // to stop and to start again.
        let held = self.scene.base.is_empty() || self.gestures.is_active();
        // Also one that is zoomed in on, or it would leave the mouse.
        let steady = self.focused.or(self.zooming_on.map(|(index, _)| index));
        let steady = steady.filter(|index| *index < self.scene.base.len());
        let steady = steady.or_else(|| self.looked_at());
        let open_at = steady.map(|i| self.motion.photo(&self.scene, i));
        self.motion.calm = !shared.preferences.moves();
        self.motion.breathing = shared.preferences.breathes();
        let drifting =
            self.motion
                .update(&self.scene, &self.camera, self.scale, seconds, held, steady);
        if let (Some(index), Some([x, y])) = (steady, open_at) {
            // An open photo stays in its place, and the others drift past it.
            let [new_x, new_y] = self.motion.photo(&self.scene, index);
            if [new_x, new_y] != [x, y] {
                self.camera.go_along([new_x - x, new_y - y]);
            }
        }
        let at = self.interaction.hover.filter(|at| {
            !self.gestures.is_active() && !self.interaction.covers(*at) && !self.is_single()
        });
        // Smaller ones could not be told apart.
        let aimed = self.camera.view.zoom * 0.83 >= 10.0 * self.scale as f64;
        let under = at.filter(|_| aimed && self.menu.is_none());
        let under = under.and_then(|at| self.photo_under(at));
        // During a flight no other one is reached.
        let hovered = under.filter(|_| !moving || under == self.motion.hovered());
        let moved = self.interaction.hover != self.hovered_at;
        self.hovered_at = self.interaction.hover;
        self.motion.hover(hovered, moved);
        let large = |index: usize| {
            let base = &self.scene.base[index];
            let side = base.width.max(base.height) * self.camera.view.zoom as f32;
            (index, side / self.camera.shortest_side() as f32)
        };
        let aimed = hovered.filter(|_| self.focused.is_none()).map(large);
        busy |= self.pointing.update(aimed, moved || moving, seconds);
        if self.focused.is_some() {
            self.pointing.opened();
        }
        busy |= self.motion.update_shakes(seconds);
        if shared.preferences.moves() {
            self.clock += seconds;
        }
        busy |= self.interaction.animate(seconds);
        let drifting = drifting || self.interaction.is_shaking();
        let (changing, swaying) = self.update_eyes(shared, seconds, now);
        busy |= changing;
        let drifting = drifting || swaying;
        busy |= self.update_show(shared, seconds);
        if let Some(sorter) = &mut self.sorter {
            busy |= sorter.update(seconds, shared.preferences.moves());
        }
        self.sorter.take_if(|sorter| sorter.is_gone());
        if let Some(atlas) = &mut self.atlas {
            if atlas.wants(&self.scene) {
                shared.engine.pins(self.id, self.scene.clone());
            }
            busy |= atlas.update(seconds, shared.preferences.moves());
            atlas.arrange();
        }
        self.atlas.take_if(|atlas| atlas.is_gone());
        busy |= self.update_screen(shared, seconds, now, moving);
        if self.is_main() {
            shared.notices.update(seconds, &self.interaction);
            let sight = self.sight_of_workers();
            let mouse = self.interaction.hover;
            let turning = shared.preferences.moves();
            let workers = &mut shared.notices.workers;
            workers.update(seconds, sight, mouse, turning);
        }

        drop(moving_things);
        let step = scope("frame: labels");
        shared.text.begin_frame();
        self.shapes.clear();
        self.corners.clear();
        self.draw_groups(shared);
        self.draw_absent(shared);
        let shapes_below = self.shapes.list.len() as u32;
        self.draw_troubles(shared);
        self.draw_copies(shared);
        self.draw_written();
        self.draw_marks(shared);
        self.draw_kinds(shared);
        self.draw_selection(shared);
        self.draw_labels(shared);
        drop(step);
        let step = scope("frame: controls");
        self.draw_controls(shared);
        drop(step);
        let mut waiting = waiting;
        if self.is_main() {
            // Only known after drawing, which sets their size.
            busy |= shared.notices.is_moving() || shared.notices.workers.is_moving();
            waiting |= shared.notices.is_waiting();
            waiting |= shared
                .notices
                .workers
                .is_waiting(shared.preferences.moves());
        }
        let pages = shared.text.take_changes();
        shared.renderer.upload_glyphs(&shared.gpu, pages);

        let movement = self.movement(seconds, now);
        busy |= now < self.dragged_until;
        let goal = self.camera.goal();
        let months = self.timeline.globals(&self.scene.timeline);
        let look = Look {
            camera: &self.camera,
            motion: &self.motion,
            size: self.size,
            cursor: self.cursor,
            max: shared.preferences.settings.max_thumb,
            whole: self.is_single(),
            goal: &goal,
            movement,
            hovered: self.pointing.guess(),
            asked: &self.loading,
            focused: self.focused,
            selected: self.selected,
            opened: self.opened,
            hidden: self
                .eyes
                .subject
                .filter(|_| self.eyes.covers())
                .map(|(i, _)| i),
            months,
            importing: shared.progress.files_left + shared.progress.thumbs_left > 0,
            now,
        };
        let there = |review: &&Reviewing| review.covers() && shared.absence.is_none();
        let review = self.review.as_ref().filter(there);
        let mut plan = match review {
            Some(own) => {
                let max = shared.preferences.settings.max_thumb;
                let places = &own.places;
                let mut plan = shared.photos.plan_at(&shared.gpu, places, max, now);
                plan.quads
                    .iter_mut()
                    .for_each(|quad| quad.alpha *= own.pictures());
                plan
            }
            None => shared.photos.plan(&shared.gpu, &self.scene, &look),
        };
        let there = |own: &&Resolving| own.covers() && shared.absence.is_none();
        let resolving = self.resolving.as_ref().filter(there);
        if let Some(own) = resolving {
            let max = shared.preferences.settings.max_thumb;
            plan = shared.photos.plan_at(&shared.gpu, &own.places, max, now);
            let shown = own.pictures();
            plan.quads.iter_mut().for_each(|quad| quad.alpha *= shown);
        }
        let there = |own: &&Merges| own.covers() && shared.absence.is_none();
        let merges = self.merges.as_ref().filter(there);
        if let Some(own) = merges {
            let max = shared.preferences.settings.max_thumb;
            plan = shared.photos.plan_at(&shared.gpu, &own.places, max, now);
            let shown = own.pictures();
            plan.quads.iter_mut().for_each(|quad| quad.alpha *= shown);
        }
        let there = |own: &&PeopleView| own.covers() && shared.absence.is_none();
        let people = self.people.as_ref().filter(there);
        if let Some(own) = people {
            let max = shared.preferences.settings.max_thumb;
            let places = own.places.iter().map(|place| (*place, own.pictures()));
            let places: Vec<_> = places.collect();
            plan = shared
                .photos
                .plan_slides(&shared.gpu, &places, &self.loading, max, now);
        }
        let negative = resolving.and_then(Resolving::quad);
        let resolving = resolving.is_some() || merges.is_some() || people.is_some();
        let edited = self.editor.as_ref().filter(|_| shared.absence.is_none());
        let editing = edited.and_then(Editor::quad);
        if edited.is_some_and(Editor::covers) {
            // What the canvas needs is loaded, but nothing of it is seen.
            plan.draw_nothing();
        }
        let slides = self.show.as_ref().filter(|_| shared.absence.is_none());
        if let Some(show) = slides {
            let mut places: Vec<(Place, f32)> = Vec::new();
            for slide in show.slides() {
                let place = self.place_of_slide(slide.photo);
                places.extend(place.map(|place| (place, slide.opacity * show.shown())));
            }
            let coming = show.coming().and_then(|photo| self.place_of_slide(photo));
            places.extend(coming.map(|place| (place, 0.0)));
            let max = shared.preferences.settings.max_thumb;
            plan = shared
                .photos
                .plan_slides(&shared.gpu, &places, &self.loading, max, now);
        }
        let showing = slides.is_some();
        let covering = |atlas: &&Atlas| atlas.covers() && shared.absence.is_none();
        let atlas = self.atlas.as_ref().filter(covering).filter(|_| !showing);
        if let Some(atlas) = atlas {
            let max = shared.preferences.settings.max_thumb;
            plan = shared.photos.plan_at(&shared.gpu, &atlas.places, max, now);
            let shown = atlas.arrived();
            plan.quads.iter_mut().for_each(|quad| quad.alpha *= shown);
        }
        let on_map = atlas.is_some();
        let covering = |sorter: &&Sorter| sorter.covers() && shared.absence.is_none();
        let sorter = self.sorter.as_ref().filter(covering);
        if let Some(sorter) = sorter {
            let moves = shared.preferences.moves();
            let places = sorter.places(&self.scene, self.inside(), self.scale, moves);
            let max = shared.preferences.settings.max_thumb;
            plan = shared
                .photos
                .plan_slides(&shared.gpu, &places, &self.loading, max, now);
        }
        let sorting = sorter.is_some();
        let reviewing =
            resolving || review.is_some() || edited.is_some() || showing || on_map || sorting;
        let shapes_below = if reviewing {
            self.review_shapes
        } else {
            shapes_below
        };
        busy |= plan.busy;
        busy |= shared.want(self.id, &plan.wants, now);
        let originals = plan.wants.iter().filter_map(|want| match want.source {
            Source::Original(px) => Some((want.photo, px)),
            Source::Thumb(_) => None,
        });
        self.loading = originals.collect();
        if let Some((_, until)) = &self.message {
            if now >= *until {
                self.message = None;
            }
            busy = true;
        }

        let theme = shared.theme();
        let view = self.camera.view;
        let [time, lean, reach] = self.motion.globals(&self.scene);
        let marks = self.marks_strength(shared.preferences.settings.max_thumb.px());
        let [breath_time, breath] = self.motion.breath();
        let (bob, still) = self.motion.bobs();
        let globals = Globals {
            size: self.size,
            scale: self.scale,
            lean,
            outside: theme.outside,
            inside: theme.inside,
            outline: theme.outline(),
            zoom: view.zoom as f32,
            stride: plan.stride,
            enlarge: plan.enlarge,
            neutral: self.neutral(),
            time,
            marks,
            reach,
            shaking: self.motion.shakes().iter().filter(|s| s[0] > 0.0).count() as u32,
            shakes: self.motion.shakes(),
            breath: [
                breath_time,
                breath,
                shared.preferences.smooth as u32 as f32,
                self.base.piece() as f32,
            ],
            labels: LABELS,
            glow: GLOW,
            far: [plan.fading, 0.0, 0.0, 0.0],
            months,
            bob,
            still,
        };
        let step = scope("frame: draw").of(plan.quads.len());
        let first = plan.quads.len() as u32;
        let eyes = match reviewing {
            true => Vec::new(),
            false => self.eye_quads(shared, now),
        };
        plan.quads.extend(eyes.iter().map(|(_, quad)| *quad));
        let film = self.screen.index().filter(|_| !reviewing || showing);
        let film = film.and_then(|index| match &self.show {
            None => self.screen.quad(&self.whole_photo(index)),
            Some(show) => {
                let place = self.place_of_slide(self.scene.photo_id(index))?;
                let (w, h) = (place.pixels.0 as f32, place.pixels.1 as f32);
                let scale = (place.rect.w / w).min(place.rect.h / h);
                let slide = show.slides().last().copied()?;
                self.screen.quad(&PhotoQuad {
                    center: place.rect.center(),
                    size: [w * scale, h * scale],
                    alpha: slide.opacity * show.shown(),
                    turn: BARE,
                    ..Default::default()
                })
            }
        });
        // Those that also play are below it.
        let others = self.others.iter().filter(|_| !reviewing);
        let others = others.map(|own| own.quad(&self.whole_photo(own.index()?)));
        let others: Vec<Option<PhotoQuad>> = others.collect();
        let others_at = plan.quads.len() as u32;
        plan.quads.extend(others.iter().flatten());
        let film_at = plan.quads.len() as u32;
        plan.quads.extend(film);
        let edited_at = plan.quads.len() as u32;
        plan.quads.extend(editing);
        let numbers = self.editor.as_ref().filter(|_| editing.is_some());
        plan.quads.extend(numbers.map(Editor::numbers));
        let negative_at = plan.quads.len() as u32;
        plan.quads.extend(negative);
        shared.renderer.upload_quads(&shared.gpu, &plan.quads);
        if let Some(editor) = &mut self.editor {
            editor.bind(&shared.gpu, &shared.renderer);
        }
        if let Some(own) = &mut self.resolving {
            own.bind(&shared.gpu, &shared.renderer);
        }
        if film.is_some() {
            self.screen.bind(&shared.gpu, &shared.renderer);
        }
        for own in &mut self.others {
            own.bind(&shared.gpu, &shared.renderer);
        }
        let mut draws = shared
            .photos
            .draws(&shared.gpu, &shared.renderer, &plan, &mut self.base);
        if let Some((_, file)) = self.eyes.subject.filter(|_| !eyes.is_empty()) {
            shared.pairs.bind(&shared.gpu, &shared.renderer, file);
            if let Some((images, pair)) = shared.pairs.groups(file) {
                let each = (first..).zip(&eyes);
                draws.photos.extend(each.map(|(i, (deep, _))| Draw {
                    images,
                    pair: deep.then_some(pair),
                    edited: false,
                    quads: i..i + 1,
                }));
            }
        }
        let shown = self.others.iter().zip(&others);
        let shown = shown.filter(|(_, quad)| quad.is_some());
        for (i, (own, _)) in (others_at..).zip(shown) {
            draws.photos.extend(own.images().map(|images| Draw {
                images,
                pair: None,
                edited: false,
                quads: i..i + 1,
            }));
        }
        if let Some(images) = film.and_then(|_| self.screen.images()) {
            draws.photos.push(Draw {
                images,
                pair: None,
                edited: false,
                quads: film_at..film_at + 1,
            });
        }
        let images = self.editor.as_ref().and_then(Editor::images);
        if let Some(images) = images.filter(|_| editing.is_some()) {
            draws.photos.push(Draw {
                images,
                pair: None,
                edited: true,
                quads: edited_at..edited_at + 1,
            });
        }
        let images = self.resolving.as_ref().and_then(Resolving::images);
        if let Some(images) = images.filter(|_| negative.is_some()) {
            draws.photos.push(Draw {
                images,
                pair: None,
                edited: false,
                quads: negative_at..negative_at + 1,
            });
        }
        let atlas = self.atlas.as_ref().filter(|_| on_map);
        let map = atlas.zip(shared.world.as_ref());
        let map = map.map(|(atlas, world)| atlas.draw_world(&shared.gpu, world, &theme));
        let groups = 0..self.scene.layout.groups.len();
        let centers = groups
            .map(|i| (self.motion.group(i), self.motion.scale(i)))
            .map(|([x, y], scale)| [x - view.x, y - view.y, scale, 0.0].map(|v| v as f32));
        let centers: Vec<[f32; 4]> = centers.collect();
        let frame = FrameData {
            globals,
            centers: &centers,
            shapes: &self.shapes.list,
            shapes_below,
            base: (draws.base, &plan.base[..]),
            glow: draws.glow.filter(|_| marks > 0.0),
            draws: &draws.photos,
            map: map.as_ref(),
        };
        shared.renderer.render(&shared.gpu, target, &frame);
        drop(step);
        self.drawn = plan;
        self.paused = !busy && !drifting && !waiting;
        shared.overlay.frame_ended(started);
        if let Some(took) = logged.map(|at| at.elapsed()).filter(|took| *took > SLOW) {
            debug!("a slow frame: {took:?}");
        }
        if busy {
            Next::Now
        } else if drifting && shared.preferences.smooth {
            Next::Smooth
        } else if drifting || waiting {
            Next::Soon
        } else {
            Next::OnChange
        }
    }

    /// How much may be seen of what is going on: less as a photo comes to fill the window, and
    /// nothing closer than that.
    fn sight_of_workers(&self) -> Option<f32> {
        let photo = self.focused.or_else(|| self.looked_at());
        // Without one in the middle, as between photos that are very close, a usual one counts.
        let [w, h] = photo.map_or([0.83; 2], |index| self.size_of(index));
        workers::sight((self.camera.view.zoom / self.camera.fit(w, h)) as f32)
    }

    /// The photo in the middle, if it is as large as an open one, however the user got there.
    fn fills(&self) -> Option<usize> {
        let index = self.looked_at()?;
        let [w, h] = self.size_of(index);
        (self.camera.view.zoom >= 0.95 * self.camera.fit(w, h)).then_some(index)
    }

    /// The photo in the middle, if it is as large as most of the window.
    fn looked_at(&self) -> Option<usize> {
        let index = self.photo_under([self.size[0] / 2.0, self.size[1] / 2.0])?;
        let [w, h] = self.size_of(index);
        (w.max(h) * self.camera.view.zoom >= 0.7 * self.camera.shortest_side()).then_some(index)
    }

    /// The photo that is open or fills most of the window, and its file for 3D.
    fn find_eyes(&self) -> Option<(usize, PhotoId)> {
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
    fn update_eyes(&mut self, shared: &mut Shared, seconds: f64, now: f64) -> (bool, bool) {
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
    fn update_screen(&mut self, shared: &Shared, seconds: f64, now: f64, moving: bool) -> bool {
        let single = || self.is_single().then_some(0);
        let opened = self.focused.or_else(single);
        let (scene, covered) = (self.scene.clone(), self.is_covered());
        let is_film =
            |index: &usize| *index < scene.base.len() && scene.is_video(*index) && !covered;
        let opened = opened.filter(is_film).or_else(|| self.film_of_show());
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
    fn sees(&self, index: usize) -> bool {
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
    fn update_others(&mut self, shared: &Shared, seconds: f64, steady: bool) -> bool {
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
    fn film_begins(&self, index: usize, max: memories_engine::ThumbSize) -> f32 {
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
    fn covers(&self, index: usize, share: f32, zoom: f64, max: memories_engine::ThumbSize) -> bool {
        let base = &self.scene.base[index];
        let longest = base.width.max(base.height) * zoom as f32;
        longest >= share * self.film_begins(index, max)
    }

    /// The photo that the user zooms in on, before it is large. If it is a video, it is ready
    /// by the time it plays.
    fn film_aimed_at(&self, max: memories_engine::ThumbSize) -> Option<usize> {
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
    fn film_before(&self, max: memories_engine::ThumbSize) -> Option<usize> {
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
    fn film_in_the_middle(&self, max: memories_engine::ThumbSize) -> Option<usize> {
        let goal = self.camera.goal().view;
        let middle = photo_at(&self.scene, &self.motion, [goal.x, goal.y]);
        middle.filter(|index| self.covers(*index, 1.0, goal.zoom, max))
    }

    /// How the open photo would be drawn in full.
    fn whole_photo(&self, index: usize) -> PhotoQuad {
        let base = &self.scene.base[index];
        let side = self.camera.view.zoom as f32 * self.motion.swell(&self.scene, index) as f32;
        PhotoQuad {
            center: self.photo_position(index),
            size: [base.width * side, base.height * side],
            alpha: 1.0,
            // The color label.
            turn: (base.tiny_size >> 16 & 7) << 8,
            angle: self.motion.angle(&self.scene, index) as f32,
            ..Default::default()
        }
    }

    /// What is drawn above the open photo. `true` for 3D.
    fn eye_quads(&self, shared: &mut Shared, now: f64) -> Vec<(bool, PhotoQuad)> {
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
    fn movement(&mut self, seconds: f64, now: f64) -> Movement {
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
    fn marks_strength(&self, largest: u32) -> f32 {
        let share = self.camera.view.zoom as f32 * 0.83 / largest as f32;
        let t = ((share - 0.25) / 0.6).clamp(0.0, 1.0);
        1.0 - t * t * (3.0 - 2.0 * t)
    }

    /// 0 with many photos in view, 1 when one of them fills the window.
    fn neutral(&self) -> f32 {
        let shortest = self.size[0].min(self.size[1]).max(1.0);
        let share = self.camera.view.zoom as f32 * 0.83 / shortest;
        let t = ((share - 0.35) / 0.4).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// Soft discs behind each group.
    fn draw_groups(&mut self, shared: &mut Shared) {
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
    fn draw_troubles(&mut self, shared: &mut Shared) {
        let s = self.scale;
        let zoom = self.camera.view.zoom as f32;
        if self.scene.troubles.is_empty() || zoom * 0.83 < 24.0 * s {
            return;
        }
        let color = alpha(shared.theme().caution, 0.8);
        let ranges = visible_leaves(&self.scene, &self.motion, &self.camera, self.size, 0.0);
        for index in ranges.into_iter().flatten().map(|i| i as usize) {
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
    fn outline(&mut self, index: usize, away: f32, line: f32, color: Color) {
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
    fn draw_selection(&mut self, shared: &Shared) {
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
    fn draw_chosen(&mut self, shared: &Shared) {
        let (s, accent) = (self.scale, shared.theme().accent);
        let small = self.camera.view.zoom * 0.83 < 10.0 * s as f64;
        let away = self.camera.view.zoom as f32;
        let visible = |index: &usize| {
            let [x, y] = self.photo_position(*index);
            x > -away && y > -away && x < self.size[0] + away && y < self.size[1] + away
        };
        let places = self.choosing.places().iter().copied();
        let shown: Vec<usize> = places.filter(visible).take(MOST_OUTLINED).collect();
        for index in shown {
            if small {
                let at = self.photo_position(index);
                self.shapes.circle(at, 2.5 * s, accent, 0.0, accent);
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
    fn beside(&self, index: usize, at: Point, dx: f32, dy: f32) -> Point {
        let (sin, cos) = (self.motion.angle(&self.scene, index) as f32).sin_cos();
        [at[0] + dx * cos - dy * sin, at[1] + dx * sin + dy * cos]
    }

    /// How strongly the badges on photos show, from 0 to 1. They fade in where they can be
    /// read and do not hide the photo.
    fn badges_shown(&self) -> f32 {
        let side = self.camera.view.zoom as f32 * 0.83 / (BADGE * self.scale);
        let [from, to] = BADGES_ON;
        let part = ((side - from) / (to - from)).clamp(0.0, 1.0);
        part * part * (3.0 - 2.0 * part)
    }

    /// How many files show the same picture, in the corner of a photo.
    fn draw_copies(&mut self, shared: &mut Shared) {
        let theme = shared.theme();
        let s = self.scale;
        let zoom = self.camera.view.zoom as f32;
        let shown = self.badges_shown();
        if shown == 0.0 {
            return;
        }
        let ranges = visible_leaves(&self.scene, &self.motion, &self.camera, self.size, 0.0);
        for index in ranges.into_iter().flatten().map(|i| i as usize) {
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
            self.shapes.effect(faded(shown));
            self.shapes.rounded(pill, 11.0 * s, color);
            self.note_corner(index, pill);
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

    /// Stars and color, in the lower left corner of a photo.
    fn draw_marks(&mut self, shared: &mut Shared) {
        let theme = shared.theme();
        let s = self.scale;
        let zoom = self.camera.view.zoom as f32;
        let shown = self.badges_shown();
        if self.scene.marks.is_empty() || shown == 0.0 {
            return;
        }
        let ranges = visible_leaves(&self.scene, &self.motion, &self.camera, self.size, 0.0);
        for index in ranges.into_iter().flatten().map(|i| i as usize) {
            let Some(mark) = self.scene.marks.get(&self.scene.photo_id(index)) else {
                continue;
            };
            let [x, y] = self.photo_position(index);
            let photo = &self.scene.base[index];
            let (size, dot) = (11.0 * s, 14.0 * s);
            let flag = match mark.picked {
                None => "",
                Some(true) => "✓",
                Some(false) => "✕",
            };
            let text = format!("{flag}{}", "★".repeat(mark.stars.into()));
            let stars = shared.text.width(&text, size);
            let color = mark.color.and_then(|n| LABELS.get(n as usize));
            let dots = if color.is_some() { dot } else { 0.0 };
            let between = if color.is_some() && !text.is_empty() {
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
            self.shapes.effect(faded(shown * fits.min(1.0)));
            self.shapes
                .rounded(pill, 10.0 * s, alpha(theme.surface, 0.8));
            self.note_corner(index, pill);
            let (left, middle) = (pill.x + 5.0 * s, pill.center()[1]);
            if let Some(color) = color {
                let at = [left + dot / 2.0, middle];
                self.shapes.circle(at, 5.0 * s, *color, 0.0, *color);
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

    /// Marks the words that were searched for where they are written, as with a pen.
    fn draw_written(&mut self) {
        let (s, zoom) = (self.scale, self.camera.view.zoom as f32);
        if self.scene.search.is_empty() || self.scene.words.pages.is_empty() || zoom < 100.0 * s {
            return;
        }
        let ranges = visible_leaves(&self.scene, &self.motion, &self.camera, self.size, 0.0);
        for index in ranges.into_iter().flatten().map(|i| i as usize) {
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
    fn note_corner(&mut self, index: usize, pill: Rect) {
        if self
            .eyes
            .subject
            .is_some_and(|(subject, _)| subject == index)
        {
            self.corners.push(pill);
        }
    }

    /// Types of the files of a photo, and how long a video is, in its lower right corner.
    fn draw_kinds(&mut self, shared: &mut Shared) {
        let theme = shared.theme();
        let s = self.scale;
        let zoom = self.camera.view.zoom as f32;
        let shown = self.badges_shown();
        if shown == 0.0 {
            return;
        }
        let (size, gap) = (11.0 * s, 3.0 * s);
        let ranges = visible_leaves(&self.scene, &self.motion, &self.camera, self.size, 0.0);
        for index in ranges.into_iter().flatten().map(|i| i as usize) {
            let at = self.photo_position(index);
            let photo = &self.scene.base[index];
            let swell = zoom * self.motion.swell(&self.scene, index) as f32;
            let (w, h) = (photo.width * swell, photo.height * swell);
            // The stars and the color have the other half.
            let marked = self.scene.marks.contains_key(&self.scene.photo_id(index));
            let mut room = w * if marked { 0.5 } else { 1.0 } - 8.0 * s;
            let [mut right, bottom] = self.beside(index, at, w / 2.0 - 5.0 * s, h / 2.0 - 5.0 * s);
            // From the right, so that the type of the file shown ends up at the left.
            let mut kinds = Vec::new();
            let length = self.scene.duration(index);
            let length = (length > 0).then(|| video::length(length).into());
            let names = self.scene.kinds(index).into_iter().map(Cow::Borrowed);
            let photos = &self.scene.snapshot.photos;
            let changed = photos.edited.contains_key(&self.scene.photo_id(index));
            let length = length
                .into_iter()
                .chain(changed.then_some(Cow::Borrowed("Edited")));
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
                let shapes = &mut self.shapes;
                shapes.effect(faded(shown));
                shapes.rounded(pill, 10.0 * s, alpha(theme.surface, 0.8));
                let (left, middle) = (pill.x + 5.0 * s, pill.center()[1]);
                let (at, smooth) = ([left, middle], shared.preferences.smooth);
                shared
                    .text
                    .draw_styled(shapes, &kind, at, size, theme.ink, Style::Regular, smooth);
                self.note_corner(index, pill);
            }
        }
        self.shapes.effect(Effect::NONE);
    }

    fn draw_labels(&mut self, shared: &mut Shared) {
        let theme = shared.theme();
        let (s, size) = (self.scale, self.size);
        let mut labels = Vec::new();
        visit_groups(
            &self.scene,
            &self.motion,
            &self.camera,
            size,
            0.0,
            |index, at, radius| {
                if radius < 34.0 * s {
                    return false;
                }
                if index > 0 && !self.scene.layout.groups[index as usize].alone {
                    labels.push((index, at, radius));
                }
                true
            },
        );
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
            let count = group.count;
            let name = &self.scene.labels[index as usize];
            let count = count.to_string();
            let wide = shared.text.styled_width(name, height, Style::Bold) + height * 0.5;
            let width = wide + shared.text.styled_width(&count, height, Style::Italic);
            let rect = Rect::new(at[0] - width / 2.0, y - height * 0.6, width, height * 1.2);
            if width > radius * 2.4 || occupied.iter().any(|other| other.overlaps(&rect)) {
                continue;
            }
            // One of the user's own color has a thin outline, to be read on everything.
            let own = color_of(&self.scene, index).map(|color| theme.readable(color));
            let color = own.unwrap_or(alpha(theme.ink, 0.88));
            let moving = shared.preferences.smooth;
            let pieces = [
                (name.as_str(), rect.x, Style::Bold),
                (&count, rect.x + wide, Style::Italic),
            ];
            for (text, x, style) in pieces {
                let shapes = &mut self.shapes;
                let (width, line) = ((0.045 * height).max(1.0), theme.text_outline());
                for step in (0..8).filter(|_| own.is_some()) {
                    let (sin, cos) = (step as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                    let at = [x + width * cos, y + width * sin];
                    shared
                        .text
                        .draw_styled(shapes, text, at, height, line, style, true);
                }
                shared
                    .text
                    .draw_styled(shapes, text, [x, y], height, color, style, moving);
            }
            occupied.push(rect);
        }
    }

    fn use_tool(&mut self, shared: &mut Shared, tool: Tool) {
        match tool {
            // Phones keep all photos in one place already.
            Tool::AddFolder if cfg!(any(target_os = "android", target_os = "ios")) => {
                self.actions.push(Action::PickFolder(None));
            }
            Tool::AddFolder => self.actions.push(Action::PickImport),
            Tool::Slides => self.start_usual_show(shared),
            Tool::Map => self.open_map_at_photo(shared),
            Tool::Sort => self.open_usual_sorter(),
            Tool::ShowAll => {
                (self.focused, self.selected) = (None, None);
                self.camera.show_all();
            }
            Tool::Search => self.open_search(),
            Tool::Choose if self.choosing.active => self.choosing.stop(),
            Tool::Choose => self.choosing.active = true,
            Tool::Way(way) => self.choosing.way = way,
            Tool::Minus => self.choosing.minus = !self.choosing.minus,
            Tool::People => self.open_people(shared, None),
            Tool::ChooseAll => self.choose_all(),
            Tool::Invert => self.choosing.invert(&self.scene),
            Tool::Chosen(at) => {
                if let Some(index) = self.first_chosen() {
                    self.open_menu_for_chosen(at, index);
                }
            }
            Tool::LeaveSearch => shared.engine.search(""),
            Tool::SearchFor(text) => shared.engine.search(&text),
            Tool::LeaveDuplicates => shared.engine.show_all_photos(),
            Tool::Review => self.open_review(shared, None),
            Tool::Resolve => self.open_resolving(),
            Tool::Help => self.toggle_help(),
            Tool::Timeline => self.toggle_timeline(shared),
            Tool::Settings => self.toggle_settings(),
        }
    }

    fn draw_controls(&mut self, shared: &mut Shared) {
        let theme = shared.theme();
        let (s, [w, h]) = (self.scale, self.size);
        // Every frame needs it, and it takes a look at all keywords.
        let subject = self.fills().or(self.subject());
        if self.described.as_ref().map(|(index, _)| *index) != subject {
            self.described = subject.map(|index| (index, self.photo_text(index)));
        }
        let photo_text = self.described.as_ref().map(|(_, text)| text.clone());
        let failed = shared.fatal.is_some();
        // An empty library, not one that is still being read.
        let empty = shared.is_ready() && shared.folders().is_empty();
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
                welcome::draw_absence(&mut ui, inside, absence, news)
            };
            ui.finish();
            self.actions.extend(start.and_then(|start| match start {
                Start::Place => Some(Action::PickPlace),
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
            ui.block(window);
            let black = [0.0, 0.0, 0.0, own.shown()];
            ui.shapes.rounded(window, 0.0, black);
            self.review_shapes = ui.shapes.list.len() as u32;
            let inside = Rect::new(left, top, w - left - right, h - top - below);
            let wish = own.draw(&mut ui, inside);
            ui.inert = false;
            ui.finish();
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
        let toolbar = Toolbar {
            main,
            single,
            setup,
            empty,
            choosing: self.choosing.is_on().then(|| self.choosing.len()),
            way: self.choosing.active.then_some(self.choosing.way),
            minus: self.choosing.minus,
            grown: ease(self.ways_shown),
            people: shared.preferences.people,
            timeline: has_timeline && strip > 0.0,
            help: self.help.is_open(),
            search: Some(self.scene.search.trim()).filter(|text| main && !text.is_empty()),
            found: self.scene.layout.groups.first().map_or(0, |all| all.count),
            terms: &self.terms,
            possible: match self.scene.duplicates {
                true => resolve::open_questions(&self.scene),
                false => 0,
            },
            duplicates: (self.scene.duplicates).then(|| self.scene.layout.groups.len() - 1),
            finding: self.finder.drawer.open,
            panel_open: self.panel.is_open(),
            // Turns slowly, like the cloud.
            angle: (self.clock * 0.15 % std::f64::consts::TAU) as f32,
        };
        let tool = toolbar.draw(
            &mut ui,
            Rect::new(left, top, w - left - right, h - top - bottom),
        );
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
                Some(Start::Again | Start::New) => {}
            }
        }

        // What there is, while all of it can be seen. The rest at the bottom makes room.
        // Beside the settings, unless they take nearly the whole window.
        let start = left + margin;
        let beside = self.panel.rect([w, h], s).x.min(w - right) - margin - start;
        let whole = w - left - right - 2.0 * margin;
        let area = Rect::new(
            start,
            top,
            if beside > whole / 3.0 { beside } else { whole },
            h - top - bottom - margin,
        );
        self.library.draw(&mut ui, area, &self.scene.numbers);
        let row = Rect::new(area.x, h - bottom, area.w, strip);
        let act = self.timeline.draw(&mut ui, row, &self.scene);

        // One line at the bottom: errors first, then messages, then the photo.
        let message = self.message.as_ref().map(|(text, _)| text.clone());
        let line = shared
            .fatal
            .clone()
            .or(message)
            .or(photo_text.filter(|_| !setup));
        let (fatal, message_shown) = (shared.fatal.is_some(), self.message.is_some());
        let can_copy = line.is_some() && (fatal || message_shown);
        let fails = fatal || message_shown && self.message_fails;
        let mut line_at = Vec::new();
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
        }

        let mut lines = line_at;
        if main {
            // Below the gear, and beside the settings while there is room.
            let end = self.panel.rect([w, h], s).x.min(w - right) - margin;
            let first = top + margin + target + 8.0 * s;
            let last = h - bottom - 2.0 * margin - 40.0 * s;
            let start = left + margin;
            let area = Rect::new(start, first, end - start, last - first);
            let line = (crate::workers::WIDTH * s).min(end - start);
            let up = if crowded { 48.0 * s } else { 0.0 }
                + self.library.lift([start, start + line], 8.0 * s);
            let corner = [left + margin, h - bottom - margin - up];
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
            let start = left + margin;
            let area = Rect::new(start, first, w - right - margin - start, last - first);
            let mut originals = shared.photos.originals();
            originals.held += shared.pairs.bytes();
            shared.overlay.draw(&mut ui, area, originals)
        });
        self.panel.overlay = on;
        let mut chosen = None;
        let mut wish = None;
        let mut original = None;
        if !setup {
            let last = h - bottom - 2.0 * margin - 40.0 * s;
            let area = Rect::new(left, top, w - left - right, last - top);
            let mut taken = self.corners.clone();
            taken.extend(self.overlay);
            taken.extend(lines);
            taken.push(self.library.rect());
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
        }
        if let Some(answer) = answer {
            self.answer(shared, answer);
        } else {
            // Something was typed with the keys on the screen.
            self.search_as_typed(shared);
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
                shared.engine.search(&text);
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
        let mut pressed = shared.notices.pressed.take();
        if let Some(Offer::Install | Offer::Restart) = pressed {
            pressed = None;
            self.go_on_with_update(shared);
        }
        if let Some(Offer::Search(text)) = pressed {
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
            Some(Change::Import) => self.actions.push(Action::PickImport),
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

    /// For tests: by how much a photo is tilted, clockwise in radians.
    #[doc(hidden)]
    pub fn photo_angle(&self, index: usize) -> f64 {
        self.motion.angle(&self.scene, index)
    }

    /// For tests: everything that can be tapped.
    #[doc(hidden)]
    pub fn targets(&self) -> &[(u64, Rect)] {
        self.interaction.targets()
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
        self.interaction.focus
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
        self.interaction.rect_of(id)
    }
}

impl Tabs {
    /// `sides` is what the system covers to the left and right.
    fn draw(&self, ui: &mut Widgets, area: Rect, sides: [f32; 2]) -> Option<Action> {
        let s = ui.scale;
        let (gap, row) = (6.0 * s, TARGET * s);
        ui.inert = !self.open;
        ui.surface(area, 0.0);
        let inside = area.w - sides[0] - sides[1] - gap;
        // As many as fit, always with the one in front.
        let count = self.titles.len().max(1);
        let fitting = ((inside / (TAB_WIDTH * s)) as usize).clamp(1, count);
        let first = (self.active + 1).saturating_sub(fitting);
        let step = (inside / fitting as f32).min(260.0 * s);
        let mut action = None;
        for (i, title) in self.titles.iter().enumerate().skip(first).take(fitting) {
            let x = sides[0] + gap + (i - first) as f32 * step;
            let rect = Rect::new(x, area.y + gap, step - gap, row);
            let front = i == self.active;
            let (clicked, reaction) = ui.target(TABS + i as u64, rect);
            let (shape, highlight) = ui.alive(rect, reaction);
            let fill = if front { 0.16 } else { 0.05 };
            let color = alpha(ui.theme.ink, fill + highlight);
            ui.shapes.rounded(shape, 12.0 * s, color);
            // The library is always there.
            let closes = front && i > 0;
            let room = if closes {
                rect.w - row
            } else {
                rect.w - 12.0 * s
            };
            let opacity = if front { 1.0 } else { 0.75 };
            let (x, y) = (rect.x + 12.0 * s, rect.center()[1]);
            ui.label(title, x, y, room - 12.0 * s, 14.0, opacity);
            if clicked && !front {
                action = Some(Action::SelectTab(i));
            }
            if closes {
                let close = Rect::new(rect.x + rect.w - row, rect.y, row, row);
                if ui
                    .called("Close the tab")
                    .plain_button(CLOSE_TAB, close, Icon::Close)
                {
                    action = Some(Action::CloseTab(i));
                }
            }
        }
        ui.inert = false;
        action
    }
}

/// Identity of a group, which stays the same when the scene is replaced.
fn name(scene: &Scene, group: u32) -> Option<u64> {
    scene.layout.groups.get(group as usize).map(|g| g.name)
}

fn find_group(scene: &Scene, name: u64) -> Option<u32> {
    let found = scene.layout.groups.iter().position(|g| g.name == name)?;
    Some(found as u32)
}

fn day_of(taken: i64) -> i64 {
    if taken == i64::MIN {
        i64::MAX
    } else {
        taken.div_euclid(86_400)
    }
}

/// What is set up, one line each, for the first-time setup.
fn setup_lines(shared: &Shared, snapshot: &memories_engine::Snapshot) -> Vec<String> {
    const MOST: usize = 4;
    let preferences = &shared.preferences;
    let folders = &snapshot.folders;
    let paths = folders.iter().take(MOST).map(|f| f.path.display());
    let mut lines: Vec<String> = paths.map(|path| format!("Folder: {path}")).collect();
    if folders.len() > MOST {
        lines.push(format!("and {} more folders", folders.len() - MOST));
    }
    lines.push(format!("Photos: {}", snapshot.photos.len()));
    let library = shared.library_folder().display();
    lines.push(format!("Imported photos go to: {library}"));
    let criteria = preferences.criteria.iter();
    let names: Vec<&str> = criteria.map(|c| criterion_name(*c, snapshot)).collect();
    if !names.is_empty() {
        lines.push(format!("Grouped by: {}", names.join(", ")));
    }
    lines
}

/// The radius to draw the ring of a group with, and its strength. Rings never vanish at
/// once while the user zooms out: one smaller than its line stays a dot of that size,
/// which gets fainter as the area of the group does. `None` once it cannot be seen.
fn far_ring(radius: f32, line: f32) -> Option<(f32, f32)> {
    let strength = (radius / line).min(1.0).powi(2);
    // Of a ring with an opacity of 0.1, less than one step of a color is left.
    (strength > 0.03).then_some((radius.max(line), strength))
}

/// Asks before everything moves into the folder of the library.
fn consolidate(shared: &Shared, unique: bool) -> Ask {
    let ask = Ask::new("Consolidate Library?", "Cancel");
    let folder = shared.library_folder().display();
    let Some(spread) = &shared.spread else {
        return ask;
    };
    let folders = match spread.folders {
        1 => "1 other folder".to_owned(),
        count => format!("{count} other folders"),
    };
    let what = format!(
        "{} in {folders} move into {folder}. Their folders keep their names there. Groups, \
         stars and keywords stay.",
        amount_of(spread)
    );
    let mut ask = ask.text(what).text(
        "This will take a while. You can go on using Memories meanwhile, and it continues \
         after a restart. An original is only removed once its copy was checked.",
    );
    if spread.offline > 0 {
        let what = match spread.offline {
            1 => "1 folder is not connected. Its photos stay".to_owned(),
            count => format!("{count} folders are not connected. Their photos stay"),
        };
        ask = ask.text(format!("{what} where they are."));
    }
    if CAN_REMOVE {
        ask = ask
            .text(format!(
                "If you remove duplicates, the best version of each picture stays, and the \
                 others go to the {}. RAW + JPEG and JPEG + MPO always stay together.",
                review::BIN
            ))
            .switch("Remove duplicates", "The best version stays", false);
    }
    let why = if spread.photos == 0 {
        Some("All photos are in the folder of the library.".to_owned())
    } else if !spread.fits(unique) {
        let free = crate::overlay::bytes(spread.free.unwrap_or(0));
        let needed = crate::overlay::bytes(spread.needed(unique));
        Some(format!(
            "There is not enough free space on the disk to consolidate the library: {needed} \
             are needed, and {free} are free.{}",
            // Files that go to the trash of another disk do not have to be moved.
            match !unique && spread.fits(true) {
                true => " Without duplicates it would fit.",
                false => "",
            }
        ))
    } else {
        None
    };
    let tight = spread
        .is_tight(unique)
        .then(|| "The disk will be nearly full: less than a tenth of it stays free.".to_owned());
    ask.button("Consolidate", Answer::Consolidate(false))
        .blocked(why)
        .warn(tight)
}

/// Such as "1/250 s · f/8 · ISO 100 · 24 mm · +1 EV". Empty without any of it.
fn exposure(shot: &Shot) -> Vec<String> {
    let tenth = |number: f32| {
        let text = format!("{number:.1}");
        text.strip_suffix(".0").map(str::to_owned).unwrap_or(text)
    };
    let seconds = shot.time as f32 / 1e6;
    let time = match shot.time {
        1..300_000 => format!("1/{} s", tenth_or_whole(1.0 / seconds)),
        _ => format!("{} s", tenth(seconds)),
    };
    let bias = shot.bias as f32 / 100.0;
    let sign = if bias > 0.0 { "+" } else { "−" };
    [
        (shot.time > 0, time),
        (
            shot.aperture > 0,
            format!("f/{}", tenth(shot.aperture as f32 / 100.0)),
        ),
        (shot.iso > 0, format!("ISO {}", shot.iso)),
        (
            shot.focal > 0,
            format!("{} mm", tenth(shot.focal as f32 / 10.0)),
        ),
        (shot.bias != 0, format!("{sign}{} EV", tenth(bias.abs()))),
    ]
    .into_iter()
    .filter(|(known, _)| *known)
    .map(|(_, text)| text)
    .collect()
}

/// The part of a second as cameras show it, such as 250 or 2.5.
fn tenth_or_whole(number: f32) -> String {
    match number < 9.5 && (number - number.round()).abs() > 0.05 {
        true => format!("{number:.1}"),
        false => format!("{}", number.round()),
    }
}

/// What goes, and what that means.
fn erased(what: EraseFaces) -> [&'static str; 2] {
    match what {
        EraseFaces::Everything => [
            "Delete EVERYTHING",
            "faces, people, the models and all numbers",
        ],
        EraseFaces::People => [
            "Delete faces and people",
            "all faces that were found, what you said about them, and the groups of people",
        ],
        EraseFaces::Metadata => [
            "Delete metadata",
            "all faces that were found and what you said about them. The groups of people stay",
        ],
        EraseFaces::Model => ["Delete model data", "the models that were downloaded"],
        EraseFaces::Training => [
            "Delete training data",
            "the numbers of all faces, by which people are recognized",
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rings_of_groups_never_vanish_at_once() {
        for line in [1.0, 2.0, 3.0] {
            let seen = |radius: f32| {
                let (drawn, strength) = far_ring(radius, line)?;
                assert!(drawn >= line && drawn >= radius);
                Some(strength)
            };
            assert_eq!(far_ring(10.0 * line, line), Some((10.0 * line, 1.0)));
            let mut before = 1.0;
            for step in 0..2000 {
                let now = seen(10.0 * line * 0.99f32.powi(step)).unwrap_or(0.0);
                assert!(now <= before && before - now < 0.04, "{before} to {now}");
                before = now;
            }
            assert_eq!(before, 0.0, "tiny groups cost nothing");
        }
    }

    #[test]
    fn controls_have_a_usual_size_on_usual_screens() {
        for (size, system) in [
            ([1280.0, 800.0], 1.0),
            ([1920.0, 1080.0], 1.0),
            ([1920.0, 1080.0], 1.5),
            ([3840.0, 2160.0], 2.0),
            ([1080.0, 2340.0], 3.0),
            ([320.0, 320.0], 1.0),
        ] {
            assert_eq!(fitting_scale(size, system), system, "{size:?}");
        }
        // 4K without scaling, 8K, and a very wide one that is not high.
        assert!((1.7..1.8).contains(&fitting_scale([3840.0, 2160.0], 1.0)));
        assert!((3.4..3.6).contains(&fitting_scale([7680.0, 4320.0], 1.0)));
        assert_eq!(fitting_scale([5120.0, 1080.0], 1.0), 1.0);
        assert_eq!(fitting_scale([160.0, 900.0], 1.0), 0.5);
        for odd in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(fitting_scale([800.0, 600.0], odd), 1.0);
        }
        assert!(fitting_scale([0.0, 0.0], 1.0) > 0.0);
    }
}
