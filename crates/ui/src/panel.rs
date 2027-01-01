//! The settings panel that slides in from the right.

use crate::counted::counted;
use crate::filter::{Filter, Parts};
use crate::frame::{Side, SidePanel, GAP};
use crate::icons::Icon;
use crate::notices::{NOT_LATER, NOT_THIS};
use crate::prompts::Prompt;
use crate::screens::Screen;
use crate::theme::{alpha, Color, Hsv, Own, LABELS, THEMES};
use crate::widgets::{Id, Widgets, LONG_NOTE, TARGET};
use crate::Rect;
use memories_engine::{face_model, FaceModelNews, Track, Update, FACE_MODELS};
use memories_engine::{
    Backup, Card, Criterion, ExportChoices, FolderId, ImportFolders, Preferences, Progress, Reason,
    Settings, Snapshot, Spread, ThumbSize,
};
use memories_log::{LevelFilter, Levels};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Logical pixels.

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// `true` to undo, `false` to do it again.
    Step(bool),
    Close,
    /// The key of a graphics card, see [`Preferences::drawing_gpu`].
    DrawWith(String),
    Preferences(Box<Preferences>),
    AddFolder,
    /// Copy or move photos into the library.
    Import,
    /// What came with each import.
    Arrivals,
    /// Where photos were taken.
    Map,
    /// Go through all photos quickly.
    Sort,
    /// Remember the slideshows that run now, or start those.
    KeepSlides,
    StartSlides,
    /// Choose a catalog of Lightroom.
    Lightroom,
    /// Follow this one no more.
    Unlink(u32),
    BackUp,
    /// Choose another folder for backups, or have none.
    BackupFolder(bool),
    /// Choose the file of a backup.
    PickBackup,
    /// Compare the library with a second disk, or stop that.
    SecondDisk(bool),
    /// Go back to one of those that are listed.
    Restore(usize),
    Rescan,
    FindDuplicates,
    /// Look for photos to do without, or stop that.
    CleanUp,
    /// Decide about photos that may be the same picture.
    Resolve,
    /// Forget what was searched for.
    ForgetSearches,
    /// Goes on with looking for a new version: look, install, stop or start again.
    Update,
    /// Show what was merged into groups.
    Merges,
    /// Show who is in the photos.
    People,
    /// Download the model for faces, or stop that.
    FaceModel,
    ForgetFaces,
    /// Asks whether the old dates go back into the files.
    RestoreDates,
    /// Asks whether `.xmp` files are written for all photos.
    WriteSideFiles,
    UndoSideFiles,
    ForgetTexts,
    /// Download the model that sees what photos show, or stop that.
    LookModel,
    ForgetLooks,
    /// Asks whether to recognize everything again.
    RecognizeAgain,
    EnableFolder(FolderId, bool),
    /// Ask where the folder is now.
    FindFolder(FolderId),
    /// Asks first.
    ForgetFolder(FolderId),
    /// A question is asked again, or not.
    Ask(Prompt, bool),
    /// Choose where imported photos go.
    PickImports,
    /// Move everything into the folder of the library, after a question.
    Consolidate,
    /// Choose where exported photos go.
    ExportFolder,
    /// Choose where the library is.
    Place,
    /// Show or hide the debug overlay.
    Overlay(bool),
    /// Record the speed, or end that.
    Record,
    Log(Levels),
    /// Show what a new user sees.
    Setup,
}

/// Kinds of settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Ui,
    System,
    Library,
    Export,
}

impl Tab {
    const ALL: [Self; 4] = [Self::Ui, Self::System, Self::Library, Self::Export];

    fn name(self) -> &'static str {
        match self {
            Self::Ui => "UI",
            Self::System => "System",
            Self::Library => "Library",
            Self::Export => "Export",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Ui => "UI Settings",
            Self::System => "System Settings",
            Self::Library => "Library Settings",
            Self::Export => "Export Settings",
        }
    }

    fn color(self) -> Color {
        match self {
            Self::Ui => LABELS[3],
            Self::System => LABELS[4],
            Self::Library => LABELS[2],
            Self::Export => LABELS[1],
        }
    }
}

#[derive(Default)]
pub struct Panel {
    pub tab: Tab,
    pub side: SidePanel,
    pub filter: Filter,
    /// Whether the debug overlay is on. Not a preference: it ends with the app.
    pub overlay: bool,
    /// Whether the bar with all months is there, by itself or because the user wants it.
    pub timeline: bool,
    /// The list of fonts is shown.
    fonts: bool,
    /// The list of graphics cards to draw with is shown.
    cards: bool,
    /// The lists of what is logged are shown: on the console, in the file.
    log_lists: [bool; 2],
    /// What was logged last, for when it is turned on again.
    log_levels: [Option<LevelFilter>; 2],
    /// The background colors that the user mixed last, to go back to them.
    own: Option<Own>,
    /// The color at the edge is being mixed, not the one in the middle.
    edge: bool,
}

/// Identifiers. Folders count up from here, three per folder.
const FOLDERS: Id = crate::widgets::Id(1 << 21);
/// The background that the user mixes, two buttons and three sliders.
const OWN: Id = crate::widgets::Id(36);
/// Two buttons.
const UNDO: Id = crate::widgets::Id(44);
const PROMPTS: Id = crate::widgets::Id(60);
const PLACE: Id = crate::widgets::Id(46);
const RECORD: Id = crate::widgets::Id(48);
const NOTICES: Id = crate::widgets::Id(49);
/// Two sliders.
const CLOSE: Id = Id(1);
/// The text box to look for settings, and the button that empties it.
const FILTER: [Id; 2] = [Id(4960), Id(4961)];
/// One for each theme, from here.
const FIRST_THEME: Id = Id(20);
const MOTION: Id = Id(25);
const SYSTEM_NOTICES: Id = Id(26);
const SHOW_HIDDEN: Id = Id(27);
const DEBUG_OVERLAY: Id = Id(28);
const SPACING: Id = Id(29);
const SMALLER: Id = Id(30);
const LARGER: Id = Id(31);
const FONT: Id = Id(32);
const FIRST_SETUP: Id = Id(33);
const STILL: Id = Id(34);
const BREATHING: Id = Id(35);
const SMOOTH: Id = Id(42);
const ADD_FOLDER: Id = Id(50);
const RESCAN: Id = Id(51);
const FIND_DUPLICATES: Id = Id(52);
const IMPORT_PHOTOS: Id = Id(53);
const IMPORT_LIGHTROOM: Id = Id(54);
const LOG: Id = crate::widgets::Id(56);
/// For each of the two, a button and the list that it opens, ten numbers apart.
const LOG_LEVELS: Id = crate::widgets::Id(4970);
/// Fonts count up from here. The first stands for the usual one.
const FONTS: Id = crate::widgets::Id(1 << 20);
/// Catalogs of Lightroom count up from here.
const LINKED: Id = crate::widgets::Id(1 << 22);
/// So do backups.
const BACKUPS: Id = crate::widgets::Id(1 << 23);
/// More of them would only be in the way.
const MOST_BACKUPS: usize = 6;
/// Four buttons.
const CLEAN_UP: Id = crate::widgets::Id(4396);
const SECOND_DISK: Id = crate::widgets::Id(4399);
const BACKUP: Id = crate::widgets::Id(70);
/// One for each of [`Tab::ALL`].
const TABS: Id = crate::widgets::Id(80);
/// Two buttons and two sliders.
const EXPORT: Id = crate::widgets::Id(84);
const EXPORT_CHANGES: Id = crate::widgets::Id(4100);
const ARRIVALS: Id = crate::widgets::Id(4101);
const SLIDES: Id = crate::widgets::Id(4102);
const MAP: Id = crate::widgets::Id(4104);
const SORT: Id = crate::widgets::Id(4105);
const ASK_CAMERAS: Id = crate::widgets::Id(4106);
/// One for each device that is known.
const CAMERAS: Id = crate::widgets::Id(1 << 25);
const MEMORY: Id = crate::widgets::Id(88);
const IMPORTS: Id = crate::widgets::Id(89);
/// One for each of [`ImportFolders::ALL`].
const IMPORT_FOLDERS: Id = crate::widgets::Id(4110);
const CONSOLIDATE: Id = crate::widgets::Id(1660);
const RESOLVE: Id = crate::widgets::Id(1661);
const MERGES: Id = crate::widgets::Id(1763);
const FORGET: Id = crate::widgets::Id(1764);
const REMEMBER: Id = crate::widgets::Id(1765);
const UPDATES: Id = crate::widgets::Id(1766);
const UPDATE: Id = crate::widgets::Id(1767);
const PASSED: Id = crate::widgets::Id(4353);
/// Followed by one for each track.
const TRACKS: Id = crate::widgets::Id(4350);
const PEOPLE: Id = crate::widgets::Id(1768);
const LIMIT: Id = crate::widgets::Id(4340);
const OLD_DATES: Id = crate::widgets::Id(4345);
const SIDE_FILES: Id = crate::widgets::Id(4346);
const DOCUMENTS: Id = crate::widgets::Id(4349);
const UNDO_SIDE_FILES: Id = crate::widgets::Id(4347);
const FACE_MODEL: Id = crate::widgets::Id(1769);
const FORGET_FACES: Id = crate::widgets::Id(1662);
/// One for each of [`FACE_MODELS`].
const CHOOSE_MODEL: Id = crate::widgets::Id(4330);
const TIMELINE: Id = crate::widgets::Id(1610);
/// One for each screen.
const SCREENS: Id = crate::widgets::Id(1670);
/// The list, and one for each card in it.
const DRAWING: Id = crate::widgets::Id(1 << 24);
/// One for each card.
const COMPUTING: Id = Id(DRAWING.0 + 1000);
const TEXTS: Id = crate::widgets::Id(1665);
const FORGET_TEXTS: Id = crate::widgets::Id(1667);
/// One for each part of `Frames`.
const FRAMES: Id = crate::widgets::Id(4370);
const SCREEN_ON: Id = crate::widgets::Id(4376);
const SCREEN_ALWAYS_ON: Id = crate::widgets::Id(4377);
const LOOKS: Id = crate::widgets::Id(1672);
const LOOK_MODEL: Id = crate::widgets::Id(1673);
const FORGET_LOOKS: Id = crate::widgets::Id(1674);
const RECOGNIZE_AGAIN: Id = crate::widgets::Id(1675);
const CHOOSE_LOOK_MODEL: Id = crate::widgets::Id(4360);

