//! What all windows have in common: the engine, images on the GPU, fonts and
//! settings.

use crate::atlas::World;
use crate::counted::counted;
use crate::notices::Offer;
use crate::notices::{Activity, CameraAnswer, Notice, Notices, SystemNotice};
use crate::overlay::Overlay;
use crate::photos::Photos;
use crate::prompts::{Prompt, Skip};
use crate::renderer::{Renderer, Shaders};
use crate::screens::Screen;
use crate::stereo::Pairs;
use crate::text::{Fonts, Missing, More, Text};
use crate::theme::{by_name, Theme};
use crate::typing::Typing;
use crate::viewer::{Action, Viewer};
use memories_engine::{
    fields, Backup, Bring, Camera, CameraRule, Card, Edit, Engine, Event, ExportFormat, Folder,
    FolderId, Lightroom, PhotoId, Preferences, Progress, Scene, SecondDisk, Shortage, SlidesPlace,
    Source, Spread, View, ViewId, Want, WayBack, MAIN_VIEW,
};
use memories_engine::{FaceModelNews, PeopleGuess, Update};
use memories_gpu::{wgpu, Gpu};
use memories_log::{error, Levels};
use memories_profile::scope;
use std::collections::HashMap;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Shortest time between two lists of wanted images, in seconds.
const WANT_INTERVAL: f64 = 0.05;
/// Among the jobs of [`crate::workers`].
const DOWNLOAD: u64 = 200;

/// Why there is no library at the moment.
#[derive(Clone, Debug, PartialEq)]
pub enum Absence {
    /// It is no longer where it was.
    Missing(PathBuf),
    /// Another program has it open.
    InUse(PathBuf),
    /// The user has put that aside.
    Closed,
    /// It is copied to this folder, and how much of it is done.
    Copying(PathBuf, f64),
    /// It goes back to a backup.
    Restoring,
    /// It is damaged or lost, and this is the way back. `true` if its photos can still be
    /// looked at.
    Damaged(Option<WayBack>, bool),
    /// A new one takes its place.
    Beginning,
    /// What is known about faces is destroyed, and how much of it is done.
    Erasing(f64),
}

pub struct Shared {
    /// See [`memories_engine::Event::OldDates`].
    pub old_dates: [usize; 2],
    /// Files in the folders that cannot be shown, as a text. Empty without any.
    pub ignored: String,
    /// `.xmp` files that the program wrote for other programs.
    pub side_files: usize,
    /// Photos with an `.xmp` file of another program, until the user was asked about them.
    pub(crate) others_files: Vec<PhotoId>,
    /// A second disk is compared or copied to.
    pub second_disk_busy: bool,
    pub(crate) best_shot: Option<memories_engine::BestShot>,
    /// Photos are looked at for the cleanup page.
    pub cleaning: bool,
    /// What was found for it. The user is told once.
    pub(crate) spare: Option<memories_engine::Spare>,
    /// What was found there. The user is told once nothing else is asked.
    pub(crate) second_disk: Option<memories_engine::Checked>,
    pub(crate) gpu: Gpu,
    pub(crate) engine: Engine,
    pub(crate) renderer: Renderer,
    pub(crate) photos: Photos,
    /// Pictures for 3D.
    pub(crate) pairs: Pairs,
    /// The map, once somebody wanted to see it.
    pub(crate) world: Option<World>,
    world_asked: bool,
    pub(crate) text: Text,
    pub(crate) preferences: Preferences,
    /// What was changed about a photo, for others.
    pub(crate) copied: Option<Edit>,
    /// Questions that are not asked until the program ends.
    skipped: HashSet<Prompt>,
    /// Where the library is, if the user can change that.
    pub(crate) place: Option<PathBuf>,
    /// Shown in place of everything else while there is no library.
    pub(crate) absence: Option<Absence>,
    /// Other libraries that were open lately, the latest first.
    pub(crate) recent: Vec<PathBuf>,
    /// What can be undone, and done again.
    pub(crate) history: [Option<String>; 2],
    pub(crate) progress: Progress,
    /// Photos may fit a trip, and the user was not asked yet.
    later_due: bool,
    pub(crate) notices: Notices,
    /// In the search, of all windows.
    pub(crate) typing: Typing,
    pub(crate) overlay: Overlay,
    /// A recording of the speed has ended and is being written.
    saving_recording: bool,
    log_is_given: bool,
    /// The latest first.
    pub(crate) backups: Vec<Backup>,
    /// Catalogs of Lightroom that are followed.
    pub(crate) linked: Vec<(u32, PathBuf)>,
    /// See [`Shared::set_hidden`].
    hidden: bool,
    activity: Activity,
    /// What is in other folders than that of the library, and the state of the catalog and
    /// the folder for which that was asked.
    pub(crate) spread: Option<Spread>,
    spread_asked: Option<(u64, PathBuf)>,
    /// For tests, which run on disks of any kind.
    #[doc(hidden)]
    pub any_space: bool,
    /// The last question of a test whether everything is done, and the last answer.
    asked: u64,
    done: u64,
    /// The folder whose disk is watched.
    watched: Option<PathBuf>,
    /// What the main window shows.
    pub(crate) library: Arc<Scene>,
    pub(crate) fatal: Option<String>,
    /// The engine has ended because of an error in it.
    stopped: bool,
    /// What makes thumbnails, if not simply the processor.
    pub(crate) importer: Option<String>,
    wants: BTreeMap<ViewId, Vec<Want>>,
    wants_changed: bool,
    wants_sent: f64,
    /// Originals in the last list that was sent.
    /// What is known about a new version of the program.
    pub(crate) update: Option<Update>,
    pub(crate) screens: Vec<Screen>,
    /// The graphics cards of this computer, once they are known.
    pub(crate) cards: Vec<Card>,
    /// Whether windows can be drawn with triple buffering, and without waiting for the screen.
    pub(crate) frame_modes: [bool; 2],
    /// The engine has told what the user prefers.
    preferences_known: bool,
    of_bursts: HashSet<ViewId>,
    /// Windows that were opened for one photo, with the others around it.
    begins_at: HashMap<ViewId, PhotoId>,
    /// What is known about the model for faces, once the user wants one.
    pub(crate) face_model: Option<FaceModelNews>,
    /// The same for the one that reads text.
    pub(crate) text_model: Option<FaceModelNews>,
    pub(crate) look_model: Option<FaceModelNews>,
    /// Who faces probably are.
    pub(crate) people: Arc<PeopleGuess>,
    originals_sent: HashSet<(PhotoId, Source)>,
    last_view: ViewId,
    /// Groups of the user, by the windows opened for them.
    bound: HashMap<ViewId, u32>,
    /// Where photos are copied to if the user has not chosen a place.
    usual_library: PathBuf,
    /// The font that is there or on its way.
    font: String,
}

