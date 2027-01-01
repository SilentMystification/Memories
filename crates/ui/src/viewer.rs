//! One window: input in, frames out.

use crate::appear::{ease, Scroll};
use crate::arrivals::{self, Arrivals};
use crate::atlas::{self, Atlas};
use crate::bring::{self, Arrival};
use crate::browser::{Browser, Chosen};
use crate::camera::{Camera, Frame, Movement};
use crate::choosing::{self, Choosing, Lasso, Way};
use crate::counted::counted;
use crate::dialog::{Ask, Dialog};
use crate::editor::{self, Editor, Verdict};
use crate::frame::Fades;

mod answers;
mod asking;
mod calendar;
mod choosing_in_menu;
mod controls;
mod drawing;
mod grid;
mod history;
mod keys;
mod shows;
mod tools;
mod touch;

/// Below the open photo, if it was changed.
pub const SHOW_ORIGINAL: crate::widgets::Id = crate::widgets::Id(4065);
use crate::emblem;
use crate::finder::{with_word, Find, Finder};
use crate::gesture::{flick, follow, Gesture, Input, Key, PointerKind, Recognizer, DOUBLE_TAP};
use crate::groups::{self, GroupsView};
use crate::help::Help;
use crate::icons::Icon;
use crate::importing;
use crate::legend::{self, Legend};
use crate::library::Library;
use crate::menu::{color_of, own_group, own_value, whole_value, Choice, Menu};
use crate::merges::{self, Merges};
use crate::metadata;
use crate::motion::{Motion, CLICKED, OPENED};
use crate::notices::Offer;
use crate::originals;
use crate::panel::{amount_of, criterion_name, Change, Panel, Shown};
use crate::people::{self, PeopleView};
use crate::photos::{
    absent, group_at, nearest_photo, photo_at, stored_size, visible_photos, visit_groups, Base,
    Layer, Look, Place, Plan,
};
use crate::picker::{Answer, Deed, InPhotos, Picker, Purpose, Target, WrongClock};
use crate::pointing::Pointing;
use crate::promise;
use crate::prompts::{Prompt, Skip};
use crate::renderer::{mark_of, Draw, FrameData, Globals, PhotoQuad, Shrinker, BARE};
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
use crate::toolbar::{self, column, Tool, Toolbar, GRID, GROUP_COLORS, TIMELINE};
use crate::trips::{self, TripsView};
use crate::video::{Screen, Wish};
use crate::welcome::{self, Start};
use crate::widgets::{Interaction, Widgets, TARGET};
use crate::workers::{is_gone, Veil};
use crate::{video, workers, Point, Rect};
use memories_engine::{complete_search, AboutFaces, Example, PeopleGuess, Value};
use memories_engine::{
    face_model, fields, groups_around, import_label, is_lightroom_catalog, lens_names, Backup,
    Compared, Criterion, EditChange, EraseFaces, ExportFormat, FolderId, KnownLens, NoLens, Opened,
    Original, OriginalSearch, PhotoId, Removed, Review, Scene, Shot, Source, Trouble, View, ViewId,
    CAN_REMOVE, MAIN_VIEW,
};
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
pub const EDIT_PHOTO: crate::widgets::Id = crate::widgets::Id(4380);
pub const TURN_BACK: crate::widgets::Id = crate::widgets::Id(4381);
const COPY_MESSAGE: crate::widgets::Id = crate::widgets::Id(1510);
/// The processor should need far less for a frame. Then it is in the log.
const SLOW: Duration = Duration::from_millis(30);

/// Identifiers of the floating buttons. The panel uses its own.
/// Tabs count up from here.
const TABS: crate::widgets::Id = crate::widgets::Id(4000);
const CLOSE_TAB: crate::widgets::Id = crate::widgets::Id(3999);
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
    /// Open this library, one that was open lately.
    OpenRecent(PathBuf),
    /// Put this text where other programs can paste it.
    Copy(String),
    /// Answer with [`Input::Paste`], if there is a text.
    Paste,
    /// The same with files, and what to say then.
    CopyFiles(Vec<PathBuf>, String),
    /// Ask for a folder and pass it to [`Shared::folder_picked`]. With an ID, it
    /// is the new location of that folder.
    PickFolder(Option<FolderId>),
    /// Ask for a folder and pass it to [`Viewer::dropped`].
    PickImport,
    /// The same for single photos and videos.
    PickFiles,
    /// Ask for a catalog of Lightroom, then pass it to [`Viewer::dropped`].
    PickLightroom,
    /// Show the keyboard of the system once more, on a phone.
    ShowKeyboard,
    /// Ask for a folder, then call [`Shared::backup_picked`].
    PickBackupFolder,
    /// Ask for a folder, then call [`Shared::second_disk_picked`].
    PickSecondDisk,
    /// Begin a new library in the place of this one, which is damaged, and keep what is left.
    BeginAnew,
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
    /// Ask for a library to open, or an empty folder for a new one.
    OpenLibrary {
        new_window: bool,
    },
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
    /// Open this page of GitHub in the browser.
    OpenPage(String),
    /// Hands the new version that was downloaded to the system. Only on Android.
    InstallPackage,
}