/// For downloads, rounded up.
fn megabytes(bytes: u64) -> u64 {
    bytes.div_ceil(1_000_000)
}

/// The models to choose from, each with its name, what it is like and its size. Returns the
/// one that the user now wants instead of the chosen one.
fn model_list(
    ui: &mut Widgets,
    y: &mut f32,
    [left, width, gap]: [f32; 3],
    first: Id,
    models: &[(&str, &str, u64)],
    chosen: usize,
) -> Option<usize> {
    let s = ui.scale;
    ui.label("Model", left, *y + 6.0 * s, width, 13.0, 0.85);
    *y += 20.0 * s;
    let mut wanted = None;
    for (i, &(name, note, bytes)) in models.iter().enumerate() {
        let rect = Rect::new(left, *y, width, 56.0 * s);
        let label = format!("{name}  ·  {} MB", megabytes(bytes));
        let checked = i == chosen;
        if ui.checkbox_with_note(first + i as u64, rect, &label, note, checked) && !checked {
            wanted = Some(i);
        }
        *y += rect.h + gap;
    }
    wanted
}

/// What the button says that downloads a model, or stops that.
fn download_label(news: &FaceModelNews, name: &str, from: &str) -> String {
    match news {
        FaceModelNews::Loading(share) => format!("Downloading: {:.0} %. Stop", share * 100.0),
        FaceModelNews::Failed(_) => "It was not possible. Download again".into(),
        _ => format!("Download {name} from {from}"),
    }
}

/// What the settings show besides the preferences.
pub struct Shown<'a> {
    pub progress: &'a Progress,
    /// What is in other folders than that of the library, once that is known.
    pub spread: Option<&'a Spread>,
    /// What can be undone, and done again.
    pub history: &'a [Option<String>; 2],
    /// JPEG files and `.xmp` files with old dates that can be put back.
    pub old_dates: [usize; 2],
    /// Files in the folders that cannot be shown.
    pub ignored: &'a str,
    /// `.xmp` files that the program wrote for other programs.
    pub side_files: usize,
    pub second_disk_busy: bool,
    pub cleaning: bool,
    pub gpu: &'a str,
    /// Empty until they are known.
    pub cards: &'a [Card],
    /// Whether there is triple buffering, and drawing without waiting for the screen.
    pub frame_modes: [bool; 2],
    pub importer: Option<&'a str>,
    /// For each of [`Prompt::ALL`].
    pub asked: [bool; Prompt::ALL.len()],
    /// Where the library is, if that can be changed.
    pub place: Option<&'a Path>,
    /// There was no import yet.
    pub imports_none: bool,
    /// Where imported photos go.
    pub imports: &'a Path,
    /// The speed is being recorded.
    pub recording: bool,
    /// Catalogs of Lightroom that are followed.
    pub linked: &'a [(u32, PathBuf)],
    /// Pairs of photos that may be the same picture.
    pub possible: usize,
    /// What is known about a new version of the program.
    pub update: Option<&'a Update>,
    /// There are searches that can be forgotten.
    pub searched: bool,
    /// Groups that others were merged into.
    pub merged: usize,
    pub screens: &'a [Screen],
    pub face_model: Option<&'a FaceModelNews>,
    pub text_model: Option<&'a FaceModelNews>,
    /// Photos that were read, and those of them with text.
    pub texts: [usize; 2],
    pub look_model: Option<&'a FaceModelNews>,
    /// Photos whose content was seen.
    pub looks: usize,
    /// Some were found.
    pub faces: bool,
    /// The latest first.
    pub backups: &'a [Backup],
}

impl Panel {
    pub fn new() -> Self {
        Self {
            side: SidePanel::new(Side::Right),
            ..Self::default()
        }
    }

    pub fn is_open(&self) -> bool {
        self.side.drawer.open
    }

    /// Scrolls so that the control with the keyboard focus is visible.
    pub fn reveal(&mut self, target: Rect, window: [f32; 2], scale: f32) {
        let top = self.side.insets[1] + (2.0 * TARGET + 3.0 * GAP) * scale;
        if target.y < top {
            self.side.drawer.scroll_by(target.y - top);
        } else if target.y + target.h > window[1] {
            self.side
                .drawer
                .scroll_by(target.y + target.h - window[1] + GAP * scale);
        }
    }

    pub fn draw(
        &mut self,
        ui: &mut Widgets,
        window: [f32; 2],
        preferences: &Preferences,
        snapshot: &Snapshot,
        shared: &Shown,
    ) -> Option<Change> {
        let s = ui.scale;
        let contents = self.side.begin(ui, window);
        let (panel, left, width) = (contents.panel, contents.left, contents.width);
        let mut change = None;
        let target = TARGET * s;
        let gap = GAP * s;

        let field = Rect::new(left, contents.y, width - target - gap, target);
        self.filter.draw(ui, FILTER, field, "Search Settings...");
        let words = self.filter.words();
        let searching = !words.is_empty();
        let close = Rect::new(left + width - target, contents.y, target, target);
        if ui
            .called("Close the settings")
            .icon_button(CLOSE, close, Icon::Close)
        {
            change = Some(Change::Close);
        }

        // One tab for each kind of settings, each with its own color.
        let count = Tab::ALL.len() as f32;
        let wide = (width - gap * (count - 1.0)) / count;
        for (i, tab) in Tab::ALL.into_iter().enumerate() {
            let x = left + i as f32 * (wide + gap);
            let rect = Rect::new(x, contents.y + target + gap, wide, target);
            let front = self.tab == tab && !searching;
            if tab_button(ui, TABS + i as u64, rect, tab, front) {
                self.tab = tab;
                self.filter.clear();
                self.side.drawer.scroll_by(f32::MIN);
            }
        }
        let tint = self.tab.color();
        let top = contents.y + 2.0 * (target + gap);
        let stripe = Rect::new(panel.x, top, 4.0 * s, window[1] - top);
        ui.shapes.rounded(stripe, 0.0, tint);
        ui.clip(Some(Rect::new(panel.x, top, panel.w, window[1] - top)));
        let mut y = self.side.drawer.start(top);
        // All kinds of settings are looked through at once.
        let (all, one) = (Tab::ALL, [self.tab]);
        let tabs = if searching { &all[..] } else { &one[..] };
        let mut parts = Parts::new(ui, words);
        for tab in tabs {
            let (before, start, shown) = (ui.drawn(), y, parts.shown);
            ui.label(tab.title(), left, y + 14.0 * s, width, 17.0, 1.0);
            y += 32.0 * s;
            if !searching {
                change = self.draw_steps(ui, [left, y, width], shared).or(change);
                y += target;
            }
            let page = (*tab, [left, width]);
            let own = self.draw_tab(
                ui,
                page,
                &mut y,
                &mut parts,
                (preferences, snapshot),
                shared,
            );
            change = own.or(change);
            if searching && parts.shown == shown {
                ui.back_to(&before);
                y = start;
            }
        }
        if searching && parts.shown == 0 {
            ui.label("Nothing found", left, y + target / 2.0, width, 15.0, 0.7);
            y += target;
        }
        ui.look_for(Vec::new());
        y += gap + contents.below;
        self.side.drawer.end(y, window[1]);
        ui.clip(None);
        change
    }