/// Title and text of a notice.
fn lightroom_news(news: &Lightroom) -> (String, String) {
    let Lightroom::Done {
        first,
        photos,
        changed,
        unknown,
        absent,
    } = news
    else {
        let note = "Then the import goes on by itself.";
        return ("Please close Lightroom".into(), note.into());
    };
    if !first {
        let title = match changed {
            1 => "One photo changed in Lightroom".into(),
            count => format!("{count} photos changed in Lightroom"),
        };
        return (title, String::new());
    }
    let mut note = format!("{photos} photos found, {changed} of them got something new.");
    if *unknown > 0 {
        note += &format!(" {unknown} are not on this computer or cannot be shown.");
    }
    if let Some(folder) = absent.first() {
        note += &format!(" Not found: {}", folder.display());
        if absent.len() > 1 {
            note += &format!(" and {} more folders", absent.len() - 1);
        }
    }
    ("Lightroom catalog imported".into(), note)
}

impl Shared {
    /// `format` is the format of the textures passed to [`Viewer::frame`].
    pub fn new(gpu: Gpu, engine: Engine, format: wgpu::TextureFormat) -> Self {
        // Pictures of videos stay on this card if it can open them there.
        let card = memories_engine::VideoCard {
            vendor: gpu.info.vendor,
            device: gpu.info.device,
        };
        memories_engine::draw_videos_with(gpu.opens_shared().then_some(card));
        // A phone has not enough memory for the largest photos.
        if !cfg!(any(target_os = "android", target_os = "ios")) {
            engine.set_largest_original(gpu.device.limits().max_texture_dimension_2d);
        }
        Self {
            renderer: Renderer::new(&gpu, format),
            photos: Photos::new(&gpu),
            pairs: Pairs::default(),
            world: None,
            world_asked: false,
            gpu,
            engine,
            text: Text::default(),
            preferences: Preferences::default(),
            copied: None,
            skipped: HashSet::new(),
            place: None,
            absence: None,
            recent: Vec::new(),
            history: Default::default(),
            progress: Progress::default(),
            later_due: false,
            notices: Notices::default(),
            typing: Typing::default(),
            overlay: Overlay::default(),
            saving_recording: false,
            log_is_given: false,
            spread: None,
            spread_asked: None,
            any_space: false,
            asked: 0,
            done: 0,
            watched: None,
            backups: Vec::new(),
            linked: Vec::new(),
            hidden: false,
            activity: Activity::default(),
            library: Default::default(),
            fatal: None,
            stopped: false,
            importer: None,
            wants: BTreeMap::new(),
            wants_changed: false,
            wants_sent: f64::MIN,
            update: None,
            screens: Vec::new(),
            cards: Vec::new(),
            frame_modes: [true; 2],
            preferences_known: false,
            of_bursts: HashSet::new(),
            begins_at: HashMap::new(),
            face_model: None,
            old_dates: [0; 2],
            ignored: String::new(),
            side_files: 0,
            others_files: Vec::new(),
            second_disk_busy: false,
            second_disk: None,
            best_shot: None,
            cleaning: false,
            spare: None,
            text_model: None,
            look_model: None,
            people: Arc::default(),
            originals_sent: HashSet::new(),
            last_view: MAIN_VIEW,
            bound: HashMap::new(),
            usual_library: "Memories".into(),
            font: String::new(),
        }
    }

    pub fn set_fonts(&mut self, fonts: Fonts) {
        // The user may have chosen another one in the meantime.
        if fonts.family == self.font {
            self.text.set_fonts(fonts);
        }
    }

    /// Characters to look for now with [`More::find`], away from the UI thread.
    pub fn take_missing(&mut self) -> Option<Vec<Missing>> {
        self.text.take_missing()
    }

    pub fn add_fonts(&mut self, more: More) {
        self.text.add_fonts(more);
    }

    /// The font to load now with [`Fonts::load`], away from the UI thread, if the
    /// user has chosen another one.
    pub fn take_font_request(&mut self) -> Option<String> {
        (self.font != self.preferences.font).then(|| {
            self.font = self.preferences.font.clone();
            self.font.clone()
        })
    }

    /// Takes a folder chosen for [`crate::Action::PickFolder`].
    pub fn folder_picked(&mut self, folder: Option<FolderId>, path: PathBuf) {
        self.activity.asked();
        match folder {
            Some(folder) => self.engine.move_folder(folder, path),
            None => self.engine.add_folder(path),
        }
    }

    /// Where photos are copied to unless the user chooses another place.
    pub fn set_usual_library(&mut self, path: PathBuf) {
        self.usual_library = path;
    }

    /// Takes a folder chosen for [`crate::Action::PickLibrary`].
    pub fn library_picked(&mut self, path: PathBuf) {
        let mut new = self.preferences.clone();
        new.library = Some(path);
        self.set_preferences(new);
    }

    /// Takes a folder chosen for [`crate::Action::PickExportFolder`].
    pub fn export_picked(&mut self, what: Option<(Vec<PhotoId>, ExportFormat)>, path: PathBuf) {
        match what {
            Some((photos, format)) => self.engine.export(photos, format, path),
            None => {
                let mut new = self.preferences.clone();
                new.export.folder = Some(path);
                self.set_preferences(new);
            }
        }
    }

    pub(crate) fn library_folder(&self) -> &Path {
        let chosen = self.preferences.library.as_ref();
        chosen.unwrap_or(&self.usual_library)
    }

    /// Warns that a disk is nearly full.
    pub fn show_low_space(&mut self, disk: &memories_engine::LowSpace) {
        self.notices.low_space(disk);
    }

    /// The engine tells if the disk that photos are copied to is nearly full.
    fn watch_space(&mut self) {
        let library = self.library_folder().to_owned();
        if self.watched.as_ref() != Some(&library) {
            self.engine.watch_space(library.clone());
            self.watched = Some(library);
        }
    }

    /// Asks for [`Shared::spread`] if something has changed. Not in the middle of an import,
    /// when it does all the time.
    pub(crate) fn look_outside(&mut self) {
        let library = self.library_folder().to_owned();
        let now = (self.library.snapshot.version, library.clone());
        let same_folder = self.spread_asked.as_ref().map(|(_, folder)| folder) == Some(&library);
        if self.spread_asked.as_ref() == Some(&now) || same_folder && !self.progress.is_idle() {
            return;
        }
        if !same_folder {
            self.spread = None;
        }
        self.spread_asked = Some(now);
        self.engine.look_outside(library);
    }