/// Changing more photos than this at once has to be confirmed.
const MANY: usize = 100;
const CAN_UNDO: &str = "You can undo it with Ctrl+Z or in the settings";

fn confirm_added(shared: &mut Shared, photos: &[PhotoId], to: &str) {
    match photos {
        [photo] => {
            let title = format!("Photo added to {to}");
            shared.notices.confirm_photo(&title, *photo);
            // Its name comes later.
            shared.engine.locate(*photo);
        }
        _ => shared
            .notices
            .confirm_photos(&format!("{} photos added to {to}", photos.len()), photos),
    }
}

/// So many are listed in the order in which they were given to photos.
const RECENT_VALUES: usize = 100;

/// The list of groups begins with those that were given last.
fn remember_given(shared: &mut Shared, field: &str, names: &[String]) {
    let old = &shared.preferences.recent_values;
    let mut recent = old.clone();
    for name in names {
        let given = format!("{field}: {name}");
        recent.retain(|other| other.to_lowercase() != given.to_lowercase());
        recent.insert(0, given);
    }
    recent.truncate(RECENT_VALUES);
    if recent != *old {
        let mut new = shared.preferences.clone();
        new.recent_values = recent;
        shared.set_preferences(new);
    }
}

fn do_to(shared: &mut Shared, photos: Vec<PhotoId>, deed: Deed) {
    match deed {
        Deed::Edit(change) => shared.engine.edit(photos, change),
        Deed::Group(names) => {
            let all = names.join(", ");
            confirm_added(shared, &photos, &all);
            remember_given(shared, "Group", &names);
            for name in names {
                shared.engine.assign(photos.clone(), "Group", &name);
            }
        }
        Deed::Assign(field, value) => {
            // Stars and the like are seen at once.
            if ["Rating", "Color", fields::FLAG]
                .iter()
                .all(|name| field != *name)
            {
                confirm_added(shared, &photos, &value);
                remember_given(shared, &field, std::slice::from_ref(&value));
            }
            shared.engine.assign(photos, &field, &value);
        }
        Deed::Unassign(value) => shared.engine.unassign(photos, value),
        Deed::Clear(field) => shared.engine.clear(photos, field),
    }
}

/// Height of a badge on a photo, which grows with the scale of the interface like all else.
const BADGE: f32 = 20.0;
/// Badges fade in while the longer side of photos grows from the first to the second, as
/// multiples of the height of a badge. So it looks the same on every screen.
const BADGES_ON: [f32; 2] = [8.5, 12.0];
/// A badge that hardly fits on its photo fades in with so many logical pixels of room.
const FITTING: f32 = 14.0;