    /// Undo and redo. Always there, or everything below would jump with the first change.
    fn draw_steps(
        &self,
        ui: &mut Widgets,
        [left, y, width]: [f32; 3],
        shared: &Shown,
    ) -> Option<Change> {
        let (s, target, gap) = (ui.scale, TARGET * ui.scale, GAP * ui.scale);
        let mut step = None;
        let half = (width - gap) / 2.0;
        for (i, (name, what)) in ["Undo", "Redo"].into_iter().zip(shared.history).enumerate() {
            let rect = Rect::new(left + i as f32 * (half + gap), y, half, target);
            match what {
                Some(what) => {
                    if ui.choice(UNDO + i as u64, rect, name, what) {
                        step = Some(Change::Step(i == 0));
                    }
                }
                None => ui.label(name, rect.x + 14.0 * s, rect.center()[1], half, 15.0, 0.35),
            }
        }
        step
    }

    /// Each heading begins a part that can be found, see [`Parts`].
    fn draw_tab(
        &mut self,
        ui: &mut Widgets,
        (tab, [left, width]): (Tab, [f32; 2]),
        to: &mut f32,
        parts: &mut Parts,
        (preferences, snapshot): (&Preferences, &Snapshot),
        shared: &Shown,
    ) -> Option<Change> {
        let (s, target, gap) = (ui.scale, TARGET * ui.scale, GAP * ui.scale);
        let tint = tab.color();
        let mut change = None;
        let mut y = *to;
        parts.next(ui, &mut y);
        let mut heading = |ui: &mut Widgets, y: &mut f32, text: &str| {
            parts.next(ui, y);
            *y += 14.0 * s;
            let line = Rect::new(left, *y - 5.0 * s, width, s.max(1.0));
            ui.shapes.rounded(line, 0.0, alpha(tint, 0.45));
            ui.shapes
                .circle([left + 4.0 * s, *y + 10.0 * s], 4.0 * s, tint, 0.0, tint);
            ui.label(
                text,
                left + 14.0 * s,
                *y + 10.0 * s,
                width - 14.0 * s,
                13.0,
                0.8,
            );
            *y += 28.0 * s;
        };
        // What is not a preference.
        let mut step = None;
        let mut set = |edit: &dyn Fn(&mut Preferences)| {
            let mut new = preferences.clone();
            edit(&mut new);
            change = Some(Change::Preferences(new.into()));
        };

        match tab {
            Tab::Ui => {
                heading(ui, &mut y, "Photo Density");
                let note = "How densely packed the Photos in a Cloud are packed";
                ui.label(note, left, y + 2.0 * s, width, 12.0, 0.7);
                y += 14.0 * s;
                let steps = Preferences::SPACINGS;
                let now = steps.iter().position(|n| *n == preferences.spacing);
                let now = now.unwrap_or(0);
                let ends = ["Min", "Max"];
                let mut room = ends.map(|text| ui.text.width(text, 13.0 * s) + 4.0 * s);
                if width - room[0] - room[1] < 3.0 * target {
                    // The slider is more important in a tiny window.
                    room = [0.0; 2];
                } else {
                    let middle = y + target / 2.0;
                    ui.label(ends[0], left, middle, width, 13.0, 0.85);
                    let at = left + width - room[1] + 4.0 * s;
                    ui.label(ends[1], at, middle, width, 13.0, 0.85);
                }
                let slider = Rect::new(left + room[0], y, width - room[0] - room[1], target);
                let chosen = ui.slider(SPACING, slider, steps.len(), now);
                if chosen != now {
                    set(&|new| new.spacing = steps[chosen]);
                }
                y += target + gap;
                heading(ui, &mut y, "Background");
                let own = Own::from_name(&preferences.theme);
                let ready = own.or(self.own).unwrap_or(Own::like(ui.theme));
                let count = THEMES.len() + 1;
                let columns = if (width + gap) / count as f32 >= target + gap {
                    count
                } else {
                    count.div_ceil(2)
                };
                let cell = (width - gap * (columns - 1) as f32) / columns as f32;
                for i in 0..count {
                    let (row, column) = (i / columns, i % columns);
                    let rect = Rect::new(
                        left + column as f32 * (cell + gap),
                        y + row as f32 * (target + gap),
                        cell,
                        target,
                    );
                    let known = THEMES.get(i);
                    let id = if known.is_some() {
                        FIRST_THEME + i as u64
                    } else {
                        OWN
                    };
                    let (clicked, reaction) = ui.target(id, rect);
                    let (rect, _) = ui.alive(rect, reaction);
                    let theme = known.copied().unwrap_or_else(|| ready.theme());
                    let chosen =
                        known.map_or(own.is_some(), |theme| theme.name == preferences.theme);
                    let (line, color) = if chosen {
                        (3.0 * s, ui.theme.accent)
                    } else {
                        (s.max(1.0), alpha(ui.theme.ink, 0.3))
                    };
                    ui.shapes
                        .bordered(rect, 12.0 * s, theme.outside, line, color);
                    let [x, middle] = rect.center();
                    ui.shapes
                        .circle([x, middle], 11.0 * s, theme.inside, 0.0, theme.inside);
                    if known.is_none() {
                        // Three dots: there is more to choose.
                        for dot in [-6.0, 0.0, 6.0] {
                            let at = [x + dot * s, middle];
                            ui.shapes.circle(at, 2.0 * s, theme.ink, 0.0, theme.ink);
                        }
                    }
                    if clicked {
                        let name =
                            known.map_or_else(|| ready.name(), |theme| theme.name.to_owned());
                        set(&|new| new.theme = name.clone());
                    }
                }
                y += count.div_ceil(columns) as f32 * (target + gap);
                if let Some(own) = own {
                    self.own = Some(own);
                    let half = (width - gap) / 2.0;
                    for (i, name) in ["Middle", "Edge"].into_iter().enumerate() {
                        let rect = Rect::new(left + i as f32 * (half + gap), y, half, target);
                        if ui.button(OWN + 1 + i as u64, rect, None, name, self.edge == (i == 1)) {
                            self.edge = i == 1;
                        }
                    }
                    y += target + gap;
                    let which = self.edge as usize;
                    for (part, name) in ["Color", "Strength", "Brightness"].into_iter().enumerate()
                    {
                        let room = 84.0 * s;
                        ui.label(name, left, y + target / 2.0, room, 13.0, 0.85);
                        let slider = Rect::new(left + room, y, width - room, target);
                        let with = |step: usize| {
                            let mut new = own;
                            new.0[which].parts[part] = step as u8;
                            new
                        };
                        let shown = |step: usize| {
                            let mut color = with(step).0[which];
                            if part == 0 {
                                // Hues can be told apart even while the color is dark.
                                color.parts[1..].copy_from_slice(&[40, 45]);
                            }
                            color.color()
                        };
                        let now = own.0[which].parts[part] as usize;
                        let steps = Hsv::STEPS[part] as usize + 1;
                        let chosen =
                            ui.color_slider(OWN + 3 + part as u64, slider, steps, now, shown);
                        if chosen != now {
                            set(&|new| new.theme = with(chosen).name());
                        }
                        y += target + gap;
                    }
                }
                heading(ui, &mut y, "Animation");
                type Switch = fn(&mut Preferences) -> &mut bool;
                let still = preferences.still;
                let switches: [(Id, &str, &str, bool, Switch); 4] = [
                    (
                        STILL,
                        "Disable All Movement",
                        "Photos, groups and clouds stay in place",
                        still,
                        |new| &mut new.still,
                    ),
                    (
                        MOTION,
                        "Animated Movement",
                        "Photos, groups and clouds drift",
                        preferences.moves(),
                        |new| &mut new.motion,
                    ),
                    (
                        BREATHING,
                        "Animated Breathing",
                        "Everything slowly grows and shrinks a little",
                        preferences.breathes(),
                        |new| &mut new.breathing,
                    ),
                    (
                        SMOOTH,
                        "Smooth Animation",
                        "Softer edges, more frames, more power",
                        preferences.smooth,
                        |new| &mut new.smooth,
                    ),
                ];
                for (i, (id, name, note, on, switch)) in switches.into_iter().enumerate() {
                    let toggle = Rect::new(left, y, width, 56.0 * s);
                    y += toggle.h + gap;
                    // The first one decides about the next two.
                    if (1..=2).contains(&i) && still {
                        ui.disabled_toggle(toggle, name, note, false);
                    } else if ui.toggle(id, toggle, name, note, on) {
                        set(&|new| *switch(new) = !on);
                    }
                }
                let toggle = Rect::new(left, y, width, target);
                if ui.toggle(TIMELINE, toggle, "Timeline", "", self.timeline) {
                    set(&|new| new.timeline = Some(!self.timeline));
                }
                y += toggle.h + gap;
                heading(ui, &mut y, "Font");
                let usual = "Usual font of the system";
                let font = &preferences.font;
                let shown = if font.is_empty() { usual } else { font };
                let button = Rect::new(left, y, width, target);
                if ui.button(FONT, button, None, shown, self.fonts) {
                    self.fonts = !self.fonts;
                }
                y += target + gap;
                if self.fonts {
                    let families = ui.text.families().to_vec();
                    let all = std::iter::once("").chain(families.iter().map(String::as_str));
                    for (i, name) in all.enumerate() {
                        let row = Rect::new(left, y, width, target);
                        y += target + 2.0 * s;
                        let label = if name.is_empty() { usual } else { name };
                        if ui.button(FONTS + i as u64, row, None, label, name == font) {
                            set(&|new| new.font = name.to_owned());
                        }
                    }
                    y += gap;
                }
            }
            Tab::System => {
                let toggle = Rect::new(left, y, width, target);
                let notices = preferences.notices;
                if ui.toggle(NOTICES, toggle, "Notifications", "", notices) {
                    set(&|new| new.notices = !notices);
                }
                y += toggle.h + gap;
                // Phones have no way to show them yet.
                if !cfg!(any(target_os = "android", target_os = "ios")) {
                    let note = "Use notifications when Memories is in the background";
                    let toggle = Rect::new(left, y, width, ui.toggle_height(note, width));
                    let on = preferences.system_notices;
                    if !notices {
                        ui.disabled_toggle(toggle, "System notifications", note, false);
                    } else if ui.toggle(SYSTEM_NOTICES, toggle, "System notifications", note, on) {
                        set(&|new| new.system_notices = !on);
                    }
                    y += toggle.h + gap;
                }
                let toggle = Rect::new(left, y, width, 56.0 * s);
                let note = match cfg!(any(target_os = "android", target_os = "ios")) {
                    true => "During long work, which can stop when it goes off",
                    false => "During long work, such as an import",
                };
                let (on, always) = (preferences.screen_on, preferences.screen_always_on);
                let name = "Keep the screen on";
                if always {
                    ui.disabled_toggle(toggle, name, note, true);
                } else if ui.toggle(SCREEN_ON, toggle, name, note, on) {
                    set(&|new| new.screen_on = !on);
                }
                y += toggle.h + gap;
                let toggle = Rect::new(left, y, width, 56.0 * s);
                let (name, note) = ("Always keep the screen on", "While Memories is visible");
                if ui.toggle(SCREEN_ALWAYS_ON, toggle, name, note, always) {
                    set(&|new| {
                        new.screen_always_on = !always;
                        // It is part of it, and stays on after it.
                        new.screen_on |= !always;
                    });
                }
                y += toggle.h + gap;
                heading(ui, &mut y, "Ask me before");
                for (i, prompt) in Prompt::ALL.into_iter().enumerate() {
                    let toggle = Rect::new(left, y, width, 56.0 * s);
                    let ([name, note], on) = (prompt.texts(), shared.asked[i]);
                    if ui.toggle(PROMPTS + i as u64, toggle, name, note, on) {
                        step = Some(Change::Ask(prompt, !on));
                    }
                    y += toggle.h + gap;
                }
                let silenced = preferences.silenced.len();
                if silenced > 0 {
                    let show = Rect::new(left, y, width, target);
                    let label = format!("Show {silenced} hidden notifications again");
                    let label = match silenced {
                        1 => "Show hidden notification again",
                        _ => &label,
                    };
                    if ui.button(SHOW_HIDDEN, show, None, label, false) {
                        set(&|new| new.silenced.clear());
                    }
                    y += target + gap;
                }
                heading(ui, &mut y, "Largest thumbnail");
                let max = preferences.settings.max_thumb;
                let sizes: Vec<ThumbSize> =
                    ThumbSize::MAX.ladder().filter(|s| s.px() >= 128).collect();
                let current = sizes.iter().position(|size| *size == max).unwrap_or(0);
                let minus = Rect::new(left, y, target, target);
                let plus = Rect::new(left + width - target, y, target, target);
                let text = format!("{} px", max.px());
                let middle = left + (width - ui.text.width(&text, 16.0 * s)) / 2.0;
                ui.label(&text, middle, y + target / 2.0, width, 16.0, 1.0);
                if ui
                    .called("Smaller")
                    .icon_button(SMALLER, minus, Icon::Minus)
                    && current > 0
                {
                    set(&|new| new.settings.max_thumb = sizes[current - 1]);
                }
                if ui.called("Larger").icon_button(LARGER, plus, Icon::Plus)
                    && current + 1 < sizes.len()
                {
                    set(&|new| new.settings.max_thumb = sizes[current + 1]);
                }
                y += target + gap;

                heading(ui, &mut y, "Memory for opened photos");
                let note = "On the graphics card. More of them open again at once";
                ui.label(note, left, y + 2.0 * s, width, 12.0, 0.7);
                y += 14.0 * s;
                let steps = Settings::PHOTO_MEMORY;
                let memory = preferences.settings.photo_memory;
                let now = steps.iter().position(|n| *n == memory).unwrap_or(0);
                let text = match memory {
                    0 => "Automatic".to_owned(),
                    some if some < 1024 => format!("{some} MB"),
                    some => format!("{} GB", some / 1024),
                };
                let chosen = labeled_slider(ui, MEMORY, [left, y, width], &text, steps.len(), now);
                if chosen != now {
                    set(&|new| new.settings.photo_memory = steps[chosen]);
                }
                y += target + gap;

                if !shared.cards.is_empty() {
                    heading(ui, &mut y, "Graphics cards");
                    let real: Vec<&Card> = shared.cards.iter().filter(|c| !c.software).collect();
                    // Without any, only the processor can draw.
                    let choices = match real.is_empty() {
                        true => shared.cards.iter().collect(),
                        false => real.clone(),
                    };
                    let key = &preferences.drawing_gpu;
                    let own = choices.iter().find(|card| card.key == *key);
                    let label = match own {
                        Some(card) => card.name.clone(),
                        None if key.is_empty() => format!("Automatic: {}", shared.gpu),
                        None => format!("Not connected. Drawn by {}", shared.gpu),
                    };
                    ui.label("UI drawing", left, y + 8.0 * s, width, 13.0, 0.85);
                    y += 22.0 * s;
                    let arrow = [Icon::Down, Icon::Up][self.cards as usize];
                    let button = Rect::new(left, y, width, target);
                    if ui.button(DRAWING, button, Some(arrow), &label, self.cards) {
                        self.cards = !self.cards;
                    }
                    y += target + gap;
                    if self.cards {
                        let automatic = ("", "Automatic: the fastest one");
                        let all = choices.iter().map(|c| (c.key.as_str(), c.name.as_str()));
                        for (i, (key, name)) in std::iter::once(automatic).chain(all).enumerate() {
                            let row = Rect::new(left, y, width, target);
                            y += target + 2.0 * s;
                            let chosen = *key == preferences.drawing_gpu;
                            let id = DRAWING + 1 + i as u64;
                            if ui.button(id, row, None, name, chosen) {
                                self.cards = false;
                                if !chosen {
                                    step = Some(Change::DrawWith((*key).to_owned()));
                                }
                            }
                        }
                        let note = "Another one is used after Memories has started again";
                        ui.label(note, left, y + 6.0 * s, width, 12.0, 0.7);
                        y += 24.0 * s;
                    }
                    ui.label(
                        "GPU accelerated compute",
                        left,
                        y + 8.0 * s,
                        width,
                        13.0,
                        0.85,
                    );
                    y += 22.0 * s;
                    for (i, card) in real.iter().enumerate() {
                        let toggle = Rect::new(left, y, width, target);
                        y += toggle.h + gap;
                        let on = !preferences.spared_gpus.contains(&card.key);
                        if ui.toggle(COMPUTING + i as u64, toggle, &card.name, "", on) {
                            set(&|new| match on {
                                true => new.spared_gpus.push(card.key.clone()),
                                false => new.spared_gpus.retain(|key| *key != card.key),
                            });
                        }
                    }
                    let toggle = Rect::new(left, y, width, 56.0 * s);
                    let note = "The processor does what no graphics card can. Always on";
                    ui.disabled_toggle(toggle, "Software fallback", note, true);
                    y += toggle.h + gap;
                }

                heading(ui, &mut y, "Frames");
                let frames = preferences.frames;
                let [can_triple, can_tear] = shared.frame_modes;
                let vsync = frames.vsync || !can_tear;
                let triple = vsync && can_triple;
                let waits = !(triple && frames.triple);
                type Part = fn(&mut Preferences) -> &mut bool;
                let parts: [(&str, bool, bool, Part); 3] = [
                    ("VSync", vsync, can_tear, |new| &mut new.frames.vsync),
                    ("Triple buffering", !waits, triple, |new| {
                        &mut new.frames.triple
                    }),
                    ("Low latency", frames.low_latency && waits, waits, |new| {
                        &mut new.frames.low_latency
                    }),
                ];
                for (i, (name, on, usable, part)) in parts.into_iter().enumerate() {
                    let toggle = Rect::new(left, y, width, target);
                    y += toggle.h + gap;
                    if !usable {
                        ui.disabled_toggle(toggle, name, "", on);
                    } else if ui.toggle(FRAMES + i as u64, toggle, name, "", on) {
                        set(&|new| *part(new) = !on);
                    }
                }

                {
                    heading(ui, &mut y, "New Versions");
                    let toggle = Rect::new(left, y, width, 56.0 * s);
                    let note = "Then the app does not check for updates by itself";
                    if ui.toggle(UPDATES, toggle, NOT_LATER, note, !preferences.updates) {
                        let mut new = preferences.clone();
                        new.updates = !new.updates;
                        change = Some(Change::Preferences(new.into()));
                    }
                    y += toggle.h + gap;
                    if let Some(Update::Found(found)) = &shared.update {
                        let toggle = Rect::new(left, y, width, 56.0 * s);
                        let note = format!("Memories {}", found.version);
                        let on = preferences.passed_version == found.version;
                        if ui.toggle(PASSED, toggle, NOT_THIS, &note, on) {
                            let mut new = preferences.clone();
                            new.passed_version = match on {
                                true => String::new(),
                                false => found.version.clone(),
                            };
                            change = Some(Change::Preferences(new.into()));
                        }
                        y += toggle.h + gap;
                    }
                    let wide = (width - 2.0 * gap) / 3.0;
                    for (i, track) in Track::ALL.into_iter().enumerate() {
                        let rect = Rect::new(left + i as f32 * (wide + gap), y, wide, target);
                        let now = track == preferences.track;
                        if ui.button(TRACKS + i as u64, rect, None, track.name(), now) && !now {
                            let mut new = preferences.clone();
                            new.track = track;
                            change = Some(Change::Preferences(new.into()));
                        }
                    }
                    y += target + gap;
                    let note = match preferences.track {
                        Track::Release => "Tested versions only",
                        Track::Beta => "Also versions on the way to a release, not tested",
                        Track::Alpha => "Also every change, from GitHub's page, not tested",
                    };
                    ui.label(note, left, y + 6.0 * s, width, 12.0, 0.6);
                    y += 20.0 * s + gap;
                    let (label, main) = match shared.update {
                        None => ("Manually Check".into(), false),
                        Some(Update::Latest) => (
                            "You are running the latest version. Check again?".into(),
                            false,
                        ),
                        Some(Update::NoAlphas) => {
                            ("There are no alpha builds now. Check again?".into(), false)
                        }
                        Some(Update::Found(new)) if new.page.is_some() => {
                            let label = match new.is_alpha() {
                                true => format!("Open Memories {} on GitHub", new.version),
                                false => format!("Open the page of Memories {}", new.version),
                            };
                            (label, true)
                        }
                        Some(Update::Found(new)) if new.file.is_some() => {
                            (format!("Install Memories {}", new.version), true)
                        }
                        Some(Update::Found(new)) => {
                            let text = "is there, but not for this computer yet";
                            (format!("Memories {} {text}", new.version), false)
                        }
                        Some(Update::Loading(share)) => {
                            (format!("Downloading: {:.0} %. Stop", share * 100.0), false)
                        }
                        Some(Update::Ready(version)) if cfg!(target_os = "android") => {
                            (format!("Install Memories {version}"), true)
                        }
                        Some(Update::Ready(version)) => {
                            (format!("Start again with Memories {version}"), true)
                        }
                        Some(Update::Stopped) => ("Stopped. Look again".into(), false),
                        Some(Update::Failed(_)) => {
                            ("It was not possible. Look again".into(), false)
                        }
                    };
                    let rect = Rect::new(left, y, width, target);
                    if ui.button(UPDATE, rect, None, &label, main) {
                        change = Some(Change::Update);
                    }
                    y += target + gap;
                }

                // One alone is always all of it.
                if shared.screens.len() > 1 {
                    heading(ui, &mut y, "Full screen on several screens");
                    for (i, screen) in shared.screens.iter().enumerate() {
                        let toggle = Rect::new(left, y, width, 56.0 * s);
                        let on = preferences.screens.contains(&screen.name);
                        let name = format!("Screen {}", i + 1);
                        if ui.toggle(SCREENS + i as u64, toggle, &name, &screen.label, on) {
                            let mut new = preferences.clone();
                            match on {
                                true => new.screens.retain(|other| *other != screen.name),
                                false => new.screens.push(screen.name.clone()),
                            }
                            change = Some(Change::Preferences(new.into()));
                        }
                        y += toggle.h + gap;
                    }
                    let known = |screen: &&Screen| preferences.screens.contains(&screen.name);
                    let text = match shared.screens.iter().filter(known).count() {
                        0 | 1 => "Turn on two or more. Each window uses one screen now",
                        _ => "F11 shows one picture on all of them",
                    };
                    ui.label(text, left, y + 6.0 * s, width, 12.0, 0.7);
                    y += 24.0 * s;
                }

                heading(ui, &mut y, "This computer");
                let mut lines = vec![format!("Drawn by {}", shared.gpu)];
                lines.extend(shared.importer.map(str::to_owned));
                lines.push(format!("Memories {}", crate::version()));
                lines.push(format!(
                    "Catalog format {}",
                    memories_engine::CATALOG_FORMAT
                ));
                for line in lines {
                    ui.label(&line, left, y + 10.0 * s, width, 14.0, 0.85);
                    y += 24.0 * s;
                }
                heading(ui, &mut y, "Debug");
                let setup = Rect::new(left, y, width, target);
                if ui.button(FIRST_SETUP, setup, None, "Show first-time setup", false) {
                    change = Some(Change::Setup);
                }
                y += target + gap;
                let toggle = Rect::new(left, y, width, 56.0 * s);
                let note = "Memory, threads, GPUs and disks";
                if ui.toggle(DEBUG_OVERLAY, toggle, "Debug overlay", note, self.overlay) {
                    change = Some(Change::Overlay(!self.overlay));
                }
                y += toggle.h + gap;
                let toggle = Rect::new(left, y, width, 56.0 * s);
                let note = "Turned off, it saves a file for developers";
                if ui.toggle(RECORD, toggle, "Record the speed", note, shared.recording) {
                    change = Some(Change::Record);
                }
                y += toggle.h + gap;
                let levels = memories_log::levels();
                let mut chosen = levels;
                let rows = [
                    ("Console Logging", &mut chosen.console),
                    ("Log to a file", &mut chosen.file),
                ];
                for (i, (name, level)) in rows.into_iter().enumerate() {
                    let on = *level != LevelFilter::Off;
                    if on {
                        self.log_levels[i] = Some(*level);
                    }
                    // What it was before it was turned off.
                    let usual = self.log_levels[i].unwrap_or(LevelFilter::Info);
                    let list = 116.0 * s;
                    let toggle = Rect::new(left, y, width - list - gap, target);
                    if ui.toggle(LOG + i as u64, toggle, name, "", on) {
                        *level = if on { LevelFilter::Off } else { usual };
                    }
                    let first = LOG_LEVELS + 10 * i as u64;
                    let open = on && self.log_lists[i];
                    let button = Rect::new(left + width - list, y, list, target);
                    y += target + gap;
                    if !on {
                        ui.blocked_button(button, level_name(usual));
                    } else {
                        let arrow = [Icon::Down, Icon::Up][open as usize];
                        if ui.button(first, button, Some(arrow), level_name(usual), open) {
                            self.log_lists[i] = !open;
                        }
                    }
                    if open {
                        let all = memories_log::ALL.into_iter();
                        let all = all.filter(|other| *other != LevelFilter::Off);
                        for (row, other) in all.enumerate() {
                            let rect = Rect::new(left, y, width, target);
                            y += target + 2.0 * s;
                            let id = first + 1 + row as u64;
                            if ui.button(id, rect, None, level_name(other), other == usual) {
                                *level = other;
                                self.log_lists[i] = false;
                            }
                        }
                        y += gap;
                    }
                }
                if chosen != levels {
                    change = Some(Change::Log(chosen));
                }
                if let Some(path) = memories_log::path() {
                    let text = path.display().to_string();
                    ui.label(&text, left, y + 10.0 * s, width, 12.0, 0.7);
                    y += 24.0 * s;
                }
            }
            Tab::Library => {
                heading(ui, &mut y, "Recognition");
                let toggle = Rect::new(left, y, width, LONG_NOTE * s);
                let (name, note) = (
                    "Facial Recognition",
                    "Using a local model that NEVER sends anything to the internet",
                );
                if ui.toggle(PEOPLE, toggle, name, note, preferences.people) {
                    let mut new = preferences.clone();
                    new.people = true;
                    change = Some(match preferences.people {
                        // Asks what happens to what was found.
                        true => Change::ForgetFaces,
                        false => Change::Preferences(new.into()),
                    });
                }
                y += toggle.h + gap;
                if preferences.people {
                    let steps = Preferences::LIMITS;
                    for (i, (name, now)) in [
                        ("Processor", preferences.processor_limit),
                        ("Graphics", preferences.card_limit),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let text = match now {
                            100 => format!("{name}: all"),
                            some => format!("{name}: {some} %"),
                        };
                        let at = steps.iter().position(|step| *step == now).unwrap_or(0);
                        let place = [left, y, width];
                        let id = LIMIT + i as u64;
                        let chosen = labeled_slider(ui, id, place, &text, steps.len(), at);
                        if chosen != at {
                            let mut new = preferences.clone();
                            match i {
                                0 => new.processor_limit = steps[chosen],
                                _ => new.card_limit = steps[chosen],
                            }
                            change = Some(Change::Preferences(new.into()));
                        }
                        y += target + gap;
                    }
                    let own = face_model(&preferences.face_model);
                    let models = FACE_MODELS.map(|m| (m.name, m.note, m.bytes));
                    let chosen = FACE_MODELS.iter().position(|m| m.id == own.id).unwrap_or(0);
                    let column = [left, width, gap];
                    if let Some(i) = model_list(ui, &mut y, column, CHOOSE_MODEL, &models, chosen) {
                        let mut new = preferences.clone();
                        new.face_model = FACE_MODELS[i].id.into();
                        change = Some(Change::Preferences(new.into()));
                    }
                    let rect = Rect::new(left, y, width, target);
                    let ready = matches!(shared.face_model, Some(FaceModelNews::Ready));
                    let label = match &shared.face_model {
                        Some(FaceModelNews::Ready) => "People…".into(),
                        Some(news) => {
                            let from = own.address.split('/').nth(2).unwrap_or_default();
                            let from = match from.ends_with("githubusercontent.com") {
                                true => "GitHub",
                                false => from,
                            };
                            download_label(news, own.name, from)
                        }
                        None => "Loading the model…".into(),
                    };
                    let waits = shared.face_model.is_none();
                    let main =
                        !waits && !matches!(shared.face_model, Some(FaceModelNews::Loading(_)));
                    if waits {
                        ui.blocked_button(rect, &label);
                    } else if ui.button(FACE_MODEL, rect, None, &label, main) {
                        change = Some(match ready {
                            true => Change::People,
                            false => Change::FaceModel,
                        });
                    }
                    y += target + gap;
                }
                if shared.faces {
                    let rect = Rect::new(left, y, width, target);
                    if ui.button(FORGET_FACES, rect, None, "Delete facial data…", false) {
                        change = Some(Change::ForgetFaces);
                    }
                    y += target + gap;
                }
                if shared.old_dates != [0, 0] {
                    let rect = Rect::new(left, y, width, target);
                    if ui.button(OLD_DATES, rect, None, "Put old dates back…", false) {
                        change = Some(Change::RestoreDates);
                    }
                    y += target + gap;
                }
                let toggle = Rect::new(left, y, width, LONG_NOTE * s);
                let name = "Text Recognition";
                let note = "To search for words in photos. NEVER sends anything to the internet";
                if ui.toggle(TEXTS, toggle, name, note, preferences.texts) {
                    let mut new = preferences.clone();
                    new.texts = !new.texts;
                    change = Some(Change::Preferences(new.into()));
                }
                y += toggle.h + gap;
                let [read, written] = shared.texts;
                let counts = match read {
                    0 => "Nothing is read yet. It begins when nothing else is to do".into(),
                    _ => format!("Text in {written} of {read} photos that were read"),
                };
                if preferences.texts {
                    let line = match shared.text_model {
                        Some(FaceModelNews::Ready) => counts,
                        Some(FaceModelNews::Failed(_)) => "The model cannot be used".into(),
                        _ => "Loading the model…".into(),
                    };
                    ui.label(&line, left, y + 10.0 * s, width, 12.0, 0.7);
                    y += 28.0 * s;
                }
                if read > 0 {
                    let rect = Rect::new(left, y, width, target);
                    if ui.button(
                        FORGET_TEXTS,
                        rect,
                        None,
                        "Delete the text of all photos…",
                        false,
                    ) {
                        change = Some(Change::ForgetTexts);
                    }
                    y += target + gap;
                }
                let name = "Search by content";
                let note = "Scene awareness to search for things like: shows:beach shows:dog \
                            shows:cat etc... NEVER sends anything to the internet.";
                let toggle = Rect::new(left, y, width, ui.toggle_height(note, width));
                if ui.toggle(LOOKS, toggle, name, note, preferences.looks) {
                    let mut new = preferences.clone();
                    new.looks = !new.looks;
                    change = Some(Change::Preferences(new.into()));
                }
                y += toggle.h + gap;
                if preferences.looks {
                    let all = &memories_engine::LOOK_MODELS;
                    let own = all.iter().position(|m| m.id == preferences.look_model);
                    let chosen = own.unwrap_or(0);
                    let own = &all[chosen];
                    let models: Vec<_> = all.iter().map(|m| (m.name, m.note, m.bytes())).collect();
                    let column = [left, width, gap];
                    let first = CHOOSE_LOOK_MODEL;
                    if let Some(i) = model_list(ui, &mut y, column, first, &models, chosen) {
                        let mut new = preferences.clone();
                        new.look_model = all[i].id.into();
                        change = Some(Change::Preferences(new.into()));
                    }
                    let rect = Rect::new(left, y, width, target);
                    match shared.look_model {
                        Some(FaceModelNews::Ready) => {
                            let line = format!("{} photos seen", shared.looks);
                            ui.label(&line, left, y + 10.0 * s, width, 12.0, 0.7);
                        }
                        None => ui.blocked_button(rect, "Loading the model…"),
                        Some(news) => {
                            let label = download_label(news, own.name, "huggingface.co");
                            let main = !matches!(news, FaceModelNews::Loading(_));
                            if ui.button(LOOK_MODEL, rect, None, &label, main) {
                                change = Some(Change::LookModel);
                            }
                        }
                    }
                    y += target + gap;
                }
                if shared.looks > 0 {
                    let rect = Rect::new(left, y, width, target);
                    let label = "Delete what was seen in photos…";
                    if ui.button(FORGET_LOOKS, rect, None, label, false) {
                        change = Some(Change::ForgetLooks);
                    }
                    y += target + gap;
                }
                if preferences.people || preferences.texts || preferences.looks {
                    let rect = Rect::new(left, y, width, target);
                    let label = "Look at all photos again…";
                    if ui.button(RECOGNIZE_AGAIN, rect, None, label, false) {
                        change = Some(Change::RecognizeAgain);
                    }
                    y += target + gap;
                }
                heading(ui, &mut y, "Photos");
                let mut lines = vec![format!("{} photos", snapshot.photos.len())];
                if shared.progress.failed > 0 {
                    lines.push(format!("{} could not be read", shared.progress.failed));
                }
                for line in lines {
                    ui.label(&line, left, y + 10.0 * s, width, 14.0, 0.85);
                    y += 24.0 * s;
                }
                if let Some(place) = shared.place {
                    heading(ui, &mut y, "Place of the library");
                    let button = 104.0 * s;
                    let middle = y + target / 2.0;
                    let note = "Groups, stars, tags and thumbnails, not your photos";
                    let room = width - button - gap;
                    ui.two_lines(left, middle, room, &place.display().to_string(), note);
                    let rect = Rect::new(left + width - button, y, button, target);
                    if ui.button(PLACE, rect, None, "Change…", false) {
                        change = Some(Change::Place);
                    }
                    y += target + gap;
                }
                heading(ui, &mut y, "Folders");
                for (i, folder) in snapshot.folders.iter().enumerate() {
                    let id = FOLDERS + 3 * i as u64;
                    let row = 56.0 * s;
                    let toggle = Rect::new(left, y, width - target - gap, row);
                    let name = folder.path.file_name();
                    let name = name.map_or_else(
                        || folder.path.display().to_string(),
                        |name| name.to_string_lossy().into_owned(),
                    );
                    let note = if folder.offline {
                        "Not connected".to_owned()
                    } else {
                        folder.path.display().to_string()
                    };
                    if ui.toggle(id, toggle, &name, &note, folder.enabled) {
                        change = Some(Change::EnableFolder(folder.id, !folder.enabled));
                    }
                    let remove = Rect::new(
                        left + width - target,
                        y + (row - target) / 2.0,
                        target,
                        target,
                    );
                    if ui
                        .called("Remove this folder from the library")
                        .icon_button(id + 1, remove, Icon::Close)
                    {
                        change = Some(Change::ForgetFolder(folder.id));
                    }
                    y += row + gap;
                    if folder.offline {
                        let find = Rect::new(left, y, width, target);
                        if ui.button(id + 2, find, None, "Find folder", false) {
                            change = Some(Change::FindFolder(folder.id));
                        }
                        y += target + gap;
                    }
                }
                if !shared.ignored.is_empty() {
                    ui.label(shared.ignored, left, y + 10.0 * s, width, 12.0, 0.7);
                    y += 28.0 * s;
                }
                let toggle = Rect::new(left, y, width, 56.0 * s);
                let note = "Each one as a picture of its first page";
                let on = preferences.documents;
                if ui.toggle(DOCUMENTS, toggle, "PDF Files Among Photos", note, on) {
                    let mut new = preferences.clone();
                    new.documents = !on;
                    change = Some(Change::Preferences(new.into()));
                }
                y += toggle.h + gap;
                let half = (width - gap) / 2.0;
                let add = Rect::new(left, y, half, target);
                if ui.button(ADD_FOLDER, add, Some(Icon::AddFolder), "Add folder", false) {
                    change = Some(Change::AddFolder);
                }
                let rescan = Rect::new(left + half + gap, y, half, target);
                if ui.button(RESCAN, rescan, Some(Icon::Rescan), "Refresh library", false) {
                    change = Some(Change::Rescan);
                }
                y += target + gap;
                // Phones keep all photos in one place already.
                if !cfg!(any(target_os = "android", target_os = "ios")) {
                    let import = Rect::new(left, y, width, target);
                    if ui.button(
                        IMPORT_PHOTOS,
                        import,
                        None,
                        "Import photos into the library",
                        false,
                    ) {
                        change = Some(Change::Import);
                    }
                    y += target + gap;
                    let rect = Rect::new(left, y, width, target);
                    if ui.button(SORT, rect, None, "Sort photos quickly", false) {
                        change = Some(Change::Sort);
                    }
                    y += target + gap;
                    let rect = Rect::new(left, y, width, target);
                    if ui.button(MAP, rect, None, "Photos on the map", false) {
                        change = Some(Change::Map);
                    }
                    y += target + gap;
                    if !shared.imports_none {
                        let rect = Rect::new(left, y, width, target);
                        if ui.button(ARRIVALS, rect, None, "What came with each import", false) {
                            change = Some(Change::Arrivals);
                        }
                        y += target + gap;
                    }
                    let import = Rect::new(left, y, width, target);
                    if ui.button(
                        IMPORT_LIGHTROOM,
                        import,
                        None,
                        "Import from Lightroom",
                        false,
                    ) {
                        change = Some(Change::Lightroom);
                    }
                    y += target + gap;
                    let rect = Rect::new(left, y, width, target);
                    if ui.button(SIDE_FILES, rect, None, "Export to .xmp files…", false) {
                        change = Some(Change::WriteSideFiles);
                    }
                    y += target + gap;
                    if shared.side_files > 0 {
                        let rect = Rect::new(left, y, width, target);
                        if ui.button(UNDO_SIDE_FILES, rect, None, "Undo .xmp files…", false) {
                            change = Some(Change::UndoSideFiles);
                        }
                        y += target + gap;
                    }
                }
                if !cfg!(any(target_os = "android", target_os = "ios")) {
                    let places = preferences.slides.places.len();
                    if places > 0 {
                        let rect = Rect::new(left, y, width, target);
                        let label = match places {
                            1 => "Start the remembered slideshow".to_owned(),
                            _ => format!("Start the {places} remembered slideshows"),
                        };
                        if ui.button(SLIDES + 1, rect, None, &label, false) {
                            change = Some(Change::StartSlides);
                        }
                        y += target + gap;
                    }
                    let note = "Groups, windows and screens";
                    let at = [left, y, width];
                    let texts = ["Remember slideshows", note];
                    if row_button(ui, SLIDES, at, texts, "Remember") {
                        change = Some(Change::KeepSlides);
                    }
                    y += target + gap;
                }
                if !cfg!(any(target_os = "android", target_os = "ios")) {
                    let toggle = Rect::new(left, y, width, 56.0 * s);
                    let label = "Offer to import";
                    let note = "From connected cameras and cards";
                    if ui.toggle(ASK_CAMERAS, toggle, label, note, preferences.ask_cameras) {
                        let mut new = preferences.clone();
                        new.ask_cameras = !new.ask_cameras;
                        change = Some(Change::Preferences(new.into()));
                    }
                    y += toggle.h + gap;
                    for (i, rule) in preferences.cameras.iter().enumerate() {
                        let what = match rule.always {
                            true => "New photos are always imported",
                            false => "Ignored",
                        };
                        let (id, at) = (CAMERAS + i as u64, [left, y, width]);
                        if row_button(ui, id, at, [&rule.name, what], "Forget") {
                            let mut new = preferences.clone();
                            new.cameras.remove(i);
                            change = Some(Change::Preferences(new.into()));
                        }
                        y += target + gap;
                    }
                }
                for (i, (catalog, path)) in shared.linked.iter().enumerate() {
                    let button = 104.0 * s;
                    let name = path.file_stem().unwrap_or_default().to_string_lossy();
                    let label = format!("Linked with {name}");
                    let (middle, room) = (y + target / 2.0, width - button - gap);
                    ui.two_lines(left, middle, room, &label, &path.display().to_string());
                    let rect = Rect::new(left + width - button, y, button, target);
                    if ui.button(LINKED + i as u64, rect, None, "Unlink", false) {
                        change = Some(Change::Unlink(*catalog));
                    }
                    y += target + gap;
                }
                let toggle = Rect::new(left, y, width, 56.0 * s);
                let (name, note) = (
                    "Remember my searches",
                    "To suggest them. They stay in your library",
                );
                if ui.toggle(REMEMBER, toggle, name, note, preferences.habits) {
                    let mut new = preferences.clone();
                    new.habits = !new.habits;
                    change = Some(Change::Preferences(new.into()));
                }
                y += toggle.h + gap;
                if shared.searched {
                    let forget = Rect::new(left, y, width, target);
                    if ui.button(FORGET, forget, None, "Forget my searches", false) {
                        change = Some(Change::ForgetSearches);
                    }
                    y += target + gap;
                }
                let find = Rect::new(left, y, width, target);
                if ui.button(FIND_DUPLICATES, find, None, "Find duplicates", false) {
                    change = Some(Change::FindDuplicates);
                }
                y += target + gap;
                let label = match shared.cleaning {
                    true => "Stop looking for photos to clean up",
                    false => "Clean up…",
                };
                let rect = Rect::new(left, y, width, target);
                if ui.button(CLEAN_UP, rect, None, label, false) {
                    change = Some(Change::CleanUp);
                }
                y += target + gap;
                if shared.possible > 0 {
                    let rect = Rect::new(left, y, width, target);
                    let label = format!("Possible duplicates: {}…", shared.possible);
                    if ui.button(RESOLVE, rect, None, &label, false) {
                        change = Some(Change::Resolve);
                    }
                    y += target + gap;
                }
                if shared.merged > 0 {
                    let rect = Rect::new(left, y, width, target);
                    let label = format!("Merged groups: {}…", shared.merged);
                    if ui.button(MERGES, rect, None, &label, false) {
                        change = Some(Change::Merges);
                    }
                    y += target + gap;
                }

                if !cfg!(any(target_os = "android", target_os = "ios")) {
                    let path = shared.imports.display().to_string();
                    let note = "Where imported photos are copied to";
                    if row_button(ui, IMPORTS, [left, y, width], [&path, note], "Change…") {
                        change = Some(Change::PickImports);
                    }
                    y += target + gap;
                    let text = "Folders in it for photos of cameras, and for single files";
                    ui.label(text, left, y + 8.0 * s, width, 13.0, 0.85);
                    y += 22.0 * s;
                    for (i, folders) in ImportFolders::ALL.into_iter().enumerate() {
                        let rect = Rect::new(left, y, width, 52.0 * s);
                        let ([name, example], on) =
                            (folders.texts(), preferences.folders == folders);
                        let id = IMPORT_FOLDERS + i as u64;
                        if ui.checkbox_with_note(id, rect, name, example, on) && !on {
                            let mut new = preferences.clone();
                            new.folders = folders;
                            change = Some(Change::Preferences(new.into()));
                        }
                        y += rect.h + 2.0 * s;
                    }
                    let text = "Imported folders and files keep their names";
                    ui.label(text, left, y + 8.0 * s, width, 12.0, 0.7);
                    y += 28.0 * s;
                    let rect = Rect::new(left, y, width, target);
                    let label = "Consolidate Library";
                    let (note, possible) = outside_text(shared);
                    if !possible {
                        ui.blocked_choice(rect, label, &note);
                    } else if ui.choice(CONSOLIDATE, rect, label, &note) {
                        change = Some(Change::Consolidate);
                    }
                    y += target + gap;
                }
                heading(ui, &mut y, "Backup");
                let last = shared.backups.iter().find(|b| b.reason == Reason::Usual);
                let text = last.map_or("No backup yet".into(), |last| {
                    format!("Last one {}", ago(last.made.elapsed().unwrap_or_default()))
                });
                let note = "Daily, without the photos themselves";
                ui.two_lines(left, y + target / 2.0, width, &text, note);
                y += target + gap;
                let desktop = !cfg!(any(target_os = "android", target_os = "ios"));
                let wide = if desktop { half } else { width };
                let now = Rect::new(left, y, wide, target);
                if ui.button(BACKUP, now, None, "Back up now", false) {
                    change = Some(Change::BackUp);
                }
                if desktop {
                    let file = Rect::new(left + half + gap, y, half, target);
                    if ui.button(BACKUP + 1, file, None, "Restore from a file", false) {
                        change = Some(Change::PickBackup);
                    }
                    y += target + gap;
                    let label = "Also into another folder";
                    let button = 104.0 * s;
                    let second = preferences.backup.as_ref();
                    let note = second.map_or("Best on another disk".into(), |path| {
                        path.display().to_string()
                    });
                    let (middle, room) = (y + target / 2.0, width - button - gap);
                    ui.two_lines(left, middle, room, label, &note);
                    let rect = Rect::new(left + width - button, y, button, target);
                    let name = if second.is_some() {
                        "Stop"
                    } else {
                        "Choose…"
                    };
                    if ui.button(BACKUP + 2, rect, None, name, false) {
                        change = Some(Change::BackupFolder(second.is_none()));
                    }
                    y += target + gap;
                    let busy = shared.second_disk_busy;
                    let label = match busy {
                        true => "Stop the work on the second disk",
                        false => "Check photos on a second disk…",
                    };
                    let rect = Rect::new(left, y, width, target);
                    if ui.button(SECOND_DISK, rect, None, label, false) {
                        change = Some(Change::SecondDisk(!busy));
                    }
                }
                y += target + gap;
                for (i, backup) in shared.backups.iter().take(MOST_BACKUPS).enumerate() {
                    let button = 104.0 * s;
                    let note = match backup.reason {
                        Reason::Usual => "",
                        Reason::Upgrade => "Before a new version",
                        Reason::Restore => "Before you went back to another one",
                        Reason::Merge => "Before you changed merged groups",
                    };
                    let (middle, room) = (y + target / 2.0, width - button - gap);
                    ui.two_lines(left, middle, room, &backup.date, note);
                    let rect = Rect::new(left + width - button, y, button, target);
                    if ui.button(BACKUPS + i as u64, rect, None, "Restore", false) {
                        change = Some(Change::Restore(i));
                    }
                    y += target + gap;
                }
            }
            // Nothing can be exported on phones yet.
            Tab::Export if cfg!(any(target_os = "android", target_os = "ios")) => {
                let text = "Not possible on this device yet";
                ui.label(text, left, y + target / 2.0, width, 15.0, 0.7);
                y += target + gap;
            }
            Tab::Export => {
                heading(ui, &mut y, "Folder");
                let folder = preferences.export.folder.as_ref();
                let text = folder.map_or("Ask each time".into(), |path| path.display().to_string());
                let note = "A folder outside the library";
                if row_button(ui, EXPORT, [left, y, width], [&text, note], "Choose…") {
                    step = Some(Change::ExportFolder);
                }
                y += target + gap;
                if folder.is_some() {
                    let rect = Rect::new(left, y, width, target);
                    if ui.button(EXPORT + 1, rect, None, "Ask each time", false) {
                        set(&|new| new.export.folder = None);
                    }
                    y += target + gap;
                }

                heading(ui, &mut y, "Longest side");
                let steps = ExportChoices::SIZES;
                let longest = preferences.export.longest;
                let now = steps.iter().position(|n| *n == longest).unwrap_or(0);
                let text = match longest {
                    0 => "Full size".to_owned(),
                    pixels => format!("{pixels} px"),
                };
                let chosen =
                    labeled_slider(ui, EXPORT + 2, [left, y, width], &text, steps.len(), now);
                if chosen != now {
                    set(&|new| new.export.longest = steps[chosen]);
                }
                y += target + gap;

                heading(ui, &mut y, "Quality of JPEG");
                let steps = ExportChoices::QUALITIES;
                let quality = preferences.export.quality;
                let now = steps.iter().position(|n| *n == quality).unwrap_or(0);
                let text = format!("{quality} %");
                let chosen =
                    labeled_slider(ui, EXPORT + 3, [left, y, width], &text, steps.len(), now);
                if chosen != now {
                    set(&|new| new.export.quality = steps[chosen]);
                }
                y += target + gap;
                let plain = preferences.export.plain;
                let rect = Rect::new(left, y, width, target);
                let note = "Copies have your crops and colors";
                if ui.toggle(EXPORT_CHANGES, rect, "With your changes", note, !plain) {
                    set(&|new| new.export.plain = !plain);
                }
                y += target + gap;
                for line in [
                    "PNG keeps every pixel, and makes much larger files.",
                    "An unchanged JPEG of this quality stays as is, location too.",
                    "Of a RAW file without a JPEG, its preview is exported.",
                ] {
                    ui.label(line, left, y + 10.0 * s, width, 12.0, 0.7);
                    y += 20.0 * s;
                }
            }
        }
        parts.end(ui, &mut y);
        *to = y;
        step.or(change)
    }
}