    /// Looks again even if nothing in the catalog has changed.
    pub(crate) fn spread_asked_again(&mut self) {
        if let Some((version, _)) = &mut self.spread_asked {
            *version = u64::MAX;
        }
        self.look_outside();
    }

    /// What is in other folders than that of the library, if that is known.
    pub fn spread(&self) -> Option<&Spread> {
        self.spread.as_ref()
    }

    /// For tests: as if this was in other folders.
    #[doc(hidden)]
    pub fn pretend_spread(&mut self, spread: Spread) {
        self.spread = Some(spread);
    }

    pub(crate) fn consolidate(&mut self, unique: bool) {
        let library = self.library_folder().to_owned();
        self.engine.consolidate(library, unique);
    }

    pub(crate) fn bring(&mut self, paths: Vec<PathBuf>, how: Bring) {
        if how == Bring::Reference {
            self.activity.asked();
        }
        let library = self.library_folder().to_owned();
        self.engine.bring(paths, how, library);
    }

    /// Asks what to do with a camera or memory card that was connected.
    pub fn offer_camera(&mut self, camera: Camera, count: usize) {
        self.notices.camera(camera, count);
    }

    pub fn camera_gone(&mut self, id: &str) {
        self.notices.camera_gone(id);
    }

    /// Does what the user has said about a camera or memory card.
    pub(crate) fn answer_camera(&mut self, camera: Camera, answer: CameraAnswer) {
        if answer != CameraAnswer::Once {
            let mut new = self.preferences.clone();
            new.cameras.retain(|rule| rule.id != camera.id);
            new.cameras.push(CameraRule {
                id: camera.id,
                name: camera.name,
                always: answer == CameraAnswer::Always,
            });
            self.set_preferences(new);
        }
        if answer != CameraAnswer::Ignore {
            self.bring(camera.folders, Bring::Camera);
        }
    }

    pub(crate) fn rescan(&mut self) {
        self.activity.asked();
        self.engine.rescan();
        self.forget_failures();
    }

    /// What could not be read is asked for again.
    fn forget_failures(&mut self) {
        self.photos.forget_failures();
        self.pairs.forget_failures();
        self.want_again();
    }

    /// Looks for changes in all folders, without telling that it does.
    pub fn look_again(&self) {
        self.engine.rescan();
    }

    /// Tells the user that something was done.
    pub fn confirm(&mut self, text: &str) {
        self.notices.confirm(text);
    }

    /// Tells the user about something that went wrong outside the engine.
    pub fn report_problem(&mut self, text: &str) {
        self.notices.problem(text);
    }

    /// Dismisses all notices, also those in the shelf.
    pub fn dismiss_notices(&mut self) {
        self.notices.close_all();
    }

    /// For tests: whether an import goes on, or has ended and its notice is still to come.
    /// For tests: from when all that was asked for before is done, [`Self::is_done`].
    #[doc(hidden)]
    pub fn ask_when_done(&mut self) {
        self.asked += 1;
        self.engine.tell_when_done(self.asked);
    }

    #[doc(hidden)]
    pub fn is_done(&self) -> bool {
        self.done == self.asked
    }

    #[doc(hidden)]
    pub fn is_importing(&self) -> bool {
        self.activity.is_importing()
    }

    /// The user has done something with the program, so is there to see notices.
    pub fn used(&mut self) {
        self.notices.used();
    }

    /// Whether one of the windows is in front. Notices wait for the user, and are
    /// only passed to the system while this is `false`.
    pub fn set_active(&mut self, active: bool) {
        self.notices.active = active;
    }

    /// What the operating system should show since the last call.
    pub fn take_system_notices(&mut self) -> Vec<SystemNotice> {
        self.notices
            .take_outbox(self.preferences.notices && self.preferences.system_notices)
    }

    /// For tests: where the newest notice is.
    #[doc(hidden)]
    pub fn notice_rect(&self) -> Option<crate::Rect> {
        self.notices.newest()
    }

    /// What the user is being told, oldest first.
    pub fn notices(&self) -> impl Iterator<Item = &Notice> {
        self.notices.iter()
    }

    /// For tests: what is going on.
    #[doc(hidden)]
    pub fn workers(&self) -> &crate::workers::Workers {
        &self.notices.workers
    }

    /// What is in the library is known.
    pub fn is_ready(&self) -> bool {
        self.library.epoch > 0
    }

    /// It can never be known, and the window says why.
    pub fn has_failed(&self) -> bool {
        self.fatal.is_some()
    }

    /// Makes the map ready.
    pub(crate) fn want_world(&mut self) {
        if !std::mem::replace(&mut self.world_asked, true) {
            self.engine.world();
        }
    }

    pub fn folders(&self) -> &[Folder] {
        &self.library.snapshot.folders
    }

    /// When to call [`Shared::poll`] again even if the engine has no news.
    pub fn due(&self) -> Option<f64> {
        self.activity.due()
    }

    /// Shows that begin together: see [`memories_engine::SlidesPlace`].
    pub fn slide_places(&self) -> Vec<SlidesPlace> {
        self.preferences.slides.places.clone()
    }

    pub fn keep_slides(&mut self, places: Vec<SlidesPlace>) {
        match places.len() {
            0 => {
                return self
                    .notices
                    .problem("No slideshow of a group of yours runs now")
            }
            1 => self
                .notices
                .confirm("The slideshow and its screen are remembered"),
            count => {
                let text = format!("{count} slideshows and their screens are remembered");
                self.notices.confirm(&text);
            }
        }
        let mut new = self.preferences.clone();
        new.slides.places = places;
        self.set_preferences(new);
    }

    /// A view of a group of the user, with its name. It follows the group.
    pub fn open_group(&mut self, group: u32) -> Option<(ViewId, String)> {
        let fields = &self.library.snapshot.fields;
        let title = fields.value(group)?.name.clone();
        let id = self.new_view();
        let view = View {
            title: title.clone(),
            photos: Vec::new(),
            value: Some(group),
            criteria: Vec::new(),
        };
        self.open_view(id, view);
        Some((id, title))
    }

    /// Does not show these notices any more.
    pub(crate) fn silence(&mut self, names: Vec<String>) {
        let mut new = self.preferences.clone();
        new.silenced.extend(names);
        new.silenced.sort();
        new.silenced.dedup();
        self.set_preferences(new);
    }

    pub(crate) fn asks(&self, prompt: Prompt) -> bool {
        let known = &self.preferences.skipped;
        !self.skipped.contains(&prompt) && !known.iter().any(|key| key == prompt.key())
    }