/// Seconds without a letter after which the text in the search is searched for.
pub const TYPING_REST: f64 = 0.5;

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
    /// Where it was lately, to tell a flick.
    trail: Vec<(f64, Point)>,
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
    /// How far two fingers have turned since both are down, in radians.
    twisted: f64,
    /// They or the mouse turn the view now.
    turns: bool,
    /// A photo that is seen whole, and stays so while the view turns.
    refits: Option<usize>,
    /// How much of the compass is seen, from 0 to 1.
    compass: f32,
    /// The key with which the mouse turns the view is down.
    turn_key: bool,
    /// The pointer that turns it, and where that was last.
    turning: Option<(u64, Point)>,
    /// The middle button moves the view: where the mouse was, most recent last.
    grabbed: Option<Vec<(f64, Point)>>,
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
    /// Everything that can be said about photos, with pickers on top of it.
    metadata: Option<metadata::Metadata>,
    /// Asks where new photos come from.
    importing: Option<importing::Importing>,
    /// Where the system has no window to choose a folder.
    browsing: Option<Browser>,
    /// Letters have come from a keyboard.
    typed: bool,
    /// Where one was before going back, the latest last, with what was searched
    /// for if that step cleared it.
    ahead: Vec<(history::Place, Option<String>)>,
    /// The step back that is being taken cleared the search.
    cleared_search: bool,
    /// To be opened once the search that hides it is cleared.
    jumping_to: Option<PhotoId>,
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
    groups: Option<GroupsView>,
    trips: Option<TripsView>,
    /// A trip with this name is opened as soon as there is one.
    new_trip: Option<String>,
    legend: Legend,
    /// Photos have the colors of their groups, and not of their labels.
    by_group: bool,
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
    /// The photo that this window was opened for, until it is there.
    begins_at: Option<PhotoId>,
    /// A window for photos and slideshows, with the same controls for both, how long nobody has
    /// done anything in it, and how much of the controls can be seen.
    strip: bool,
    strip_idle: f64,
    strip_shown: f32,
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
    grid: grid::GridView,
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
    /// A search to be counted, as soon as it is the one that is shown.
    made: Option<String>,
    /// The random photos that were opened, the latest last.
    randoms: Vec<PhotoId>,
    /// The text in the search that was noted last, and when it is searched for, if it has
    /// not been yet.
    typed_search: String,
    typing: Option<f64>,
    /// The words of the last one that was counted, until everything is shown again.
    counted: Option<String>,
    /// Groups that photos were added to since the question for one was opened.
    added_to: Vec<String>,
    /// As the settings have them, for the menu.
    last_groups: Vec<String>,
    /// What the list of groups begins with, as in the preferences.
    recent_values: Vec<String>,
    /// Of the lines that say why not all photos are there.
    veil: Veil,
    /// For the text about a photo at the bottom.
    photo_veil: Veil,
    /// How far the ways to choose have grown out of their button.
    ways_shown: f32,
    /// The ways to choose photos are open, which hang from their button.
    ways_open: bool,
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
            twisted: 0.0,
            turns: false,
            refits: None,
            compass: 0.0,
            turn_key: false,
            turning: None,
            grabbed: None,
            hovered_at: None,
            zooming_on: None,
            input_time: 0.0,
            clock: 0.0,
            gestures: Recognizer::new(scale),
            interaction: Interaction::default(),
            ui_pointer: None,
            panel: Panel::new(),
            help: Help::default(),
            arrivals: Arrivals::default(),
            library: Library::default(),
            timeline: Bar::default(),
            dialog: None,
            metadata: None,
            importing: None,
            browsing: None,
            typed: false,
            ahead: Vec::new(),
            cleared_search: false,
            jumping_to: None,
            review: None,
            opened: 0.0,
            resolving: None,
            merges: None,
            groups: None,
            trips: None,
            new_trip: None,
            legend: Legend::default(),
            by_group: false,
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
            begins_at: shared.beginning(id),
            strip: shared.beginning(id).is_some(),
            strip_idle: 0.0,
            strip_shown: 0.0,
            bound: shared.bound(id),
            review_shapes: 0,
            finder: Finder::default(),
            eyes: Eyes::default(),
            screen: Screen::default(),
            others: Vec::new(),
            film_opened: None,
            corners: Vec::new(),
            grid: Default::default(),
            cursor: [size[0] / 2.0, size[1] / 2.0],
            scene: Default::default(),
            placed: false,
            focused: None,
            selected: None,
            choosing: Choosing::default(),
            made: None,
            randoms: Vec::new(),
            typed_search: String::new(),
            typing: None,
            counted: None,
            added_to: Vec::new(),
            last_groups: Vec::new(),
            recent_values: Vec::new(),
            veil: Veil::default(),
            photo_veil: Veil::default(),
            ways_shown: 0.0,
            ways_open: false,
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
        self.panel.side.insets = insets;
        self.help.side.insets = insets;
        self.arrivals.side.insets = insets;
    }

    /// The window is larger than the screen in its middle, which the controls and an opened
    /// photo should fit into. See [`crate::screens`].
    pub fn set_room(&mut self, room: Option<[f32; 2]>) {
        self.room = room;
        self.camera.set_room(room);
        let apart = room.is_some();
        (
            self.panel.side.apart,
            self.help.side.apart,
            self.arrivals.side.apart,
        ) = (apart, apart, apart);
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
            || self.metadata.is_some()
            || self.importing.is_some()
            || self.browsing.is_some()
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
        self.panel.side.drawer.open = false;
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

    /// Its file may be back.
    pub(crate) fn try_video_again(&mut self) {
        self.screen.try_again();
    }

    pub(crate) fn video_opened(&mut self, gpu: &memories_gpu::Gpu, video: PhotoId, opened: Opened) {
        self.screen.opened(gpu, video, opened);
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
                self.arrivals.side.drawer.open = true;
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
        // From the cloud to the grid or back. What was in the middle stays there.
        let changed = scene.layout.is_grid() != self.scene.layout.is_grid();
        // The same between the grid and the calendar, and from years to weeks.
        let period = |scene: &Scene| scene.layout.shape?.calendar.map(|own| own.period);
        let turned = period(&scene) != period(&self.scene) && scene.search == self.scene.search;
        // The same in a grid, for the photo below the fingers that changed its size.
        let kept = changed || self.scene.layout.is_grid();
        let pivot = self.grid.pivot.take();
        let middle = (kept && !all_shown && self.focused.is_none())
            .then(|| pivot.or_else(|| self.pivot(self.size.map(|side| side / 2.0))));
        self.camera.extent = scene.layout.extent();
        // Keep the photo that was opened, wherever it is now.
        let find = |(photo, group): (PhotoId, Option<u64>)| {
            let places = |photo: PhotoId| {
                let row = scene.snapshot.photos.position(photo)?;
                let places = scene.near.places(row).iter().map(|i| *i as usize);
                // A photo can be in several groups. Stay in the same one.
                let same = |i: &usize| name(&scene, scene.base[*i].group) == group;
                places.clone().find(same).or(places.clone().next())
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
        let middle = middle.flatten();
        let middle = middle.and_then(|(photo, at)| Some((find(photo)?, at)));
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
        if let Some(own) = &mut self.groups {
            own.renew(&scene);
        }
        if let Some(own) = &mut self.trips {
            own.renew(&scene);
            let fields = &scene.snapshot.fields;
            let trip = |name: &mut String| {
                let value = fields.with_name(fields::GROUP, name);
                value.is_some_and(|value| value.trip.is_some())
            };
            if let Some(name) = self.new_trip.take_if(trip) {
                let value = fields.with_name(fields::GROUP, &name).map(|value| value.id);
                own.open(&scene, value);
            }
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
        self.hold_grid();
        let grid = self.scene.layout.is_grid();
        if self.scene.base.is_empty() {
            // What is found next comes from where the view is.
            self.placed &= !self.scene.search.is_empty();
        } else if !self.placed || (regrouped && !turned && self.focused.is_none()) {
            if !self.is_main() && self.scene.base.len() == 1 {
                self.open_photo(Some(0));
            } else {
                self.camera.show_all();
            }
            if let Some(photo) = self.begins_at.take() {
                self.jumping_to = Some(photo);
                self.arrive_at_photo();
            }
            if !self.placed {
                self.camera.jump();
                self.seen = self.camera.view;
            }
            self.placed = true;
        } else if regrouped {
            self.open_photo(self.focused);
        } else if let (true, Some(index), Some([x, y])) =
            (respaced || changed || grid, self.focused, open_at)
        {
            // It stays where it is in the window, and the others move.
            let [new_x, new_y] = self.motion.photo(&self.scene, index);
            self.camera.follow(1.0, [new_x - x, new_y - y]);
        } else if self.focused.is_none() && grid {
            // Its rows are other ones, but what was looked at is still there.
            match middle {
                Some((index, at)) => {
                    let [_, y] = self.motion.photo(&self.scene, index);
                    self.camera.scroll_to(y, at[1]);
                }
                None => self.camera.show_all(),
            }
            self.camera.jump();
            self.camera.turn_upright();
            self.seen = self.camera.view;
        } else if let (true, Some((index, _))) = (changed, middle) {
            let [x, y] = self.motion.photo(&self.scene, index);
            let zoom = self.camera.target().zoom;
            self.camera.fly_view(crate::camera::View { x, y, zoom });
            self.camera.jump();
            self.seen = self.camera.view;
        } else if respaced && all_shown || changed {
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
        // One that was jumped to is shown now, or the search was not what hid it.
        if !self.arrive_at_photo() && self.scene.search.is_empty() {
            self.jumping_to = None;
        }
    }

    /// When the next input happens, on the clock of [`Viewer::frame`]. Without it,
    /// input counts as happening at the last frame, which can be long ago.
    pub fn set_input_time(&mut self, now: f64) {
        self.input_time = now;
    }

    /// Asks for a folder where the system cannot, for
    /// [`crate::Action::PickFolder`]. `top` are the places of the device.
    pub fn choose_folder(&mut self, shared: &Shared, target: Option<FolderId>, top: Vec<PathBuf>) {
        self.close_panels();
        self.close_menu();
        let (browser, first) = Browser::new(target, top);
        if let Some(folder) = first {
            shared.engine.list_folder(folder);
        }
        self.browsing = Some(browser);
        self.screen.stir();
    }

    /// The same for [`crate::Action::PickImport`].
    pub fn choose_import(&mut self, shared: &Shared, top: Vec<PathBuf>) {
        self.choose_folder(shared, None, top);
        if let Some(own) = &mut self.browsing {
            own.imports = true;
        }
    }

    pub(crate) fn folder_listed(&mut self, folder: &std::path::Path, names: &[String]) {
        if let Some(own) = &mut self.browsing {
            own.listed(folder, names);
        }
    }

    fn browsed(&mut self, shared: &mut Shared, chosen: Option<Chosen>) {
        match chosen {
            Some(Chosen::List(folder)) => shared.engine.list_folder(folder),
            Some(Chosen::Folder(folder)) if self.browsing.as_ref().is_some_and(|b| b.imports) => {
                self.dropped(vec![folder]);
            }
            Some(Chosen::Folder(folder)) => {
                let target = self.browsing.as_ref().and_then(|own| own.target);
                shared.folder_picked(target, folder);
            }
            None => {}
        }
    }

    /// The list at a place of the screen that a finger can drag.
    fn list_at<'a>(&'a mut self, shared: &'a mut Shared, at: Point) -> Option<&'a mut Scroll> {
        let (size, scale) = (self.size, self.scale);
        if shared.notices.contains(at) {
            return Some(shared.notices.list());
        }
        // In front of what it may be a part of.
        let list = self.picker.as_mut().and_then(|own| own.list_at(at));
        if list.is_some() {
            return list;
        }
        if let Some(own) = &mut self.groups {
            return own.contains(at).then_some(&mut own.list);
        }
        if let Some(own) = &mut self.trips {
            return own.list_at(at);
        }
        if self.legend.contains(at) {
            return Some(&mut self.legend.list);
        }
        let browsing = self.browsing.as_mut().filter(|own| own.contains(at));
        if let Some(own) = browsing {
            return Some(&mut own.list.scroll);
        }
        let drawer = if self.finder.contains(at) {
            &mut self.finder.drawer
        } else if self.panel.side.rect(size, scale).contains(at) {
            &mut self.panel.side.drawer
        } else if self.help.side.rect(size, scale).contains(at) {
            &mut self.help.side.drawer
        } else if self.arrivals.side.rect(size, scale).contains(at) {
            &mut self.arrivals.side.drawer
        } else {
            return None;
        };
        Some(&mut drawer.scroll)
    }

    /// The pointer is on suggestions that do not all fit, or on a list of groups.
    fn over_suggestions(&mut self, at: Point) -> bool {
        let groups = self.groups.as_ref().is_some_and(|own| own.contains(at));
        let trips = self
            .trips
            .as_mut()
            .and_then(|own| own.list_at(at))
            .is_some();
        let open = self.groups.is_some() || self.trips.is_some();
        if groups || trips || !open && self.legend.contains(at) {
            return true;
        }
        let picker = self.picker.as_mut();
        picker.is_some_and(|own| own.list_at(at).is_some())
    }

    pub fn input(&mut self, shared: &mut Shared, input: Input) {
        match input {
            Input::Key(Key::Forward) => return self.go_forward(shared),
            Input::Key(Key::Escape) => return self.go_back(shared, input),
            // Going somewhere else forgets the way forward.
            Input::Down(..)
            | Input::Wheel(..)
            | Input::Scroll(..)
            | Input::Magnify(..)
            | Input::Secondary(..)
            | Input::Grab(..)
            | Input::Text(..)
            | Input::Key(..) => self.ahead.clear(),
            _ => {}
        }
        self.take_input(shared, input);
    }

    fn take_input(&mut self, shared: &mut Shared, input: Input) {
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
        self.strip_idle = 0.0;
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
                    // A finger on a list that is still going holds it, and presses
                    // nothing.
                    if self.list_at(shared, at).is_some_and(Scroll::stop) {
                        self.interaction.pressed = None;
                    }
                    self.ui_pointer = Some(UiPointer {
                        id,
                        start: at,
                        last: at,
                        dragging: false,
                        trail: Vec::new(),
                    });
                    return;
                }
                if kind == PointerKind::Mouse && self.begin_turning(id, at) {
                    return;
                }
                let gesture = self.gestures.down(kind, id, at, time);
                if self.gestures.count() == 2 {
                    self.twisted = 0.0;
                    self.stops.pinch_begins();
                }
                self.gesture(shared, gesture, time);
            }
            Input::Move(kind, id, at) => {
                self.cursor = at;
                self.interaction.hover = (kind == PointerKind::Mouse).then_some(at);
                if kind == PointerKind::Mouse && self.grabbed.is_some() {
                    return self.drag_view(at, time);
                }
                if self.turning.is_some_and(|(own, _)| own == id) {
                    return self.turn_with(at);
                }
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
                        pointer.last = at;
                        follow(&mut pointer.trail, at, time);
                        let start = pointer.start;
                        if let Some(list) = self.list_at(shared, start) {
                            list.scroll_by(dy);
                        }
                    }
                    return;
                }
                for gesture in self.gestures.moved(id, at, time) {
                    self.gesture(shared, gesture, time);
                }
            }
            Input::Up(_, id, _) if self.turning.is_some_and(|(own, _)| own == id) => {
                self.end_turn();
            }
            Input::Up(kind, id, at) => {
                if let Some(pointer) = self.ui_pointer.take_if(|p| p.id == id) {
                    let flicked = flick(&pointer.trail, time).filter(|_| pointer.dragging);
                    if let Some([_, speed]) = flicked {
                        if let Some(list) = self.list_at(shared, pointer.start) {
                            list.fling(-speed);
                        }
                    }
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
                if self.gestures.count() < 2 && self.turning.is_none() {
                    self.end_turn();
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
            Input::Lost(id)
                if !self.gestures.knows(id)
                    && self.turning.is_none_or(|(own, _)| own != id)
                    && self.ui_pointer.as_ref().is_none_or(|own| own.id != id) =>
            {
                self.interaction.hover = None;
            }
            Input::Grab(at) => {
                self.cursor = at;
                self.touch = false;
                self.grab(at, time);
            }
            Input::Release => {
                let trail = self.grabbed.take();
                if let Some([x, y]) = trail.and_then(|trail| flick(&trail, time)) {
                    self.move_view(Gesture::Fling(x, y));
                }
            }
            Input::Cancel | Input::Lost(_) => {
                self.grabbed = None;
                self.end_turn();
                self.choosing.line = None;
                self.eyes.release();
                self.gestures.cancel();
                self.ui_pointer = None;
                self.interaction.pressed = None;
                self.interaction.hover = None;
            }
            Input::Twist(by) => {
                self.gesture(shared, Gesture::Twist(self.cursor, by), time);
            }
            Input::TwistEnd => self.end_turn(),
            Input::Wheel(at, notches) if self.over_suggestions(at) => {
                let step = -notches * 60.0 * self.scale;
                if let Some(list) = self.list_at(shared, at) {
                    list.scroll_by(step);
                }
            }
            Input::Scroll(_, dy) if self.over_suggestions(self.cursor) => {
                if let Some(list) = self.list_at(shared, self.cursor) {
                    list.scroll_by(-dy);
                }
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
            Input::Wheel(at, notches) if self.browsing.is_some() => {
                let step = -notches * 60.0 * self.scale;
                if let Some(list) = self.list_at(shared, at) {
                    list.scroll_by(step);
                }
            }
            Input::Scroll(_, dy) if self.browsing.is_some() => {
                let at = self.cursor;
                if let Some(list) = self.list_at(shared, at) {
                    list.scroll_by(-dy);
                }
            }
            Input::Wheel(at, notches) => {
                if shared.notices.contains(at) {
                    shared.notices.scroll_by(-notches * 60.0 * self.scale);
                } else if self.finder.contains(at) {
                    self.finder.drawer.scroll_by(-notches * 60.0 * self.scale);
                } else if self.over_panel(at) {
                    self.panel
                        .side
                        .drawer
                        .scroll_by(-notches * 60.0 * self.scale);
                } else if self.over_help(at) {
                    self.help
                        .side
                        .drawer
                        .scroll_by(-notches * 60.0 * self.scale);
                } else if self.over_arrivals(at) {
                    self.arrivals
                        .side
                        .drawer
                        .scroll_by(-notches * 60.0 * self.scale);
                } else if self.scrolls() && !self.is_covered() && !self.strip {
                    self.wheel_in_grid(shared, at, notches);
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
                    self.panel.side.drawer.scroll_by(-dy);
                } else if self.over_help(self.cursor) {
                    self.help.side.drawer.scroll_by(-dy);
                } else if self.over_arrivals(self.cursor) {
                    self.arrivals.side.drawer.scroll_by(-dy);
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
            Input::Modifiers { shift, control } => {
                self.held = [shift, control];
                if let Some(picker) = &mut self.picker {
                    picker.several = control;
                }
            }
            Input::TurnKey(down) => self.turn_key = down,
            Input::Key(key) if self.dialog.as_ref().is_some_and(Dialog::is_open) => {
                self.dialog_key(shared, key);
            }
            Input::Key(key) if self.is_picking() && self.picker_key(shared, key) => {
                self.search_after_typing();
            }
            Input::Key(key)
                if (self.finds_groups() || self.finds_settings()) && self.filter_key(key) => {}
            Input::Paste(text) | Input::Text(text)
                if self.finds_groups() || self.finds_settings() =>
            {
                self.find_setting(&text);
            }
            Input::Key(key) if self.browsing.as_ref().is_some_and(Browser::is_open) => {
                let mut chosen = None;
                if let Some(own) = &mut self.browsing {
                    match key {
                        Key::Escape => own.close(),
                        Key::Backspace => chosen = own.up(),
                        Key::Tab(back) => self.interaction.move_focus(back),
                        Key::Enter | Key::Space if self.interaction.focus.is_some() => {
                            self.interaction.clicked = self.interaction.focus;
                            self.interaction.pointer = None;
                        }
                        _ => {}
                    }
                }
                self.browsed(shared, chosen);
            }
            Input::Key(key) if self.importing.as_ref().is_some_and(|own| own.is_open()) => {
                self.importing_key(key);
            }
            Input::Key(key) if self.metadata.as_ref().is_some_and(|own| own.is_open()) => {
                self.metadata_key(shared, key);
            }
            Input::Key(key) => {
                trace!("key {key:?}");
                self.zooming_on = None;
                self.stops = Stops::default();
                self.key(shared, key);
            }
            Input::Paste(text) => {
                let known = &self.scene.snapshot.fields;
                if let Some(picker) = self.picker.as_mut().filter(|p| p.is_open()) {
                    picker.paste(&text, known);
                }
                self.search_as_typed(shared);
            }
            Input::Text(text) => {
                let known = &self.scene.snapshot.fields;
                self.typed = true;
                // To see what is suggested for it.
                self.finder.filtering = false;
                if let Some(picker) = self.picker.as_mut().filter(|p| p.is_open()) {
                    picker.typed_with_keys();
                    picker.typed(&text, known);
                }
                self.search_after_typing();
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
        if self.scrolls() {
            return self.pinch_grid(at, factor);
        }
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
        if self.strip && self.show.is_some() {
            // To look closer at a photo, it has to stay.
            return self.end_show();
        }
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
            let (view, mouse) = (self.camera.view, self.camera.upright(at));
            let seen = [view.x, view.y];
            at = self.camera.from_upright(std::array::from_fn(|i| {
                let middle = (center[i] - seen[i]) * view.zoom;
                let half = size[i] * view.zoom * 0.45;
                mouse[i].clamp(middle - half, middle + half)
            }));
        }
        self.camera.zoom_to(at, factor);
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
        self.search_when_typed(shared);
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
        let column = self.column(shared);
        let grid = self.scene.layout.is_grid();
        let bar = match self.has_timeline(shared) && !self.scene.timeline.counts.is_empty() {
            true => timeline::HEIGHT * self.scale,
            false => 0.0,
        };
        self.camera
            .set_edges(column, bar, grid || self.focused.is_some());
        self.hold_grid();
        let mut busy = self.while_fitting(|camera| camera.update(seconds));
        self.keep_grid(shared, busy);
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
        busy |= self.panel.side.drawer.update(seconds);
        busy |= self.help.side.drawer.update(seconds);
        busy |= self.arrivals.side.drawer.update(seconds);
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
        if let Some(own) = &mut self.metadata {
            busy |= own.update(seconds);
        }
        self.metadata.take_if(|own| own.is_gone());
        if let Some(own) = &mut self.importing {
            busy |= own.update(seconds);
        }
        self.importing.take_if(|own| own.is_gone());
        if let Some(own) = &mut self.browsing {
            busy |= own.update(seconds);
        }
        self.browsing.take_if(|own| own.is_gone());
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
        if let Some(own) = &mut self.groups {
            busy |= own.update(seconds);
        }
        self.groups.take_if(|own| own.is_gone());
        if let Some(own) = &mut self.trips {
            busy |= own.update(seconds);
        }
        self.trips.take_if(|own| own.is_gone());
        busy |= self.legend.list.update(seconds);
        self.by_group = shared.preferences.group_colors;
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
        self.count_search(shared);
        let finding = self.picker.as_ref().filter(|picker| picker.is_search());
        self.finder.drawer.open = finding.is_some_and(Picker::is_open);
        busy |= self.finder.drawer.update(seconds);
        // The search stays until what it is in has slid away.
        let sliding = self.finder.drawer.is_visible();
        self.finder.filtering &= sliding;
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
        let goal = self.ways_open as u32 as f32;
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
        self.strip_idle += seconds;
        let wanted = self.has_strip() && slideshow::strip_wanted(self.strip_idle);
        let goal = wanted as u32 as f32;
        let step = (seconds / 0.2) as f32;
        self.strip_shown += (goal - self.strip_shown).clamp(-step, step);
        busy |= self.strip_shown != goal;
        // The cursor of the picker blinks.
        // The next photo of a slideshow comes by time.
        let waiting = self.picker.is_some() || self.show.is_some() || self.typing.is_some();
        // So does that of a story on the map.
        let waiting = waiting || wanted || self.atlas.as_ref().is_some_and(Atlas::is_playing);
        // Zoomed out by hand: it is one of many again, and only selected.
        if !self.is_single()
            && !(grid && !self.gestures.is_active())
            && self.camera.target().zoom < self.opened_zoom / 3.0
        {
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
        self.motion.calm = grid || !shared.preferences.moves();
        self.motion.breathing = !grid && shared.preferences.breathes();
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
        let under = at.filter(|_| aimed && self.menu.is_none() && !self.is_covered());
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
        busy |= self.update_compass(seconds);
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
        if self.recent_values != shared.preferences.recent_values {
            self.recent_values
                .clone_from(&shared.preferences.recent_values);
        }
        if self.last_groups != shared.preferences.last_groups {
            self.last_groups.clone_from(&shared.preferences.last_groups);
        }
        let (sight, mouse) = (self.sight_beside_photo(), self.interaction.hover);
        self.veil.update(seconds, sight, mouse);
        self.photo_veil.update(seconds, sight, mouse);
        busy |= self.veil.is_moving() || self.photo_veil.is_moving();
        if self.is_main() {
            shared.notices.update(seconds, &self.interaction);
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
        self.draw_cells(shared);
        self.draw_absent(shared);
        let shapes_below = self.shapes.list.len() as u32;
        self.draw_troubles(shared);
        self.draw_copies(shared);
        self.draw_written();
        self.draw_marks(shared);
        self.draw_kinds(shared);
        self.draw_selection(shared);
        self.draw_labels(shared);
        self.draw_compass(shared);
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
            by_group: self.by_group,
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
        let there = |own: &&TripsView| own.covers() && shared.absence.is_none();
        let trips = self.trips.as_ref().filter(there);
        if let Some(own) = trips {
            let max = shared.preferences.settings.max_thumb;
            plan = shared
                .photos
                .plan_slides(&shared.gpu, &own.places, &self.loading, max, now);
        }
        let trips = trips.is_some();
        let negative = resolving.and_then(Resolving::quad);
        let there = |own: &&GroupsView| own.covers() && shared.absence.is_none();
        let groups = self.groups.as_ref().filter(there).is_some();
        if groups {
            plan.draw_nothing();
        }
        let resolving =
            resolving.is_some() || merges.is_some() || people.is_some() || groups || trips;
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
            plan = match atlas.trip() {
                Some(_) => {
                    shared
                        .photos
                        .plan_slides(&shared.gpu, &atlas.slides, &self.loading, max, now)
                }
                None => shared.photos.plan_at(&shared.gpu, &atlas.places, max, now),
            };
            if atlas.trip().is_none() {
                let shown = atlas.arrived();
                plan.quads.iter_mut().for_each(|quad| quad.alpha *= shown);
            }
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
        let view = self.camera.in_window();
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
            groups: emblem::palette(),
            glow: GLOW,
            far: [
                plan.fading,
                (self.by_group && !reviewing) as u32 as f32,
                0.0,
                0.0,
            ],
            months,
            bob,
            still,
            turn: {
                let turn = self.camera.turn() as f32;
                [turn, turn.cos(), turn.sin(), 0.0]
            },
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
    let folders = counted(spread.folders, "other folder");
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