pub fn criterion_name(criterion: Criterion, snapshot: &Snapshot) -> &str {
    match criterion {
        Criterion::Device => "Camera",
        Criterion::Folder => "Folder",
        Criterion::Year => "Year",
        Criterion::Month => "Month",
        Criterion::Day => "Day",
        Criterion::Week => "Week",
        Criterion::Hour => "Hour",
        Criterion::CreatedYear => "File year",
        Criterion::CreatedMonth => "File month",
        Criterion::CreatedDay => "File day",
        Criterion::Location(_) => "Location",
        Criterion::Trip => "Trip",
        Criterion::Import => "Import",
        Criterion::Field(id) | Criterion::Inner(id, _) => {
            snapshot.fields.field(id).map_or("", |field| field.shown())
        }
    }
}
fn ago(time: Duration) -> String {
    let some = |count: u64, name: &str| format!("{} ago", counted(count, name));
    match time.as_secs() / 60 {
        0 => "just now".into(),
        minutes @ 1..60 => some(minutes, "minute"),
        minutes @ 60..1440 => some(minutes / 60, "hour"),
        minutes => some(minutes / 1440, "day"),
    }
}

fn level_name(level: LevelFilter) -> &'static str {
    match level {
        LevelFilter::Off => "Off",
        LevelFilter::Error => "Errors",
        LevelFilter::Warn => "Warnings",
        LevelFilter::Info => "Info",
        LevelFilter::Debug => "Debug",
        LevelFilter::Trace => "Everything",
    }
}