    /// From now on this is asked again, or not.
    pub(crate) fn set_asked(&mut self, prompt: Prompt, skip: Option<Skip>) {
        self.skipped.remove(&prompt);
        let mut new = self.preferences.clone();
        new.skipped.retain(|key| key != prompt.key());
        match skip {
            None => {}
            Some(Skip::Session) => drop(self.skipped.insert(prompt)),
            Some(Skip::Ever) => new.skipped.push(prompt.key().into()),
        }
        if new != self.preferences {
            self.set_preferences(new);
        }
    }

    /// Where the library is. Not called where the user cannot change it.
    pub fn set_place(&mut self, place: PathBuf) {
        self.place = Some(place);
    }

    /// There is no library now, for this reason. `None` once there is one.
    pub fn set_recent_libraries(&mut self, recent: Vec<PathBuf>) {
        self.recent = recent;
    }

    pub fn set_absence(&mut self, absence: Option<Absence>) {
        self.absence = absence;
    }

    /// `true` once if the engine has ended by itself. Somebody has to open the library again, or
    /// say why not, with [`Self::set_failed`].
    pub fn take_stopped(&mut self) -> bool {
        std::mem::take(&mut self.stopped)
    }

    /// There is no library, and no way to have one.
    pub fn set_failed(&mut self, why: String) {
        self.fatal = Some(why);
    }

    /// On a phone: whether another app covers this one.
    pub fn set_behind(&self, behind: bool) {
        self.engine.set_behind(behind);
    }

    pub fn absence(&self) -> Option<&Absence> {
        self.absence.as_ref()
    }

    /// To close it, which can wait for running work, away from the UI thread.
    pub fn into_engine(self) -> Engine {
        self.engine
    }

    /// For tests.
    #[doc(hidden)]
    pub fn search(&self, text: &str) {
        self.engine.search(text);
    }
    /// For tests: what the user says about photos.
    pub fn tell(&self, photos: Vec<PhotoId>, telling: memories_engine::Telling) {
        self.engine.tell(photos, telling);
    }
    #[doc(hidden)]
    pub fn add_to_trip(&self, photos: Vec<PhotoId>, name: &str) {
        self.engine.add_to_trip(photos, name);
    }

    #[doc(hidden)]
    pub fn set_trip(&self, group: u32, trip: memories_engine::Trip) {
        self.engine.set_trip(group, Some(trip));
    }

    #[doc(hidden)]
    pub fn assign(&self, photos: Vec<PhotoId>, field: &str, value: &str) {
        self.engine.assign(photos, field, value);
    }

    #[doc(hidden)]
    pub fn edit(&self, photos: Vec<PhotoId>, edit: Edit) {
        self.engine
            .edit(photos, memories_engine::EditChange::Edited(edit));
    }

    /// The screens that there are now, for the settings. Returns whether they are others than
    /// before.
    pub fn set_screens(&mut self, screens: Vec<Screen>) -> bool {
        let changed = self.screens != screens;
        self.screens = screens;
        changed
    }

    /// The key of the graphics card that the user wants to draw with, empty for the best one.
    /// `None` until it is known.
    pub fn drawing_gpu(&self) -> Option<&str> {
        self.preferences_known
            .then_some(self.preferences.drawing_gpu.as_str())
    }

    /// Whether windows can be drawn with triple buffering, and without waiting for the screen.
    pub fn set_frame_modes(&mut self, modes: [bool; 2]) {
        self.frame_modes = modes;
    }

    /// For tests, whose engine does not look for any.
    #[doc(hidden)]
    pub fn set_cards(&mut self, cards: Vec<Card>) {
        self.cards = cards;
    }

    /// Those that full screen uses together, beginning with this one if it is one of them.
    /// `None` if it is only one.
    pub fn screens_for(&self, here: Option<&str>) -> Option<Vec<Screen>> {
        let wanted = |screen: &&Screen| self.preferences.screens.contains(&screen.name);
        let mut all: Vec<Screen> = self.screens.iter().filter(wanted).cloned().collect();
        all.sort_by_key(|screen| Some(screen.name.as_str()) != here);
        (all.len() > 1).then_some(all)
    }

    #[doc(hidden)]
    pub fn change_preferences(&mut self, new: Preferences) {
        self.set_preferences(new);
    }

    pub(crate) fn set_preferences(&mut self, new: Preferences) {
        if new.system_notices && !self.preferences.system_notices {
            self.notices.confirm_system();
        }
        self.notices.silenced = new.silenced.clone();
        self.notices.passed = (new.passed_version.clone(), !new.updates);
        self.notices.allow(new.notices);
        self.photos.set_memory(new.settings.photo_memory);
        let found = matches!(
            self.update,
            Some(Update::Found(_) | Update::Latest | Update::NoAlphas)
        );
        if found && self.preferences.track != new.track {
            // That was about other versions.
            self.update = None;
            self.notices.drop_new_version();
        }
        self.preferences = new.clone();
        self.engine.set_preferences(new);
    }