/// A tab in its color. The one in front is filled.
fn tab_button(ui: &mut Widgets, id: Id, rect: Rect, tab: Tab, front: bool) -> bool {
    let s = ui.scale;
    let (clicked, reaction) = ui.target(id, rect);
    let (rect, highlight) = ui.alive(rect, reaction);
    let fill = alpha(tab.color(), highlight + if front { 0.4 } else { 0.08 });
    let line = if front { 2.0 * s } else { s.max(1.0) };
    let color = alpha(tab.color(), if front { 1.0 } else { 0.5 });
    ui.shapes.bordered(rect, 12.0 * s, fill, line, color);
    let name = tab.name();
    let width = ui.text.width(name, 14.0 * s).min(rect.w - 6.0 * s);
    let [x, y] = rect.center();
    ui.label(name, x - width / 2.0, y, width + 1.0, 14.0, 1.0);
    clicked
}

/// What is chosen, and a slider beside it.
fn labeled_slider(
    ui: &mut Widgets,
    id: Id,
    [left, y, width]: [f32; 3],
    text: &str,
    steps: usize,
    now: usize,
) -> usize {
    let (s, target) = (ui.scale, TARGET * ui.scale);
    let room = 84.0 * s;
    ui.label(text, left, y + target / 2.0, room, 13.0, 0.85);
    let slider = Rect::new(left + room, y, (width - room).max(target), target);
    ui.slider(id, slider, steps, now)
}

/// Two lines of text, and a button beside them.
/// What could be consolidated, and whether that is possible now.
fn outside_text(shared: &Shown) -> (String, bool) {
    let Some(spread) = shared.spread else {
        return ("Looking through the folders…".into(), false);
    };
    if shared.progress.bringing[0] > 0 || shared.progress.removing[0] > 0 {
        return ("Photos are being moved".into(), false);
    }
    match (spread.photos, spread.offline) {
        (0, 0) => ("All photos are in the folder of the library".into(), false),
        (0, _) => ("The other folders are not connected".into(), false),
        _ => (format!("{} are in other folders", amount_of(spread)), true),
    }
}

/// Such as "1204 photos (5.2 GB)".
pub fn amount_of(spread: &Spread) -> String {
    let photos = counted(spread.photos, "photo");
    format!("{photos} ({})", crate::overlay::bytes(spread.bytes))
}

fn row_button(
    ui: &mut Widgets,
    id: Id,
    [left, y, width]: [f32; 3],
    [label, note]: [&str; 2],
    button: &str,
) -> bool {
    let (s, target) = (ui.scale, TARGET * ui.scale);
    let wide = 104.0 * s;
    let room = width - wide - GAP * s;
    ui.two_lines(left, y + target / 2.0, room, label, note);
    let rect = Rect::new(left + width - wide, y, wide, target);
    ui.button(id, rect, None, button, false)
}