    /// Reloads shaders from the source directory, for development. Returns a
    /// message for the user.
    pub fn reload_shaders(&mut self) -> &'static str {
        let result = Shaders::from_source_dir()
            .map_err(|error| error.to_string())
            .and_then(|shaders| self.renderer.replace_shaders(&self.gpu, &shaders));
        match result {
            Ok(()) => "Shaders reloaded",
            Err(error) => {
                error!("{error}");
                "Shader error, see the log"
            }
        }
    }

    /// For tests: as if the engine had said so.
    #[doc(hidden)]
    pub fn pretend(&mut self, progress: Progress) {
        self.progress = progress;
    }

    pub fn progress(&self) -> Progress {
        self.progress.clone()
    }

    pub fn preferences(&self) -> &Preferences {
        &self.preferences
    }

    /// For tests: the originals last asked of the engine, with their sizes.
    #[doc(hidden)]
    pub fn originals_asked(&self) -> Vec<(PhotoId, u32)> {
        let sizes = self
            .originals_sent
            .iter()
            .filter_map(|(photo, source)| match source {
                Source::Original(px) => Some((*photo, *px)),
                Source::Thumb(_) => None,
            });
        let mut asked: Vec<_> = sizes.collect();
        asked.sort_by_key(|(photo, px)| (photo.0, *px));
        asked
    }

    /// For tests: an original as if the engine had decoded it.
    #[doc(hidden)]
    pub fn give_original(&mut self, original: memories_engine::Original) {
        self.photos.add_original(&self.gpu, original);
    }

    /// For tests: without looking for it in the settings.
    #[doc(hidden)]
    pub fn forget_folder(&self, folder: FolderId) {
        self.engine.remove_folder(folder);
    }

    /// For measurements: without the picker.
    #[doc(hidden)]
    pub fn give_keyword(&self, photos: Vec<PhotoId>, keyword: &str) {
        self.engine.assign(photos, fields::KEYWORD, keyword);
    }

    /// For tests: a measurement as if the engine had made it.
    #[doc(hidden)]
    pub fn give_measurement(&mut self, stats: memories_engine::Stats, now: f64) {
        self.overlay.take(Box::new(stats), now);
    }

    /// For tests: longest side of the original that is ready to be drawn.
    #[doc(hidden)]
    pub fn original_size(&self, photo: memories_engine::PhotoId) -> Option<u32> {
        self.photos.original_size(photo)
    }

    /// For tests: whether the original of a photo shows it as it is now, and nothing else.
    #[doc(hidden)]
    pub fn is_original_current(&self, photo: memories_engine::PhotoId, now: f64) -> bool {
        self.photos.is_original_current(photo, now)
    }

    /// For tests and measurements: how much of the original of a photo shows.
    #[doc(hidden)]
    pub fn original_opacity(&self, photo: memories_engine::PhotoId, now: f64) -> Option<f32> {
        self.photos.original_opacity(photo, now)
    }

    /// Shows or hides the debug overlay in all windows.
    pub(crate) fn set_overlay(&mut self, on: bool) {
        self.overlay.set(on);
        self.engine.watch_stats(on && !self.hidden);
    }
    /// The user has picked the folder on another disk where copies of the photos should be.
    pub fn second_disk_picked(&mut self, folder: PathBuf) {
        self.second_disk_busy = true;
        self.engine.check_second_disk(folder);
    }

    /// Looks for photos that the user could do without, or stops that.
    pub(crate) fn clean_up(&mut self) {
        match self.cleaning {
            true => self.engine.stop_cleanup(),
            false => self.engine.clean_up(),
        }
        self.cleaning = !self.cleaning;
    }

    fn cleanup_news(&mut self, how: memories_engine::Cleanup) {
        use memories_engine::Cleanup;
        self.cleaning = matches!(how, Cleanup::Looking(_));
        self.notices.cleanup(match &how {
            Cleanup::Looking(done) => Some(*done),
            _ => None,
        });
        if let Cleanup::Found(found) = how {
            self.spare = Some(found);
        }
    }

    fn second_disk_news(&mut self, how: SecondDisk) {
        self.second_disk_busy = matches!(how, SecondDisk::Checking(_) | SecondDisk::Copying(_));
        let (copying, done) = match &how {
            SecondDisk::Checking(done) => (false, Some(*done)),
            SecondDisk::Copying(done) => (true, Some(*done)),
            _ => (false, None),
        };
        self.notices.second_disk(copying, done);
        match how {
            SecondDisk::Checked(found) => match &found.error {
                Some(error) => self
                    .notices
                    .critical(&format!("The second disk could not be read: {error}")),
                None => self.second_disk = Some(found),
            },
            SecondDisk::Copied(done) => {
                let copied = format!("{} copied to the second disk", counted(done.files, "file"));
                match done.error {
                    None => self.notices.confirm(&copied),
                    Some(error) => self.notices.critical(&format!(
                        "{copied}. {} could not be copied. {error}",
                        counted(done.failed, "file")
                    )),
                }
            }
            _ => {}
        }
    }

    /// The user has picked another folder that gets the backups too, or none. The first one
    /// is made at once.
    pub fn backup_picked(&mut self, folder: Option<PathBuf>) {
        let some = folder.is_some();
        let new = Preferences {
            backup: folder,
            ..self.preferences.clone()
        };
        self.set_preferences(new);
        if some {
            self.engine.back_up();
        }
    }

    /// The program was started with levels for the log. They count until the user
    /// chooses others.
    pub fn keep_log_levels(&mut self) {
        self.log_is_given = true;
    }

    pub(crate) fn set_log(&mut self, levels: Levels) {
        self.log_is_given = false;
        memories_log::set_levels(levels);
        let new = Preferences {
            log: levels,
            ..self.preferences.clone()
        };
        self.set_preferences(new);
    }

    pub(crate) fn is_recording(&self) -> bool {
        memories_profile::is_on() && !self.saving_recording
    }

    /// Starts to record how long everything takes, or ends that and saves it.
    pub(crate) fn toggle_recording(&mut self) {
        if self.saving_recording {
            // The next one would take away what is being written.
        } else if memories_profile::is_on() {
            self.saving_recording = true;
            self.engine.save_profile();
        } else {
            memories_profile::start();
            let note = "Do what is slow. Then press Shift+F3, or the switch in the settings.";
            self.notices
                .confirm_with("Recording the speed", note.into());
        }
    }

    /// Whether no window can be seen, for example because all are minimized. The
    /// debug overlay does not measure then. Everything else goes on.
    pub fn set_hidden(&mut self, hidden: bool) {
        if self.hidden != hidden {
            self.hidden = hidden;
            if self.overlay.is_on() {
                // Starts anew, because rates over a pause would say little.
                self.set_overlay(true);
            }
        }
    }

    /// The debug overlay is on, and does not know all of its numbers yet.
    pub fn is_measuring(&self) -> bool {
        self.overlay.is_on() && self.overlay.samples() < 2
    }

    /// Measurements since the debug overlay was turned on, if it is. It has to be
    /// drawn again when they change.
    pub fn measurements(&self) -> Option<u32> {
        self.overlay.is_on().then(|| self.overlay.samples())
    }

    /// For the parts of the window that the system draws.
    pub fn is_light(&self) -> bool {
        self.theme().is_light()
    }

    pub(crate) fn theme(&self) -> Theme {
        by_name(&self.preferences.theme)
    }

    pub(crate) fn open_view(&mut self, id: ViewId, view: View) {
        self.bound.extend(view.value.map(|value| (id, value)));
        self.engine.open_view(id, view);
    }

    /// The group of the user that a window was opened for.
    pub(crate) fn bound(&self, view: ViewId) -> Option<u32> {
        self.bound.get(&view).copied()
    }

    /// The view that was made last begins with this photo.
    pub(crate) fn begin_at(&mut self, photo: PhotoId) {
        self.begins_at.insert(self.last_view, photo);
    }

    pub(crate) fn beginning(&self, view: ViewId) -> Option<PhotoId> {
        self.begins_at.get(&view).copied()
    }

    /// The view that was made last shows all shots of a burst.
    pub(crate) fn burst_opened(&mut self) {
        self.of_bursts.insert(self.last_view);
    }

    pub(crate) fn is_burst(&self, view: ViewId) -> bool {
        self.of_bursts.contains(&view)
    }

    pub(crate) fn new_view(&mut self) -> ViewId {
        self.last_view += 1;
        self.last_view
    }

    /// Takes the engine's news and passes them to the windows they concern.
    /// Call before drawing, and also while no window can draw. `now` is as for [`Viewer::frame`].
    pub fn poll(&mut self, now: f64, windows: &mut [&mut Viewer]) {
        let _scope = scope("take news");
        while let Some(event) = self.engine.poll() {
            let (event, about) = match event {
                Event::About(news, photos) => (*news, Some(photos)),
                news => (news, None),
            };
            self.notices.begin_news();
            match event {
                // Never in each other.
                Event::About(..) => {}
                Event::PhotosOf(view, photos) => {
                    if photos.is_empty() {
                        let text = "These photos are not in the library yet";
                        self.notices.confirm(text);
                    } else if let Some(window) = windows.iter_mut().find(|w| w.id() == view) {
                        window.show_photos(self, &photos);
                    }
                }
                Event::Preferences(preferences) => {
                    self.preferences_known = true;
                    self.notices.silenced = preferences.silenced.clone();
                    let passed = preferences.passed_version.clone();
                    self.notices.passed = (passed, !preferences.updates);
                    self.notices.allow(preferences.notices);
                    // What was asked for at the start of the program counts more.
                    if self.preferences.log != preferences.log && !self.log_is_given {
                        memories_log::set_levels(preferences.log);
                    }
                    self.photos.set_memory(preferences.settings.photo_memory);
                    self.preferences = *preferences;
                    self.watch_space();
                }
                Event::Done(number) => self.done = number,
                Event::KeptNotices(text) => self.notices.restore(&text),
                Event::KeptTyping(text) => self.typing.restore(&text),
                Event::Critical(text) => self.notices.critical(&text),
                Event::Warning(text) => self.notices.warning(&text),
                Event::SideFiles(done) => {
                    match done.failed {
                        0 => self.notices.confirm_with(".xmp files written", done.text()),
                        _ => self
                            .notices
                            .warning(&format!(".xmp files. {}", done.text())),
                    }
                    self.others_files = done.others;
                }
                Event::Ignored(all, new) => {
                    let count: usize = all.values().sum();
                    let types = all.iter().map(|(kind, count)| format!("{count} {kind}"));
                    let types = types.collect::<Vec<_>>().join(", ");
                    self.ignored = match count {
                        0 => String::new(),
                        1 => format!("1 file cannot be shown: {types}"),
                        _ => format!("{count} files cannot be shown: {types}"),
                    };
                    if new {
                        self.notices.warning(&format!(
                            "{}. Memories does not support these types",
                            self.ignored
                        ));
                    }
                }
                Event::SideFilesKept(count) => self.side_files = count,
                Event::Cleanup(how) => self.cleanup_news(how),
                Event::BestShot(found) => self.best_shot = Some(found),
                Event::SecondDisk(how) => self.second_disk_news(how),
                Event::OldDates { jpeg, beside } => self.old_dates = [jpeg, beside],
                Event::Damaged(count) => self.notices.damaged(count),
                Event::Scene(id, scene) => {
                    let mut again = self.photos.set_epoch(scene.epoch);
                    if id == MAIN_VIEW {
                        self.photos.versions.note(&scene.snapshot.photos);
                        let old = std::mem::replace(&mut self.library, scene.clone());
                        // The real files may be back.
                        if old.snapshot.folders != scene.snapshot.folders
                            || old.troubles != scene.troubles
                        {
                            again |= self.photos.forget_substitutes();
                            self.pairs.forget_failures();
                            windows
                                .iter_mut()
                                .for_each(|window| window.try_video_again());
                        }
                        self.activity.library(&scene.snapshot);
                        self.later_due |= old.later != scene.later;
                    }
                    if again {
                        self.want_again();
                    }
                    if let Some(window) = windows.iter_mut().find(|w| w.id() == id) {
                        window.set_scene(self, scene);
                    }
                }
                Event::Tiny(lines) => self.photos.add_tiny(lines),
                Event::Thumbs(thumbs) => self.photos.add_thumbs(thumbs),
                Event::Original(original) => self.photos.add_original(&self.gpu, original),
                Event::Plain(photo, original) => {
                    for window in windows.iter_mut() {
                        let shrinker = &self.photos.shrinker;
                        window.plain_arrived(&self.gpu, shrinker, photo, original.as_deref());
                    }
                }
                Event::Camera(camera, count) => self.offer_camera(camera, count),
                Event::CameraGone(id) => self.camera_gone(&id),
                Event::Devices(devices) => {
                    for window in windows.iter_mut() {
                        window.devices_found(&devices);
                    }
                }
                Event::Folders(folder, names) => {
                    for window in windows.iter_mut() {
                        window.folder_listed(&folder, &names);
                    }
                }
                Event::World(map) => {
                    let world = World::new(&self.gpu, &self.renderer, map);
                    memories_log::info!("the map takes {} KB on the GPU", world.size() / 1024);
                    self.world = Some(world);
                }
                Event::Pins(id, pins) => {
                    if let Some(window) = windows.iter_mut().find(|w| w.id() == id) {
                        window.pins_found(pins);
                    }
                }
                Event::Stereo(file, stereo) => self.pairs.add(&self.gpu, file, stereo),
                Event::Video(photo, opened) => {
                    let mut windows = windows.iter_mut();
                    if let Some(window) = windows.find(|window| window.watches(photo)) {
                        window.video_opened(&self.gpu, photo, opened);
                    }
                }
                Event::Unreadable(photo) => self.photos.set_unreadable(photo),
                Event::Readable(_) => {
                    self.forget_failures();
                    windows
                        .iter_mut()
                        .for_each(|window| window.try_video_again());
                }
                Event::Progress(progress) => self.progress = progress,
                Event::Files(view, files) => {
                    let mut windows = windows.iter_mut();
                    if let Some(window) = windows.find(|window| window.id() == view) {
                        window.files_found(files);
                    }
                }
                Event::Located(photo, path, has_raw) => {
                    if let Some(name) = path.file_name() {
                        self.notices.name_photo(photo, &name.to_string_lossy());
                    }
                    for window in windows.iter_mut() {
                        window.located(photo, &path, has_raw);
                    }
                }
                Event::History { undo, redo, done } => {
                    self.history = [undo, redo];
                    if let Some(done) = done {
                        self.notices.confirm(&done);
                    }
                }
                Event::Importer(text) => self.importer = Some(text),
                Event::Cards(cards) => self.cards = cards,
                Event::Linked(all) => self.linked = all,
                Event::Shortage(level) => {
                    self.photos.set_shortage(level);
                    if level == Shortage::Severe {
                        let text = "The computer has very little memory left. Memories keeps less \
                                    ready until there is more, and imports slowly.";
                        self.notices.problem(text);
                    }
                }
                Event::Backups(all, asked) => {
                    self.backups = all;
                    if asked {
                        let last = self.backups.first();
                        let path = last.map(|b| b.path.display().to_string());
                        self.notices
                            .confirm_with("Backup made", path.unwrap_or_default());
                    }
                }
                Event::Lightroom(news) => {
                    let (title, note) = lightroom_news(&news);
                    self.notices.confirm_with(&title, note);
                }
                Event::Profiled(result) => {
                    self.saving_recording = false;
                    match result {
                        Ok(path) => {
                            let path = path.display().to_string();
                            self.notices.confirm_with("Recording saved", path);
                        }
                        Err(error) => {
                            let text = format!("The recording could not be saved: {error}");
                            self.notices.problem(&text);
                        }
                    }
                }
                Event::Resumed { added, exported } => {
                    let what = match (added > 0, exported > 0) {
                        (true, true) => "Adding photos and exporting were interrupted",
                        (true, false) => "Adding photos was interrupted",
                        _ => "Exporting was interrupted",
                    };
                    self.notices
                        .confirm_with("Going on where it stopped", what.into());
                }
                Event::Brought(how, result) => {
                    self.progress.bringing = [0; 2];
                    self.spread_asked = None;
                    self.activity.brought(how, &result, &mut self.notices);
                }
                Event::Exported(format, result) => {
                    self.progress.exporting = [0; 2];
                    self.activity.exported(format, &result, &mut self.notices);
                }
                Event::LowSpace(_) if self.any_space => {}
                Event::BackupAdvice(advice) => self.notices.backup_advice(&advice),
                Event::LowSpace(disk) => self.show_low_space(&disk),
                Event::Spread(spread) => {
                    self.spread = Some(spread);
                    for window in windows.iter_mut().filter(|w| w.is_main()) {
                        window.renew_dialog(self);
                    }
                }
                Event::OriginalSearched(found) => {
                    for window in windows.iter_mut().filter(|w| w.is_main()) {
                        window.original_searched(self, &found);
                    }
                }
                Event::Update(news) => self.show_update(news),
                Event::FaceModel(news) => {
                    if let FaceModelNews::Failed(why) = &news {
                        let text = format!("The model for faces cannot be used, because {why}");
                        self.notices.problem(&text);
                    }
                    self.face_model = Some(news);
                }
                Event::TextModel(news) => {
                    if let (FaceModelNews::Failed(why), true) = (&news, self.preferences.texts) {
                        let text =
                            format!("The model that reads text cannot be used, because {why}");
                        self.notices.problem(&text);
                    }
                    self.text_model = Some(news);
                }
                Event::LookModel(news) => {
                    if let FaceModelNews::Failed(why) = &news {
                        let text = format!("The model for searching cannot be used, because {why}");
                        self.notices.problem(&text);
                    }
                    self.look_model = Some(news);
                }
                Event::People(people) => {
                    for window in windows.iter_mut() {
                        window.people_guessed(&people);
                    }
                    self.people = people;
                }
                Event::MergesRefused(why) => {
                    let text = format!("Your changes were not saved. {why}");
                    self.notices.problem(&text);
                    windows
                        .iter_mut()
                        .for_each(|window| window.merges_refused());
                }
                Event::Examples(examples) => {
                    for window in windows.iter_mut() {
                        window.show_examples(&examples);
                    }
                }
                Event::Lens(photo, name, known) => {
                    for window in windows.iter_mut() {
                        window.lens_found(photo, &name, known);
                    }
                }
                Event::LensesCorrected {
                    corrected,
                    unknown,
                    already,
                } => {
                    let counts = [corrected, unknown, already];
                    self.activity.lenses_corrected(counts, &mut self.notices);
                }
                Event::Compared(compared) => {
                    for window in windows.iter_mut() {
                        window.compared(self, &compared);
                    }
                }
                Event::Review(review) => {
                    for window in windows.iter_mut() {
                        window.reviewed(&review);
                    }
                }
                Event::Removed(result) => {
                    for window in windows.iter_mut() {
                        window.removed(self, &result);
                    }
                    self.progress.removing = [0; 2];
                    self.activity.removed(&result, &mut self.notices);
                }
                Event::DuplicatesFound(count, possible) => {
                    // Reported a moment later as well.
                    self.progress.comparing = 0;
                    self.activity
                        .duplicates_found(count, possible, &mut self.notices);
                }
                Event::OnThisDay(count) => self.show_on_this_day(count),
                Event::Problem(text) => {
                    self.activity.failed();
                    self.notices.problem(&text);
                }
                Event::FileFound(view, name, photo) => match photo {
                    Some(photo) => {
                        if let Some(window) = windows.iter_mut().find(|w| w.id() == view) {
                            window.jump_to(self, photo);
                        }
                    }
                    None => {
                        let text = format!("{name} is not in the library");
                        self.notices.confirm(&text);
                    }
                },
                Event::PhotoProblem(text, photo, again) => {
                    self.activity.failed();
                    self.notices.photo_problem(&text, photo, again);
                }
                Event::Fatal(text) => self.fatal = Some(text),
                Event::Stopped => self.stopped = true,
                Event::LibraryDamaged(way) => {
                    let visible = !self.library.snapshot.photos.id.is_empty();
                    self.notices.library_damaged();
                    self.absence = Some(Absence::Damaged(way, visible));
                }
                Event::Paused(all) => self.notices.paused(&all),
                Event::NoRoom(disk) => self.notices.no_room(disk.as_ref()),
                Event::Careful(careful) => self.notices.careful(careful),
                Event::LeftOut(files) => self.notices.left_out(&files),
                Event::DecoderCrashed(file) => self.notices.decoder_crashed(file),
                // One can still be on its way when the last window is hidden.
                Event::Stats(_) if self.hidden => {}
                Event::Stats(stats) => self.overlay.take(stats, now),
            }
            if let Some(photos) = about {
                self.notices.about(&photos);
            }
        }
        // Not for each photo of an import.
        if self.later_due && self.progress.is_idle() {
            self.later_due = false;
            let library = self.library.clone();
            let fields = &library.snapshot.fields;
            let trips = library.later.iter().filter_map(|(value, photos)| {
                let name = fields.value(*value)?.name.as_str();
                Some((*value, name, photos.len()))
            });
            self.notices.later(&trips.collect::<Vec<_>>());
        }
        self.activity.update(now, &self.progress, &mut self.notices);
        self.keep_notices();
        if let Some(text) = self.typing.take_to_keep(now) {
            self.engine.keep_typing(text);
        }
        // It has its place there as well.
        if let Some(FaceModelNews::Loading(share)) = self.face_model {
            let note = format!("{:.0} %", share * 100.0);
            let title = "Downloading the model for faces";
            self.notices
                .workers
                .tell(DOWNLOAD, title, &note, Some(share), true);
        }
    }

    /// Writes down the notices, if they have changed.
    pub(crate) fn keep_notices(&mut self) {
        if let Some(text) = self.notices.take_to_keep() {
            self.engine.keep_notices(text);
        }
    }

    /// Offers to show the photos of this day in earlier years.
    pub fn show_on_this_day(&mut self, count: usize) {
        self.notices.on_this_day(count);
    }

    /// Call for tabs that are not in front. They need no images.
    pub fn hide(&mut self, window: &Viewer) {
        self.wants_changed |= self.wants.remove(&window.id()).is_some();
    }

    /// Call when a window or tab has closed.
    pub fn close(&mut self, window: &Viewer) {
        if window.id() != MAIN_VIEW {
            self.engine.close_view(window.id());
            self.bound.remove(&window.id());
        }
        self.wants_changed |= self.wants.remove(&window.id()).is_some();
        self.send_wants(f64::MAX);
    }

    /// Asks for the images one window needs, together with those of the others.
    /// Returns whether another frame is needed to send them.
    pub(crate) fn want(&mut self, window: ViewId, wants: &[Want], now: f64) -> bool {
        if self.wants.get(&window).map_or(&[][..], Vec::as_slice) != wants {
            self.wants.insert(window, wants.to_vec());
            self.wants_changed = true;
        }
        self.send_wants(now)
    }

    /// Also for tests, which ask nobody.
    #[doc(hidden)]
    pub fn show_update(&mut self, news: Update) {
        let phone = cfg!(target_os = "android");
        match &news {
            // The settings show it all the same, for those who look for it.
            Update::Found(release)
                if !self.preferences.updates
                    || self.preferences.passed_version == release.version => {}
            Update::Found(release) if release.page.is_some() => {
                let title = format!("Memories {} is there", release.version);
                let note = match release.is_alpha() {
                    true => "An alpha build, for which GitHub wants you to sign in",
                    false => "Its page on GitHub has the file to install",
                };
                let version = Some(release.version.as_str());
                self.notices.new_version(&title, note, Offer::Page, version);
            }
            Update::Found(release) if release.file.is_some() => {
                let title = format!("Memories {} is there", release.version);
                let note = "The library is backed up before it is installed";
                let version = Some(release.version.as_str());
                self.notices
                    .new_version(&title, note, Offer::Install, version);
            }
            Update::Ready(version) if phone => {
                let title = format!("Memories {version} is downloaded");
                let note = "Android asks you once more, and starts the new version after that";
                self.notices.new_version(&title, note, Offer::Install, None);
            }
            Update::Ready(version) => {
                let title = format!("Memories {version} is installed");
                let note = "It is used from the next start on";
                self.notices.new_version(&title, note, Offer::Restart, None);
            }
            Update::Failed(why) => {
                let text = format!("Nothing was updated, because {why}");
                self.notices.problem(&text);
            }
            _ => {}
        }
        self.update = Some(news);
    }

    /// What the button about updates in the settings does, which depends on what is known.
    /// Returns what the program should do for it.
    pub(crate) fn go_on_with_update(&mut self) -> Option<Action> {
        match self.update.take() {
            Some(Update::Found(release)) if release.page.is_some() => {
                let page = release.page.clone();
                self.update = Some(Update::Found(release));
                return page.map(Action::OpenPage);
            }
            Some(Update::Found(release)) if release.file.is_some() => {
                self.engine.install_update(release);
                self.update = Some(Update::Loading(0.0));
            }
            Some(Update::Loading(share)) => {
                self.engine.stop_update();
                self.update = Some(Update::Loading(share));
            }
            Some(Update::Ready(version)) => {
                self.update = Some(Update::Ready(version));
                return Some(match cfg!(target_os = "android") {
                    true => Action::InstallPackage,
                    false => Action::StartAgain,
                });
            }
            _ => self.engine.look_for_update(),
        }
        None
    }

    /// What the button about the model for searching does.
    pub(crate) fn go_on_with_look_model(&mut self) {
        match &self.look_model {
            Some(FaceModelNews::Loading(_)) => self.engine.stop_look_model(),
            Some(FaceModelNews::Ready) => {}
            _ => {
                self.engine.fetch_look_model();
                self.look_model = Some(FaceModelNews::Loading(0.0));
            }
        }
    }

    /// What the button about the model for faces does.
    pub(crate) fn go_on_with_face_model(&mut self) {
        match &self.face_model {
            Some(FaceModelNews::Loading(_)) => self.engine.stop_face_model(),
            Some(FaceModelNews::Ready) => {}
            _ => {
                let id = &self.preferences.face_model;
                self.engine.fetch_face_model(id);
                self.face_model = Some(FaceModelNews::Loading(0.0));
            }
        }
    }

    /// Everything is asked for once more in the next frame. The engine answers the same wish
    /// only once, so it has to forget what it has answered.
    fn want_again(&mut self) {
        self.engine.want(Vec::new());
        self.wants.clear();
        self.originals_sent.clear();
        self.wants_changed = true;
    }

    fn send_wants(&mut self, now: f64) -> bool {
        let original = |want: &&Want| matches!(want.source, Source::Original(_));
        // The user waits for an original, so asking for one does not.
        let urgent = self.wants_changed
            && self
                .wants
                .values()
                .flatten()
                .filter(original)
                .any(|want| !self.originals_sent.contains(&(want.photo, want.source)));
        if self.wants_changed && (urgent || now - self.wants_sent >= WANT_INTERVAL) {
            let wants: Vec<Want> = self.wants.values().flatten().copied().collect();
            let originals = wants.iter().filter(original);
            self.originals_sent = originals.map(|w| (w.photo, w.source)).collect();
            self.engine.want(wants);
            self.wants_changed = false;
            self.wants_sent = if now == f64::MAX {
                self.wants_sent
            } else {
                now
            };
        }
        self.wants_changed
    }
}
