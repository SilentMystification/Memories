//! The windows: translates between the system and the viewer.

use crate::awake::Work;
use crate::span::{screen_name, screens, Span};
use crate::system::SystemNotices;
use crate::watch::{self, Watch};
use crate::{messages, place, platform, returning, trial};
use memories_engine::{
    restore_backup, Album, Engine, EraseFaces, ExportFormat, FirstLook, FolderId, Frames,
    GpuImport, PhotoId, SlidesPlace, ViewId, MAIN_VIEW,
};
use memories_faults::{catch, Patience};
use memories_gpu::{wgpu, Gpu};
use memories_log::{debug, info, warn};
use memories_profile::scope;
use memories_ui::{
    Absence, Action, Fonts, Input, Key, More, Next, Point, PointerKind, Shared, Stage, StartScreen,
    Viewer,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, NamedKey};
use winit::monitor::MonitorHandle;
use winit::window::{Fullscreen, Theme, Window, WindowId};

/// Identifies the mouse among pointers. Touch identifiers are kept apart.
const MOUSE: u64 = u64::MAX;
/// Between frames that show only slow movement.
const SLOW_FRAME: Duration = Duration::from_millis(33);
/// How long a window behind another program goes on after its last input. Long
/// enough for what was moving to come to rest.
const WIND_DOWN: Duration = Duration::from_secs(1);
/// How often development builds look for edited shaders.
const SHADER_CHECK: Duration = Duration::from_millis(500);

enum UserEvent {
    /// Everything for the first window has been made, unless that has failed.
    Ready(Option<Box<Shared>>),
    /// The engine has news.
    Wake,
    Fonts(Fonts),
    /// For characters that the first ones lack.
    MoreFonts(More),
    Folder(Option<FolderId>, PathBuf),
    /// A folder or a catalog of Lightroom to add in the way that the user chooses next.
    Import(WindowId, PathBuf),
    /// Where photos are copied to.
    Library(PathBuf),
    /// Another folder for backups.
    BackupFolder(PathBuf),
    SecondDisk(PathBuf),
    /// A folder for exports, and what to export into it.
    ExportFolder(Option<(Vec<PhotoId>, ExportFormat)>, PathBuf),
    /// A backup to go back to, if the user is sure.
    Backup(WindowId, PathBuf),
    /// A folder for the library itself.
    Place(PathBuf),
    /// How much of the library is copied, and where to.
    Copied(PathBuf, f64),
    /// How much of the facial data is deleted, and how that has ended.
    Erasing(f64),
    Erased(Result<(), String>),
    /// The library can be opened there. With a message for the user.
    Moved(PathBuf, String),
    /// The disk of this library has left or is back.
    LibraryThere(PathBuf, bool),
    /// Nothing uses the files of this library any more, which is not there.
    LibraryClosed(PathBuf),
    /// Something for the user to know.
    Problem(String),
    /// The user has decided whether this app may see the photos.
    Answered,
    /// A library to open, and whether in a window of its own.
    OpenLibrary(PathBuf, bool),
    /// The graphics card that draws has stopped working, with what the driver says.
    CardLost(String),
    /// The system has taken a finger away, or it was lifted.
    TouchLost(WindowId, u64),
}

/// Where the library is.
#[derive(Clone)]
pub struct Library {
    pub folder: PathBuf,
    /// It is not there.
    pub missing: bool,
    /// Another program has it open.
    pub busy: bool,
    /// Keeps it for this program.
    pub held: Option<Arc<place::Held>>,
    /// The folder that the system has for this app, if the user can choose another.
    pub usual: Option<PathBuf>,
}

/// What is needed to draw to a new window.
pub(crate) struct GpuParts<'a> {
    pub instance: &'a wgpu::Instance,
    pub gpu: &'a Gpu,
    pub format: wgpu::TextureFormat,
}

struct OpenWindow {
    window: Arc<Window>,
    /// It fills several screens, with windows of their own on the others.
    span: Option<Span>,
    /// Android takes it away while another app is in front.
    surface: Option<wgpu::Surface<'static>>,
    config: wgpu::SurfaceConfiguration,
    /// How it was last told to show frames. `None` for a new surface.
    paced: Option<Frames>,
    /// There is always at least one.
    tabs: Vec<Tab>,
    /// The tab in front.
    active: usize,
    cursor: Point,
    shift: bool,
    /// Control, or Command on a Mac.
    control: bool,
    alt: bool,
    /// The system was told that text is wanted.
    typing: bool,
    /// The mouse pointer is hidden, because a slideshow runs.
    bare: bool,
    /// The system was told that the window is a light one.
    light: Option<bool>,
    /// Files that were dropped onto it. They arrive one by one.
    dropped: Vec<PathBuf>,
    /// What was last written about its frames.
    noted: Option<(&'static str, usize)>,
    /// When to draw again if nothing happens before.
    next: Option<Instant>,
    /// Drawn until then even if another program is in front.
    awake_until: Option<Instant>,
    /// Completely covered, as far as the system tells.
    occluded: bool,
}

struct Tab {
    title: String,
    viewer: Viewer,
}

/// Whether a window is drawn when something in it changes. In the background it is
/// not: the engine goes on with its work, and the picture stays as it was.
fn is_drawn(hidden: bool, in_front: bool, awake_until: Option<Instant>, now: Instant) -> bool {
    !hidden && (in_front || awake_until.is_some_and(|until| now < until))
}

impl OpenWindow {
    /// Minimized or covered, so nobody sees what is drawn.
    fn is_hidden(&self) -> bool {
        self.occluded || self.window.is_minimized() == Some(true)
    }

    fn is_drawn(&self, in_front: bool) -> bool {
        // A slideshow goes on while the user works with another program.
        let shows = self.tabs[self.active].viewer.keeps_awake();
        let in_front = in_front || shows;
        is_drawn(self.is_hidden(), in_front, self.awake_until, Instant::now())
    }

    /// The user does something with it, perhaps without bringing it to the front.
    fn wake(&mut self) {
        self.awake_until = Some(Instant::now() + WIND_DOWN);
    }

    fn viewer(&mut self) -> &mut Viewer {
        &mut self.tabs[self.active].viewer
    }
}

/// The first window before the library can be shown in it.
struct Opening {
    window: Arc<Window>,
    /// See [`OpenWindow::surface`].
    surface: Option<wgpu::Surface<'static>>,
    config: wgpu::SurfaceConfiguration,
    instance: wgpu::Instance,
    gpu: Gpu,
    /// See [`Running::gpu_refused`].
    gpu_refused: bool,
    /// The driver of a card has taken the program down, so that card is not used any more.
    gpu_left_out: bool,
    format: wgpu::TextureFormat,
    library: Library,
    start_screen: StartScreen,
    /// What happens meanwhile, for afterwards.
    fonts: Option<Fonts>,
    dropped: Vec<PathBuf>,
    asleep: bool,
    in_front: bool,
    occluded: bool,
}

impl Opening {
    fn configure(&mut self) {
        let size = platform::drawable_size(&self.window);
        if size.width > 0 && size.height > 0 {
            (self.config.width, self.config.height) = (size.width, size.height);
            if let Some(surface) = &self.surface {
                surface.configure(&self.gpu.device, &self.config);
            }
        }
        self.window.request_redraw();
    }

    fn draw(&mut self, now: f64) {
        use wgpu::CurrentSurfaceTexture as Current;
        self.start_screen.update(now, false);
        let Some(surface) = self.surface.as_ref().filter(|_| !self.asleep) else {
            return;
        };
        let texture = match surface.get_current_texture() {
            Current::Success(texture) | Current::Suboptimal(texture) => texture,
            Current::Outdated | Current::Lost => return self.configure(),
            // Not visible yet, or not any more.
            _ => return,
        };
        let view = texture.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.format),
            ..Default::default()
        });
        let size = [self.config.width as f32, self.config.height as f32];
        let scale = self.window.scale_factor() as f32;
        self.start_screen.draw(&self.gpu, &view, size, scale);
        self.window.pre_present_notify();
        self.gpu.queue.present(texture);
        if self.start_screen.moves() {
            self.window.request_redraw();
        }
    }

    fn event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent, now: f64) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => self.configure(),
            WindowEvent::RedrawRequested => self.draw(now),
            WindowEvent::Occluded(occluded) => {
                self.occluded = occluded;
                self.window.request_redraw();
            }
            WindowEvent::DroppedFile(path) => self.dropped.push(path),
            // As in `Running::set_in_front`.
            WindowEvent::Focused(on) if !cfg!(any(target_os = "android", target_os = "ios")) => {
                self.in_front = on;
            }
            _ => {}
        }
    }

    /// The app is in front again.
    fn restore(&mut self) -> Result<(), String> {
        self.asleep = false;
        if self.surface.is_none() {
            let surface = self.instance.create_surface(self.window.clone());
            let surface = surface.map_err(text)?;
            let (config, format) = configure(&self.gpu, &surface, &self.window)?;
            if format != self.format {
                return Err("the window came back with another color format".into());
            }
            (self.surface, self.config) = (Some(surface), config);
        }
        self.window.request_redraw();
        Ok(())
    }
}

/// What exists once the first window is open.
struct Running {
    proxy: EventLoopProxy<UserEvent>,
    /// Another app is in front, on a phone. Drawing is not allowed then.
    asleep: bool,
    /// One of the windows has the focus. Also `true` if the system never tells, and
    /// on phones, where `asleep` says it.
    in_front: bool,
    /// Measurement of the debug overlay that was drawn last.
    measured: Option<u32>,
    instance: wgpu::Instance,
    gpu: Gpu,
    /// The one that the user has chosen could not be used.
    gpu_refused: bool,
    /// The driver of a card has taken the program down, so that card is not used any more.
    gpu_left_out: bool,
    /// Of every window, because the pipelines are made for it.
    format: wgpu::TextureFormat,
    shared: Shared,
    library: Library,
    /// While one is open or missed.
    watch: Option<Watch>,
    engine_ends: Patience,
    system: SystemNotices,
    one_window: bool,
    /// Photos of the phone: not looked for yet, or waiting for the permission.
    phone: Phone,
    /// The main window is the first one.
    windows: Vec<OpenWindow>,
    /// The system was told not to switch the screen off.
    awake: bool,
    work: Work,
    /// Still in front of the first window.
    start_screen: Option<StartScreen>,
}

#[derive(Clone, Copy, PartialEq)]
enum Phone {
    New,
    Asked,
    Done,
}

struct App {
    proxy: EventLoopProxy<UserEvent>,
    /// Taken when the first window opens.
    library: Option<Library>,
    folders: Vec<PathBuf>,
    /// To add as if they were dropped onto the first window.
    dropped: Vec<PathBuf>,
    one_window: bool,
    start: Instant,
    opening: Option<Opening>,
    running: Option<Running>,
    shaders: Option<SystemTime>,
    error: Option<String>,
    /// Starts once more after the end, because there is a new version.
    again: bool,
    /// For failures of the windows.
    patience: Patience,
}

pub fn run(
    library: Library,
    folders: Vec<PathBuf>,
    dropped: Vec<PathBuf>,
    one_window: bool,
) -> Result<(), String> {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    #[cfg(target_os = "android")]
    {
        use winit::platform::android::EventLoopBuilderExtAndroid as _;
        builder.with_android_app(platform::app().ok_or("no activity")?.clone());
    }
    let event_loop = builder.build().map_err(|error| error.to_string())?;
    let proxy = event_loop.create_proxy();
    let mut app = App {
        proxy: proxy.clone(),
        library: Some(library),
        folders,
        dropped,
        one_window: one_window || platform::ONE_WINDOW,
        start: Instant::now(),
        opening: None,
        running: None,
        shaders: shaders_modified(),
        error: None,
        again: false,
        patience: Patience::new(3, Duration::from_secs(10)),
    };
    // Finding system fonts reads many files. The window does not wait for it.
    std::thread::spawn(move || {
        let _ = proxy.send_event(UserEvent::Fonts(Fonts::load("")));
    });
    event_loop
        .run_app(&mut app)
        .map_err(|error| error.to_string())?;
    let again = app.again;
    let result = app.error.take().map_or(Ok(()), Err);
    // From here on, nobody answers the system. It calls a window that is still there frozen.
    if let Some(running) = &app.running {
        trial::passed();
        returning::ended();
        for open in &running.windows {
            open.window.set_visible(false);
        }
    }
    let ended = end_in_any_case(again);
    // Closes the library, which the next one opens.
    drop(app);
    if ended.swap(true, Relaxed) {
        // The other thread is ending the program right now.
        loop {
            std::thread::park();
        }
    }
    if again {
        start_again()?;
    }
    result
}

/// Running jobs end soon after they were told to. But a driver or a drive can be stuck, and
/// the program would stay for ever, without a window. Everything is saved long before this.
const LAST_WAIT: Duration = Duration::from_secs(30);

/// Ends the program after a while, unless the returned value was set before.
fn end_in_any_case(again: bool) -> Arc<AtomicBool> {
    let ended = Arc::new(AtomicBool::new(false));
    let theirs = ended.clone();
    std::thread::spawn(move || {
        std::thread::sleep(LAST_WAIT);
        if theirs.swap(true, Relaxed) {
            return;
        }
        warn!("something does not end, so the program ends without it");
        memories_engine::end_in_order();
        if again {
            if let Err(error) = start_again() {
                warn!("{error}");
            }
        }
        memories_log::flush();
        platform::end(0);
    });
    ended
}

/// Set in the program that was started because the graphics card was lost.
const AFTER_LOSS: &str = "MEMORIES_AFTER_LOSS";

/// A card that is lost again at once would let the program start for ever.
fn may_start_again(after_loss: bool, ran: Duration) -> bool {
    !after_loss || ran > Duration::from_secs(120)
}

pub fn start_again() -> Result<(), String> {
    let Some(program) = crate::program() else {
        return Ok(());
    };
    let arguments = std::env::args_os().skip(1);
    let started = std::process::Command::new(program).args(arguments).spawn();
    started.map_err(|error| format!("please start Memories again: {error}"))?;
    Ok(())
}

/// Newest change among the shader sources, in development builds.
fn shaders_modified() -> Option<SystemTime> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../ui/src/shaders");
    let entries = std::fs::read_dir(dir).ok()?.flatten();
    entries
        .filter_map(|entry| entry.metadata().ok()?.modified().ok())
        .max()
}

pub(crate) fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn create_window(
    event_loop: &ActiveEventLoop,
    proxy: &EventLoopProxy<UserEvent>,
    title: &str,
    visible: bool,
) -> Result<Arc<Window>, String> {
    let screens = event_loop.primary_monitor();
    let screen = screens.or_else(|| event_loop.available_monitors().next());
    let screen = screen.map(|screen| screen.size().to_logical(screen.scale_factor()));
    let attributes = platform::window_attributes(screen)
        .with_title(title)
        .with_visible(visible);
    let window = Arc::new(event_loop.create_window(attributes).map_err(text)?);
    watch_touch(&window, proxy);
    Ok(window)
}

/// Fingers that the system takes away are let go.
fn watch_touch(window: &Window, proxy: &EventLoopProxy<UserEvent>) {
    let (id, proxy) = (window.id(), proxy.clone());
    messages::watch(window, move |finger| {
        let _ = proxy.send_event(UserEvent::TouchLost(id, finger));
    });
}

/// How frames get to the screen, and how many may wait for it, as far as a window can do what
/// the user wants.
fn pace(can: &[wgpu::PresentMode], frames: Frames) -> (wgpu::PresentMode, u32) {
    use wgpu::PresentMode::{AutoVsync, Immediate, Mailbox};
    let mode = match frames {
        Frames { vsync: false, .. } if can.contains(&Immediate) => Immediate,
        Frames { triple: true, .. } if can.contains(&Mailbox) => Mailbox,
        _ => AutoVsync,
    };
    // Triple buffering needs one to show, one that waits and one to draw.
    let ahead = if frames.low_latency && mode != Mailbox {
        1
    } else {
        2
    };
    (mode, ahead)
}

/// The time from one picture of the screen of a window to the next.
fn screen_period(window: &Window) -> Duration {
    let screen = window.current_monitor();
    let rate = screen.and_then(|screen| screen.refresh_rate_millihertz());
    Duration::from_secs_f64(1000.0 / rate.unwrap_or(60_000).max(1000) as f64)
}

/// Prepares a window for drawing. Returns the format shaders write to.
pub(crate) fn configure(
    gpu: &Gpu,
    surface: &wgpu::Surface,
    window: &Window,
) -> Result<(wgpu::SurfaceConfiguration, wgpu::TextureFormat), String> {
    let size = platform::drawable_size(window);
    let mut config = surface
        .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
        .ok_or("this GPU cannot draw to the window")?;
    config.present_mode = wgpu::PresentMode::AutoVsync;
    // Shaders write linear light. The view converts it if the window cannot.
    let format = config.format.add_srgb_suffix();
    if format != config.format {
        config.view_formats.push(format);
    }
    surface.configure(&gpu.device, &config);
    Ok((config, format))
}

impl App {
    /// Every call of the system goes through this. A failure in one leaves the window as it is,
    /// and the next one draws it again. If there are too many, the program ends in order, with
    /// everything saved, and starts once more.
    fn guarded(&mut self, event_loop: &ActiveEventLoop, what: &str, run: impl FnOnce(&mut Self)) {
        // The reason for the end must not change.
        if event_loop.exiting() || catch(what, || run(self)).is_ok() {
            return;
        }
        if self.patience.bear(Instant::now()) {
            if let Some(running) = &mut self.running {
                running.redraw_all();
            }
            return;
        }
        if may_start_again(std::env::var_os(AFTER_LOSS).is_some(), self.start.elapsed()) {
            std::env::set_var(AFTER_LOSS, "1");
            self.again = true;
            return event_loop.exit();
        }
        let error = "Memories had the same failure several times and has to stop. Everything that \
                     you changed is saved. The file log.txt in the folder of the library says more";
        self.fail(event_loop, error.into());
    }

    /// Ends the app after something it cannot do without.
    fn fail(&mut self, event_loop: &ActiveEventLoop, error: String) {
        if platform::ONE_WINDOW {
            // iOS has no other way to end an app, and an empty screen would say
            // nothing.
            memories_log::last_words(&error);
            memories_engine::end_in_order();
            std::process::exit(1);
        }
        self.error = Some(error);
        event_loop.exit();
    }

    /// Shows the first window with the start screen, and makes everything else ready on
    /// another thread. See [`App::finish`].
    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        // Windows are white until something is drawn. Phones have their own picture for that.
        let phone = cfg!(any(target_os = "android", target_os = "ios"));
        let window = create_window(event_loop, &self.proxy, "Memories", phone)?;
        platform::prepare_gpu();
        let library = self.library.take().ok_or("the window was opened twice")?;
        let look = FirstLook::read(&library.folder);
        let trial = trial::begin(&library.folder, &look.gpu, memories_ui::version());
        if !trial.left_out.is_empty() {
            warn!("graphics cards are left out: {}", trial.left_out.join(", "));
        }
        Gpu::leave_out(trial.left_out);
        Gpu::tell_of_opening(trial::opening);
        let wanted = if trial.chosen { &*look.gpu } else { "" };
        let instance = Gpu::instance().clone();
        let surface = instance.create_surface(window.clone()).map_err(text)?;
        let open = |key: &str| {
            let gpu = Gpu::for_surface(&instance, &surface, key).map_err(text)?;
            let (config, format) = configure(&gpu, &surface, &window)?;
            Ok((gpu, config, format))
        };
        let mut gpu_refused = wanted != look.gpu;
        let (gpu, config, format) = open(wanted).or_else(|error: String| {
            if wanted.is_empty() {
                return Err(error);
            }
            warn!("{wanted} cannot draw to the window: {error}");
            gpu_refused = true;
            open("")
        })?;
        trial::draws(&gpu.key);
        let proxy = self.proxy.clone();
        gpu.on_lost(move |why| {
            let _ = proxy.send_event(UserEvent::CardLost(why));
        });
        memories_log::fact(format!(
            "window {:?} in {:?}, scale {}, surface {}x{} {:?}, {} ({:?})",
            window.inner_size(),
            window.outer_size(),
            window.scale_factor(),
            config.width,
            config.height,
            config.format,
            gpu.info.name,
            gpu.info.backend
        ));
        let start_screen = StartScreen::new(&gpu, format, &look.theme, look.still);
        let mut opening = Opening {
            window,
            surface: Some(surface),
            config,
            instance,
            gpu,
            gpu_refused,
            gpu_left_out: trial.new,
            format,
            library,
            start_screen,
            fonts: None,
            dropped: std::mem::take(&mut self.dropped),
            asleep: false,
            in_front: true,
            occluded: false,
        };
        let theme = window_theme(opening.start_screen.is_light());
        opening.window.set_theme(Some(theme));
        opening.draw(self.start.elapsed().as_secs_f64());
        opening.window.set_visible(true);
        opening.window.request_redraw();
        info!("the window shows after {:?}", self.start.elapsed());

        let (gpu, library) = (opening.gpu.clone(), opening.library.clone());
        let folders = std::mem::take(&mut self.folders);
        let (album, proxy) = (platform::album(), self.proxy.clone());
        let make = move || {
            let engine = if library.missing || library.busy {
                Engine::idle()
            } else {
                start_engine(&library.folder, album, &proxy)
            };
            folders.into_iter().for_each(|f| engine.add_folder(f));
            share(&gpu, engine, format, &library)
        };
        let proxy = self.proxy.clone();
        let thread = std::thread::Builder::new().name("start".into());
        let started = thread.spawn(move || {
            // Without a word from here, the window would wait forever.
            let made = catch("the start", make).ok();
            let _ = proxy.send_event(UserEvent::Ready(made.map(Box::new)));
        });
        started.map_err(text)?;
        self.opening = Some(opening);
        Ok(())
    }

    /// Goes on with the first window once everything is there.
    fn finish(&mut self, shared: Shared) {
        let Some(opening) = self.opening.take() else {
            return;
        };
        let now = self.start.elapsed().as_secs_f64();
        info!("everything is ready after {now:.2} s");
        let proxy = self.proxy.clone();
        let system = SystemNotices::start(move |text| {
            let _ = proxy.send_event(UserEvent::Problem(text));
        });
        let mut running = Running {
            proxy: self.proxy.clone(),
            watch: None,
            engine_ends: Patience::new(2, Duration::from_secs(10 * 60)),
            asleep: opening.asleep,
            in_front: opening.in_front,
            measured: None,
            system,
            one_window: self.one_window,
            phone: Phone::New,
            instance: opening.instance,
            gpu: opening.gpu,
            gpu_refused: opening.gpu_refused,
            gpu_left_out: opening.gpu_left_out,
            format: opening.format,
            shared,
            library: opening.library,
            windows: Vec::new(),
            awake: false,
            work: Work::default(),
            start_screen: Some(opening.start_screen),
        };
        if let Some(fonts) = opening.fonts {
            running.shared.set_fonts(fonts);
        }
        running.remember_place();
        if !running.library.busy {
            running.watch_library(!running.library.missing);
        }
        let (surface, config) = (opening.surface, opening.config);
        running.add(opening.window, surface, config, MAIN_VIEW, "Library");
        running.windows[0].dropped = opening.dropped;
        running.windows[0].occluded = opening.occluded;
        // Also if the window cannot be drawn now.
        running.poll(now);
        self.running = Some(running);
    }

    fn reload_shaders(&mut self) {
        if let Some(running) = &mut self.running {
            let message = running.shared.reload_shaders();
            if let Some(main) = running.windows.first_mut() {
                main.viewer().show_message(message.into());
            }
            running.redraw_all();
        }
    }

    /// Does what the viewer of a window asks for.
    fn act(&mut self, event_loop: &ActiveEventLoop, id: WindowId) {
        let Some(running) = &mut self.running else {
            return;
        };
        let Some(open) = running.window(id) else {
            return;
        };
        let window = open.window.clone();
        for action in open.viewer().take_actions() {
            match action {
                Action::ToggleFullscreen => running.toggle_fullscreen(event_loop, id),
                Action::OpenFile(path) => platform::open_file(&path),
                Action::OpenPage(page) => platform::open_page(&page),
                Action::InstallPackage => {
                    #[cfg(target_os = "android")]
                    platform::install_package();
                }
                Action::ShowFile(path) => platform::show_file(&path),
                Action::Copy(text) => {
                    if let Err(error) = platform::copy(text) {
                        let text = format!("The text cannot be copied: {error}");
                        running.shared.report_problem(&text);
                    }
                }
                Action::Paste => match platform::paste() {
                    Ok(text) => {
                        running.input(id, Input::Paste(text), self.start.elapsed().as_secs_f64())
                    }
                    Err(error) => {
                        let text = format!("There is no text to paste: {error}");
                        running.shared.report_problem(&text);
                    }
                },
                Action::CopyFiles(files, said) => match platform::copy_files(&files) {
                    Ok(()) => {
                        if let Some(open) = running.window(id) {
                            open.viewer().show_message(said);
                        }
                    }
                    Err(error) => {
                        let text = format!("The files cannot be copied: {error}");
                        running.shared.report_problem(&text);
                    }
                },
                Action::PickFolder(_) | Action::PickImport if platform::ask_for_cards() => {
                    if let Some(open) = running.window(id) {
                        let text =
                            "To use memory cards, allow access to all files. Then choose again";
                        open.viewer().show_message(text.into());
                    }
                }
                Action::PickImport if !platform::HAS_DIALOGS => {
                    if let Some(open) = running
                        .windows
                        .iter_mut()
                        .find(|open| open.window.id() == id)
                    {
                        let top = platform::storage();
                        open.viewer().choose_import(&running.shared, top);
                        open.window.request_redraw();
                    }
                }
                Action::PickFolder(target) if !platform::HAS_DIALOGS => {
                    if let Some(open) = running
                        .windows
                        .iter_mut()
                        .find(|open| open.window.id() == id)
                    {
                        let top = platform::storage();
                        open.viewer().choose_folder(&running.shared, target, top);
                        open.window.request_redraw();
                    }
                    running.phone = Phone::New;
                    running.find_phone_photos(true);
                }
                Action::PickFolder(target) => {
                    let proxy = self.proxy.clone();
                    platform::pick_folder(&window, move |path| {
                        let _ = proxy.send_event(UserEvent::Folder(target, path));
                    });
                    running.phone = Phone::New;
                    running.find_phone_photos(true);
                }
                Action::PickImport => {
                    let proxy = self.proxy.clone();
                    platform::pick_folder(&window, move |path| {
                        let _ = proxy.send_event(UserEvent::Import(id, path));
                    });
                }
                Action::PickFiles => {
                    let proxy = self.proxy.clone();
                    platform::pick_files(&window, move |path| {
                        let _ = proxy.send_event(UserEvent::Import(id, path));
                    });
                }
                // Also if it was closed while text is still wanted.
                Action::ShowKeyboard => window.set_ime_allowed(true),
                Action::PickLightroom => {
                    let proxy = self.proxy.clone();
                    platform::pick_lightroom(&window, move |path| {
                        let _ = proxy.send_event(UserEvent::Import(id, path));
                    });
                }
                Action::PickBackupFolder => {
                    let proxy = self.proxy.clone();
                    platform::pick_folder(&window, move |path| {
                        let _ = proxy.send_event(UserEvent::BackupFolder(path));
                    });
                }
                Action::PickSecondDisk => {
                    let proxy = self.proxy.clone();
                    platform::pick_folder(&window, move |path| {
                        let _ = proxy.send_event(UserEvent::SecondDisk(path));
                    });
                }
                Action::PickExportFolder(what) => {
                    let proxy = self.proxy.clone();
                    platform::pick_folder(&window, move |path| {
                        let _ = proxy.send_event(UserEvent::ExportFolder(what, path));
                    });
                }
                Action::PickBackup => {
                    let proxy = self.proxy.clone();
                    platform::pick_backup(&window, move |path| {
                        let _ = proxy.send_event(UserEvent::Backup(id, path));
                    });
                }
                Action::StartAgain => {
                    self.again = true;
                    return event_loop.exit();
                }
                Action::Restore(backup) => return running.go_back(backup),
                Action::BeginAnew => return running.begin_anew(),
                Action::EraseFaces(what, backups) => return running.erase_faces(what, backups),
                Action::PickLibrary => {
                    let proxy = self.proxy.clone();
                    platform::pick_folder(&window, move |path| {
                        let _ = proxy.send_event(UserEvent::Library(path));
                    });
                }
                Action::OpenLibrary { new_window } => {
                    let proxy = self.proxy.clone();
                    platform::pick_folder(&window, move |path| {
                        let _ = proxy.send_event(UserEvent::OpenLibrary(path, new_window));
                    });
                }
                Action::OpenRecent(path) => running.open_recent(&path),
                Action::PickPlace => {
                    let proxy = self.proxy.clone();
                    platform::pick_folder(&window, move |path| {
                        let _ = proxy.send_event(UserEvent::Place(path));
                    });
                }
                Action::FindPlace => {
                    let folder = running.library.folder.clone();
                    if place::has_library(&folder) {
                        running.open_library(folder);
                    }
                }
                Action::NewPlace => {
                    if let Some(usual) = running.library.usual.clone() {
                        running.open_library(usual);
                    }
                }
                Action::OpenWindow(view, title) => {
                    if let Err(error) = running.pop_out(event_loop, view, &title) {
                        running.shared.report_problem(&error);
                    }
                }
                Action::OpenSlides(view, title) => {
                    match running.pop_out(event_loop, view, &title) {
                        Ok(()) => {
                            if let Some(open) = running.windows.last_mut() {
                                open.viewer().begin_slides();
                            }
                        }
                        Err(error) => running.shared.report_problem(&error),
                    }
                }
                Action::KeepSlides => running.keep_slides(),
                Action::StartSlides => running.start_slides(event_loop),
                Action::OpenTab(view, title) => running.add_tab(id, view, title),
                Action::SelectTab(tab) => {
                    if let Some(open) = running.window(id) {
                        open.active = tab.min(open.tabs.len() - 1);
                        open.window.request_redraw();
                    }
                }
                Action::CloseTab(tab) => running.close_tab(id, tab),
                Action::CloseWindow => match running.window(id).map(|w| (w.tabs.len(), w.active)) {
                    Some((2.., tab)) => running.close_tab(id, tab),
                    _ => running.close(id),
                },
            }
        }
    }
}

fn start_engine(
    folder: &Path,
    album: Option<Arc<dyn Album>>,
    proxy: &EventLoopProxy<UserEvent>,
) -> Engine {
    let proxy = proxy.clone();
    let waker = Arc::new(move || {
        let _ = proxy.send_event(UserEvent::Wake);
    });
    let engine = Engine::with_album(folder.to_owned(), GpuImport::Real, album, waker);
    if let Some(program) = crate::program() {
        engine.set_program(memories_ui::version(), program);
    }
    engine
}

/// Only a help to find it again, so a failure is no more than a line in the log.
fn note_recent(usual: &Path, folder: &Path) {
    if let Err(error) = place::note_recent(usual, folder) {
        memories_log::warn!("the recent libraries cannot be saved: {error}");
    }
}

fn share(gpu: &Gpu, engine: Engine, format: wgpu::TextureFormat, library: &Library) -> Shared {
    let mut shared = Shared::new(gpu.clone(), engine, format);
    if memories_log::levels() != memories_log::Levels::OFF {
        shared.keep_log_levels();
    }
    let usual = platform::usual_library();
    let mut recent = place::recent(&usual);
    // The usual one has a button of its own.
    let has_usual = library.usual.is_some();
    recent.retain(|folder| *folder != library.folder && !(has_usual && *folder == usual));
    shared.set_recent_libraries(recent);
    if has_usual && library.held.is_some() {
        note_recent(&usual, &library.folder);
    }
    shared.set_usual_library(usual);
    if library.usual.is_some() {
        shared.set_place(library.folder.clone());
    }
    let missing = Absence::Missing(library.folder.clone());
    let busy = Absence::InUse(library.folder.clone());
    let absence = library.missing.then_some(missing);
    shared.set_absence(absence.or(library.busy.then_some(busy)));
    shared
}

impl Running {
    /// So that the next start finds the library, or notices that it is gone.
    fn remember_place(&mut self) {
        let Some(usual) = self
            .library
            .usual
            .as_ref()
            .filter(|_| !self.library.missing && !self.library.busy)
        else {
            return;
        };
        if let Err(error) = place::remember(usual, &self.library.folder) {
            let text = format!("The place of the library cannot be saved: {error}");
            self.shared.report_problem(&text);
        }
    }

    /// Shows another library, or none with [`Engine::idle`]. Returns the engine of the
    /// old one, which still has to be dropped, away from this thread.
    fn exchange(&mut self, engine: Engine) -> Engine {
        // Its files may be moved or replaced now.
        self.watch = None;
        let new = share(&self.gpu, engine, self.format, &self.library);
        let old = std::mem::replace(&mut self.shared, new);
        // Everything else belongs to the old one.
        self.windows.truncate(1);
        for open in &mut self.windows {
            let size = [open.config.width as f32, open.config.height as f32];
            let mut viewer = Viewer::new(&self.shared, size, open.window.scale_factor() as f32);
            viewer.allow_windows(!self.one_window);
            let title = "Library".into();
            (open.tabs, open.active) = (vec![Tab { title, viewer }], 0);
            // Also in the background: the picture of a library that is gone must not stay.
            open.wake();
        }
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let _ = proxy.send_event(UserEvent::Fonts(Fonts::load("")));
        });
        self.redraw_all();
        old.into_engine()
    }

    fn watch_library(&mut self, there: bool) {
        // That of a phone is inside it. One that could not be made is only in memory.
        if platform::ONE_WINDOW || there && !place::has_library(&self.library.folder) {
            return;
        }
        let (folder, proxy) = (self.library.folder.clone(), self.proxy.clone());
        let tell = move |there| {
            let _ = proxy.send_event(UserEvent::LibraryThere(folder.clone(), there));
        };
        let folder = self.library.folder.clone();
        self.watch = Some(Watch::new(folder, there, watch::INTERVAL, tell));
    }

    /// Closes the library, because nothing could be saved any more, and says so. It opens by
    /// itself once its disk is back.
    fn library_left(&mut self) {
        let folder = self.library.folder.clone();
        warn!("the library is gone: {}", folder.display());
        self.library.missing = true;
        let held = self.library.held.take();
        let old = self.exchange(Engine::idle());
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            drop(old);
            // Before it is taken again.
            drop(held);
            let _ = proxy.send_event(UserEvent::LibraryClosed(folder));
        });
    }

    fn open_library(&mut self, folder: PathBuf) {
        // The one that is open stays taken. Another one is taken first.
        let mut before = None;
        if folder != self.library.folder || self.library.held.is_none() {
            let Ok(held) = place::claim(&folder) else {
                return self.say("This library is open in another window".into());
            };
            before = self.library.held.replace(Arc::new(held));
        }
        (self.library.folder, self.library.missing) = (folder, false);
        self.library.busy = false;
        let album = platform::album();
        let engine = start_engine(&self.library.folder, album, &self.proxy);
        let old = self.exchange(engine);
        std::thread::spawn(move || {
            drop(old);
            // Only once nothing writes to it any more.
            drop(before);
        });
        self.remember_place();
        self.watch_library(true);
    }

    /// One that was open lately.
    fn open_recent(&mut self, folder: &Path) {
        if !place::has_library(folder) {
            return self.say("This library is no longer there".into());
        }
        self.open_library(folder.to_owned());
    }

    /// The user has picked a library to open, or an empty folder for a new one. Nothing
    /// is taken along from the present one.
    fn library_to_open(&mut self, picked: &Path, new_window: bool) {
        let folders = self.shared.folders().iter();
        let photos: Vec<PathBuf> = folders.map(|f| f.path.clone()).collect();
        let folder = match place::choose(picked, &photos) {
            Ok(folder) => folder,
            Err(problem) => return self.say(problem),
        };
        if folder == self.library.folder && self.library.held.is_some() {
            return self.say("This library is open already".into());
        }
        note_recent(&platform::usual_library(), &folder);
        if !new_window {
            return self.open_library(folder);
        }
        if place::claim(&folder).is_err() {
            return self.say("This library is open in another window".into());
        }
        let Some(program) = crate::program() else {
            return;
        };
        let started = std::process::Command::new(program)
            .arg("--data-dir")
            .arg(&folder)
            .spawn();
        if let Err(error) = started {
            self.shared
                .report_problem(&format!("A second window cannot be started: {error}"));
        }
    }

    /// The user has picked a folder for the library. Opens the one that is there, or
    /// else takes the present one along.
    fn place_picked(&mut self, picked: &Path) {
        if matches!(
            self.shared.absence(),
            Some(Absence::Copying(..) | Absence::Restoring)
        ) {
            return;
        }
        let photos: Vec<PathBuf> = self
            .shared
            .folders()
            .iter()
            .map(|f| f.path.clone())
            .collect();
        let folder = match place::choose(picked, &photos) {
            Ok(folder) => folder,
            Err(problem) => return self.say(problem),
        };
        if folder == self.library.folder && !self.library.missing {
            return;
        }
        if place::has_library(&folder) {
            return self.open_library(folder);
        }
        if self.library.missing {
            return self.say(format!("There is no library in {}", picked.display()));
        }
        let from = self.library.folder.clone();
        let old = self.exchange(Engine::idle());
        self.shared
            .set_absence(Some(Absence::Copying(folder.clone(), 0.0)));
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let send = |event| {
                let _ = proxy.send_event(event);
            };
            // Closes the files.
            drop(old);
            let mut last = 0.0;
            let copy = || {
                place::copy(&from, &folder, &mut |share| {
                    if share - last >= 0.01 {
                        last = share;
                        send(UserEvent::Copied(folder.clone(), share));
                    }
                })
            };
            let copied = catch("a copy of the library", copy)
                .unwrap_or_else(|_| Err(std::io::ErrorKind::Interrupted.into()));
            send(match copied {
                Ok(()) => {
                    let text = format!(
                        "Your library is in {} now. The old one is still in {}",
                        folder.display(),
                        from.display()
                    );
                    UserEvent::Moved(folder, text)
                }
                Err(error) => {
                    let text =
                        format!("The library stays where it was. It cannot be copied: {error}");
                    UserEvent::Moved(from, text)
                }
            });
        });
    }

    /// Closes the library, puts a backup in the place of its catalog, and opens it again.
    fn go_back(&mut self, backup: PathBuf) {
        let repairs = match self.shared.absence() {
            Some(Absence::Damaged(Some(way), _)) => way.whole && way.backup.path == backup,
            _ => false,
        };
        let old = self.exchange(Engine::idle());
        self.shared.set_absence(Some(Absence::Restoring));
        let (folder, proxy) = (self.library.folder.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            // Closes the files.
            drop(old);
            let restore = || restore_backup(&folder, &backup).map_err(text);
            let restored = catch("the way back to a backup", restore);
            let restored = restored.unwrap_or_else(|_| Err("it was interrupted".into()));
            let text = match restored {
                Ok(()) if repairs => "The library is repaired".into(),
                Ok(()) => "The library is as it was in the backup".into(),
                Err(error) => format!("Nothing has changed. The backup cannot be used: {error}"),
            };
            info!("{}: {text}", backup.display());
            let _ = proxy.send_event(UserEvent::Moved(folder, text));
        });
    }

    /// Closes the damaged library and begins a new one in its place.
    fn begin_anew(&mut self) {
        let old = self.exchange(Engine::idle());
        self.shared.set_absence(Some(Absence::Beginning));
        let (folder, proxy) = (self.library.folder.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            drop(old);
            let begin = || memories_engine::begin_anew(&folder);
            let begun = catch("a new library", begin);
            let text = match begun.unwrap_or_else(|_| Err("it was interrupted".into())) {
                Ok(()) => "This is a new library. The damaged one and its backups are kept".into(),
                Err(error) => format!("A new library is not possible: {error}"),
            };
            info!("{text}");
            let _ = proxy.send_event(UserEvent::Moved(folder, text));
        });
    }

    /// The engine has ended because of an error. Everything that it had saved is there.
    fn start_engine_again(&mut self, now: Instant) {
        if self.engine_ends.bear(now) {
            warn!("the library is opened again after an error");
            self.open_library(self.library.folder.clone());
            return self.say("Memories had a failure and opened the library again".into());
        }
        let text = "The library stopped again and again because of an error. What you have \
                    changed is saved. Please start Memories again";
        self.shared.set_failed(text.into());
    }

    /// The card that the user has chosen could not draw, so another one does. The choice is
    /// taken back, or each start would try it again.
    fn tell_refused_gpu(&mut self) {
        if let Some(news) = returning::news() {
            self.shared.report_problem(&news);
        }
        if std::mem::take(&mut self.gpu_left_out) {
            let text =
                "The driver of a graphics card stopped Memories at the start. Memories does \
                        not use this card any more. To try it again, choose it in the settings";
            self.shared.report_problem(text);
        }
        if !self.gpu_refused || self.shared.drawing_gpu().is_none() {
            return;
        }
        self.gpu_refused = false;
        let mut preferences = self.shared.preferences().clone();
        preferences.drawing_gpu.clear();
        self.shared.change_preferences(preferences);
        let name = &self.gpu.info.name;
        let text = format!("The graphics card that was chosen cannot draw. {name} does it now");
        self.shared.report_problem(&text);
    }

    /// Closes the library, takes everything about faces out of its files, and starts again.
    fn erase_faces(&mut self, what: EraseFaces, in_backups: bool) {
        let old = self.exchange(Engine::idle());
        self.shared.set_absence(Some(Absence::Erasing(0.0)));
        let (folder, proxy) = (self.library.folder.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            // Closes the files.
            drop(old);
            let send = |event| {
                let _ = proxy.send_event(event);
            };
            let work = || {
                memories_engine::erase_faces(&folder, what, in_backups, &mut |share| {
                    send(UserEvent::Erasing(share));
                })
            };
            let result = catch("the end of facial data", work)
                .unwrap_or_else(|_| Err("it was interrupted".into()));
            send(UserEvent::Erased(result));
        });
    }

    /// Tells the user in the main window.
    fn say(&mut self, text: String) {
        if let Some(open) = self.windows.first_mut() {
            open.viewer().show_message(text);
        }
    }

    /// Makes the windows ready to be drawn to again.
    fn restore(&mut self) -> Result<(), String> {
        for open in self
            .windows
            .iter_mut()
            .filter(|open| open.surface.is_none())
        {
            let surface = self.instance.create_surface(open.window.clone());
            let surface = surface.map_err(text)?;
            let (config, format) = configure(&self.gpu, &surface, &open.window)?;
            if format != self.format {
                return Err("the window came back with another color format".into());
            }
            (open.surface, open.config) = (Some(surface), config);
            open.paced = None;
        }
        self.redraw_all();
        Ok(())
    }

    /// The app is in front again.
    fn came_back(&mut self) {
        if self.phone == Phone::Asked {
            // The question about the permission may have been answered.
            self.find_phone_photos(false);
        } else if platform::ONE_WINDOW {
            // Photos were taken with another app, which nothing reports.
            self.shared.look_again();
        }
    }

    fn add(
        &mut self,
        window: Arc<Window>,
        surface: Option<wgpu::Surface<'static>>,
        config: wgpu::SurfaceConfiguration,
        view: ViewId,
        title: &str,
    ) {
        let size = [config.width as f32, config.height as f32];
        let scale = window.scale_factor() as f32;
        window.request_redraw();
        let mut viewer = Viewer::with_id(&self.shared, view, size, scale);
        viewer.allow_windows(!self.one_window);
        let title = title.to_owned();
        self.windows.push(OpenWindow {
            tabs: vec![Tab { title, viewer }],
            active: 0,
            window,
            span: None,
            surface,
            config,
            paced: None,
            cursor: [0.0; 2],
            shift: false,
            control: false,
            alt: false,
            typing: false,
            bare: false,
            light: None,
            dropped: Vec::new(),
            noted: None,
            next: None,
            awake_until: None,
            occluded: false,
        });
    }

    fn pop_out(
        &mut self,
        event_loop: &ActiveEventLoop,
        view: ViewId,
        title: &str,
    ) -> Result<(), String> {
        let window = create_window(event_loop, &self.proxy, title, true)?;
        let surface = self.instance.create_surface(window.clone()).map_err(text)?;
        let (config, format) = configure(&self.gpu, &surface, &window)?;
        if format != self.format {
            return Err("the new window needs another color format".into());
        }
        self.add(window, Some(surface), config, view, title);
        Ok(())
    }

    /// Remembers which slideshow runs on which screen.
    fn keep_slides(&mut self) {
        let mut places = Vec::new();
        for open in &mut self.windows {
            let screen = open.window.current_monitor();
            let screen = screen.map_or(String::new(), |screen| screen_name(&screen));
            if let Some(group) = open.viewer().slides() {
                places.push(SlidesPlace { group, screen });
            }
        }
        self.shared.keep_slides(places);
    }

    /// Starts them again, each in full screen where it was. Those whose screen is not
    /// there are left out.
    fn start_slides(&mut self, event_loop: &ActiveEventLoop) {
        let screens: Vec<MonitorHandle> = event_loop.available_monitors().collect();
        let mut absent = 0;
        for place in self.shared.slide_places() {
            let screen = screens.iter().find(|s| screen_name(s) == place.screen);
            let Some(screen) = screen else {
                absent += 1;
                continue;
            };
            let index = match place.group {
                // The whole library is in the first window.
                None => 0,
                Some(group) => {
                    let Some((view, title)) = self.shared.open_group(group) else {
                        absent += 1;
                        continue;
                    };
                    if let Err(error) = self.pop_out(event_loop, view, &title) {
                        self.shared.report_problem(&error);
                        continue;
                    }
                    self.windows.len() - 1
                }
            };
            if let Some(open) = self.windows.get_mut(index) {
                let full = Fullscreen::Borderless(Some(screen.clone()));
                open.window.set_fullscreen(Some(full));
                open.viewer().begin_slides();
                open.window.request_redraw();
            }
        }
        if absent > 0 {
            let text = "Some slideshows did not start: their screen or group is not there";
            self.shared.report_problem(text);
        }
    }

    /// The screen stays on while a slideshow runs, and during long work or always if the user
    /// wants that. Returns when to ask again if nothing happens before.
    fn stay_awake(&mut self, now: Instant) -> Option<Instant> {
        let (wanted, always) = {
            let preferences = self.shared.preferences();
            (preferences.screen_on, preferences.screen_always_on)
        };
        let mut seen = self.windows.iter().filter(|open| !open.is_hidden());
        let shows = seen.any(|open| always || open.tabs[open.active].viewer.keeps_awake());
        // Also counted while it is not wanted, so that it helps at once when it is.
        let (works, next) = self.work.look(self.shared.progress(), now);
        let on = shows || works && wanted;
        if on != self.awake {
            self.awake = on;
            platform::keep_awake(on);
        }
        next
    }

    fn window(&mut self, id: WindowId) -> Option<&mut OpenWindow> {
        self.windows.iter_mut().find(|open| {
            let part = open.span.as_ref().is_some_and(|span| span.has(id));
            open.window.id() == id || part
        })
    }

    fn toggle_fullscreen(&mut self, event_loop: &ActiveEventLoop, id: WindowId) {
        self.shared.set_screens(screens(event_loop));
        let Some(open) = self.windows.iter_mut().find(|w| w.window.id() == id) else {
            return;
        };
        if open.span.is_some() {
            return self.end_span(id);
        }
        if open.window.fullscreen().is_some() {
            return open.window.set_fullscreen(None);
        }
        let here = open.window.current_monitor();
        let here = here.map(|monitor| screen_name(&monitor));
        let Some(chosen) = self.shared.screens_for(here.as_deref()) else {
            let full = Fullscreen::Borderless(None);
            return open.window.set_fullscreen(Some(full));
        };
        let parts = GpuParts {
            instance: &self.instance,
            gpu: &self.gpu,
            format: self.format,
        };
        match Span::open(event_loop, &parts, &open.window, &chosen) {
            Ok(span) => {
                let scale = open.window.scale_factor() as f32;
                for tab in &mut open.tabs {
                    span.fit(&mut tab.viewer, scale);
                }
                let parts = span.windows().filter(|part| part.id() != id);
                parts.for_each(|part| watch_touch(part, &self.proxy));
                open.span = Some(span);
                // The keys go to it.
                open.window.focus_window();
                open.window.request_redraw();
            }
            Err(error) => {
                let full = Fullscreen::Borderless(None);
                open.window.set_fullscreen(Some(full));
                self.shared.report_problem(&error);
            }
        }
    }

    /// Only one window again, as it was before.
    fn end_span(&mut self, id: WindowId) {
        let Some(open) = self.window(id) else { return };
        if open.span.take().is_none() {
            return;
        }
        for tab in &mut open.tabs {
            tab.viewer.set_room(None);
        }
        open.window.set_fullscreen(None);
        let id = open.window.id();
        self.resize(id);
    }

    /// Screens were connected or taken away. One picture for screens that are not there any
    /// more cannot stay.
    fn look_at_screens(&mut self, event_loop: &ActiveEventLoop) {
        let now = screens(event_loop);
        if self.shared.set_screens(now) {
            let spanned = self.windows.iter().filter(|open| open.span.is_some());
            let spanned: Vec<WindowId> = spanned.map(|open| open.window.id()).collect();
            spanned.into_iter().for_each(|id| self.end_span(id));
        }
    }

    fn add_tab(&mut self, id: WindowId, view: ViewId, title: String) {
        let Some(open) = self.windows.iter_mut().find(|w| w.window.id() == id) else {
            return;
        };
        let size = [open.config.width as f32, open.config.height as f32];
        let scale = open.window.scale_factor() as f32;
        let mut viewer = Viewer::with_id(&self.shared, view, size, scale);
        viewer.allow_windows(!self.one_window);
        if let Some(span) = &open.span {
            span.fit(&mut viewer, scale);
        }
        viewer.follow(open.viewer());
        // Beside the one it came from.
        open.active += 1;
        open.tabs.insert(open.active, Tab { title, viewer });
        open.window.request_redraw();
    }

    fn close_tab(&mut self, id: WindowId, tab: usize) {
        let Some(open) = self.window(id) else { return };
        // The library stays.
        if open.tabs.len() < 2 || open.tabs[tab].viewer.id() == MAIN_VIEW {
            return;
        }
        let closed = open.tabs.remove(tab);
        if open.active >= tab {
            open.active = open.active.saturating_sub(1);
        }
        open.viewer().follow(&closed.viewer);
        open.window.request_redraw();
        self.shared.close(&closed.viewer);
    }

    /// Adds the folders that a phone keeps its photos in, once they are allowed
    /// to be read. Does nothing on computers.
    fn find_phone_photos(&mut self, wanted: bool) {
        let ready = match self.phone {
            Phone::New => {
                let proxy = self.proxy.clone();
                platform::ask_for_photos(move || {
                    let _ = proxy.send_event(UserEvent::Answered);
                })
            }
            Phone::Asked => platform::may_read_photos(),
            Phone::Done => return,
        };
        self.phone = if ready { Phone::Done } else { Phone::Asked };
        debug!("photos can be looked for: {ready}");
        if !ready {
            return;
        }
        let known = self.shared.folders().to_vec();
        for folder in platform::photo_folders() {
            if known.iter().any(|other| other.path == folder) {
                continue;
            }
            // An update of the app can give its own folder another path.
            let old = known
                .iter()
                .find(|other| other.path.file_name() == folder.file_name() && !other.path.exists());
            if old.is_some() || known.is_empty() || wanted {
                self.shared.folder_picked(old.map(|old| old.id), folder);
            }
        }
    }

    fn close(&mut self, id: WindowId) {
        if let Some(i) = self.windows.iter().position(|w| w.window.id() == id) {
            let closed = self.windows.remove(i);
            for tab in &closed.tabs {
                self.shared.close(&tab.viewer);
            }
        }
    }

    /// Draws all windows again that are drawn at all. In the background only the
    /// debug overlay goes on, once for each measurement, because its numbers are
    /// often about other programs.
    fn redraw_all(&mut self) {
        let measured = self.shared.measurements();
        let new = measured.is_some() && measured != self.measured;
        self.measured = measured;
        for open in &self.windows {
            if open.is_drawn(self.in_front || new) {
                open.window.request_redraw();
            }
        }
    }

    fn set_in_front(&mut self, in_front: bool) {
        // The focus says nothing about other apps on phones.
        if !cfg!(any(target_os = "android", target_os = "ios")) {
            self.in_front = in_front;
        }
        if in_front {
            self.redraw_all();
        } else {
            self.windows.iter_mut().for_each(OpenWindow::wake);
        }
    }

    fn input(&mut self, id: WindowId, input: Input, now: f64) {
        // Nothing can be meant that cannot be seen.
        let covered = self.start_screen.as_ref().is_some_and(StartScreen::covers);
        if covered && !matches!(input, Input::Move(..) | Input::Cancel | Input::Lost(_)) {
            return;
        }
        if let Some(open) = self.windows.iter_mut().find(|w| w.window.id() == id) {
            open.viewer().set_input_time(now);
            open.viewer().input(&mut self.shared, input);
            open.wake();
            open.window.request_redraw();
        }
    }

    fn resize(&mut self, id: WindowId) {
        let device = self.gpu.device.clone();
        let Some(open) = self.window(id) else { return };
        let size = platform::drawable_size(&open.window);
        if size.width > 0 && size.height > 0 {
            (open.config.width, open.config.height) = (size.width, size.height);
            if let Some(surface) = &open.surface {
                surface.configure(&device, &open.config);
            }
            if let Some(span) = &open.span {
                // Its picture is as large as all screens.
                let scale = open.window.scale_factor() as f32;
                for tab in &mut open.tabs {
                    span.fit(&mut tab.viewer, scale);
                }
                return open.window.request_redraw();
            }
            let size = [size.width as f32, size.height as f32];
            let scale = open.window.scale_factor() as f32;
            for tab in &mut open.tabs {
                tab.viewer.resize(size, scale);
            }
        }
        open.window.request_redraw();
    }

    fn resize_part(&mut self, id: WindowId, part: WindowId) {
        let parts = GpuParts {
            instance: &self.instance,
            gpu: &self.gpu,
            format: self.format,
        };
        let mut windows = self.windows.iter_mut();
        let open = windows.find(|open| open.window.id() == id);
        if let Some(span) = open.and_then(|open| open.span.as_mut()) {
            span.resize(&parts, part);
        }
        self.redraw_all();
    }

    /// Takes the engine's news. Also called while no window can draw, or the
    /// user would not hear of them.
    fn poll(&mut self, now: f64) {
        let active = self.windows.iter().any(|open| {
            let others = open.span.as_ref().is_some_and(Span::has_focus);
            open.window.has_focus() || others
        });
        self.shared.set_active(active);
        let tabs = self.windows.iter_mut().flat_map(|w| &mut w.tabs);
        let mut viewers: Vec<&mut Viewer> = tabs.map(|tab| &mut tab.viewer).collect();
        self.shared.poll(now, &mut viewers);
        self.tell_refused_gpu();
        for notice in self.shared.take_system_notices() {
            self.system.show(notice);
        }
        // The first news say which folders are known.
        if self.phone == Phone::New && self.shared.is_ready() {
            self.find_phone_photos(false);
        }
    }

    fn draw(&mut self, id: WindowId, now: f64) {
        use wgpu::CurrentSurfaceTexture as Current;
        self.poll(now);
        if self.asleep {
            return;
        }
        let Some(open) = self.windows.iter_mut().find(|w| w.window.id() == id) else {
            return;
        };
        if open.is_hidden() {
            return;
        }
        let Some(surface) = &open.surface else { return };
        let began = Instant::now();
        let frames = self.shared.preferences().frames;
        if open.paced != Some(frames) {
            open.paced = Some(frames);
            let can = surface.get_capabilities(&self.gpu.adapter).present_modes;
            let modes = [wgpu::PresentMode::Mailbox, wgpu::PresentMode::Immediate];
            self.shared.set_frame_modes(modes.map(|m| can.contains(&m)));
            let (mode, ahead) = pace(&can, frames);
            let config = &mut open.config;
            if (config.present_mode, config.desired_maximum_frame_latency) != (mode, ahead) {
                info!("frames are shown with {mode:?}, {ahead} ahead");
                (config.present_mode, config.desired_maximum_frame_latency) = (mode, ahead);
                surface.configure(&self.gpu.device, config);
            }
        }
        // Known only after the window has appeared, and different when a phone
        // is turned.
        let insets = platform::insets(&open.window);
        let titles: Vec<String> = open.tabs.iter().map(|tab| tab.title.clone()).collect();
        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
        for (i, tab) in open.tabs.iter_mut().enumerate() {
            if i != open.active {
                tab.viewer.leave();
                self.shared.hide(&tab.viewer);
            }
        }
        let viewer = &mut open.tabs[open.active].viewer;
        match &open.span {
            Some(_) => viewer.set_off_screen([0.0; 4]),
            None => {
                viewer.set_insets(insets);
                if viewer.has_popup() {
                    viewer.set_off_screen(platform::off_screen(&open.window));
                }
            }
        }
        viewer.set_tabs(&titles, open.active);
        let wait = scope("wait for the screen");
        let current = surface.get_current_texture();
        drop(wait);
        let state = match &current {
            Current::Success(_) => "ready",
            Current::Suboptimal(_) => "suboptimal",
            Current::Occluded => "occluded",
            Current::Outdated => "outdated",
            Current::Lost => "lost",
            _ => "not available",
        };
        let state = (state, viewer.scene().base.len());
        if open.noted != Some(state) {
            open.noted = Some(state);
            let (surface, photos) = state;
            debug!("frame at {now:.2} s: surface {surface}, {photos} photos");
        }
        let texture = match current {
            Current::Success(texture) | Current::Suboptimal(texture) => texture,
            // Minimized or covered. An event follows when that changes.
            Current::Occluded => return,
            Current::Outdated | Current::Lost => {
                surface.configure(&self.gpu.device, &open.config);
                return open.window.request_redraw();
            }
            _ => return open.window.request_redraw(),
        };
        let view = texture.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.format),
            ..Default::default()
        });
        let next = match &open.span {
            None => viewer.frame(&mut self.shared, &view, now),
            Some(span) => {
                let next = viewer.frame(&mut self.shared, &span.canvas.view(), now);
                let parts = GpuParts {
                    instance: &self.instance,
                    gpu: &self.gpu,
                    format: self.format,
                };
                span.show(&parts, &view);
                next
            }
        };
        let is_main = viewer.id() == MAIN_VIEW;
        let mut starting = false;
        if let Some(start) = self.start_screen.as_mut().filter(|_| is_main) {
            let shared = &self.shared;
            let settled = shared.absence().is_some() || shared.has_failed();
            start.set_stage(match shared.is_ready() {
                true => Stage::Arranging,
                false => Stage::Reading,
            });
            start.update(now, settled || shared.is_ready() && viewer.has_arrived());
            if start.is_over() {
                info!("the library shows after {now:.2} s");
                self.start_screen = None;
                trial::passed();
                returning::shown();
            } else {
                let size = [open.config.width as f32, open.config.height as f32];
                let scale = open.window.scale_factor() as f32;
                start.draw(&self.gpu, &view, size, scale);
                starting = true;
            }
        }
        // Lets the system compose letters, and show its keyboard if it has one.
        let typing = viewer.wants_text();
        if typing != open.typing {
            open.window.set_ime_allowed(typing);
            let others = open.span.iter().flat_map(Span::windows);
            others.for_each(|window| window.set_ime_allowed(typing));
            open.typing = typing;
        }
        let light = Some(self.shared.is_light());
        if light != open.light {
            open.window
                .set_theme(Some(window_theme(light == Some(true))));
            open.light = light;
        }
        let bare = viewer.hides_cursor();
        if bare != open.bare {
            open.window.set_cursor_visible(!bare);
            let others = open.span.iter().flat_map(Span::windows);
            others.for_each(|window| window.set_cursor_visible(!bare));
            open.bare = bare;
        }
        open.window.pre_present_notify();
        let present = scope("present");
        self.gpu.queue.present(texture);
        drop(present);
        open.next = match next {
            // It makes way behind another program too, and would stay half there.
            _ if starting && !open.is_hidden() => {
                open.window.request_redraw();
                None
            }
            _ if !open.is_drawn(self.in_front) => None,
            // Nothing else holds it back, and what only drifts needs no more than the screen
            // can show.
            Next::Smooth if open.config.present_mode != wgpu::PresentMode::AutoVsync => {
                Some(began + screen_period(&open.window))
            }
            Next::Now | Next::Smooth => {
                open.window.request_redraw();
                None
            }
            Next::Soon => Some(Instant::now() + SLOW_FRAME),
            Next::OnChange => None,
        };
    }
}

/// The title bar goes with the colors that the user chose, whatever the system uses.
fn window_theme(light: bool) -> Theme {
    if light {
        Theme::Light
    } else {
        Theme::Dark
    }
}

fn point(position: PhysicalPosition<f64>) -> Point {
    [position.x as f32, position.y as f32]
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.guarded(event_loop, "resume", |app| app.on_resumed(event_loop));
    }

    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        self.guarded(event_loop, "suspend", Self::on_suspended);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        self.guarded(event_loop, "news", |app| app.on_news(event_loop, event));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.guarded(event_loop, "a window", |app| {
            app.on_window_event(event_loop, id, event);
        });
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.guarded(event_loop, "before a pause", |app| {
            app.on_about_to_wait(event_loop);
        });
    }
}

/// What [`App::guarded`] calls.
impl App {
    fn on_resumed(&mut self, event_loop: &ActiveEventLoop) {
        info!("resumed");
        if let Some(running) = &mut self.running {
            running.asleep = false;
            running.shared.set_behind(false);
            // Here the focus says nothing about other apps.
            if cfg!(target_os = "ios") {
                running.came_back();
            }
            if let Err(error) = running.restore() {
                self.fail(event_loop, error);
            }
            return;
        }
        let opened = match &mut self.opening {
            Some(opening) => opening.restore(),
            None => self.open(event_loop),
        };
        if let Err(error) = opened {
            self.fail(event_loop, error);
        }
    }

    fn on_suspended(&mut self) {
        info!("suspended");
        if let Some(opening) = &mut self.opening {
            opening.asleep = true;
            if cfg!(target_os = "android") {
                opening.surface = None;
            }
        }
        let Some(running) = &mut self.running else {
            return;
        };
        running.asleep = true;
        running.shared.set_behind(true);
        // Android destroys what is behind them. On iOS they stay, and every new one
        // would add a layer to the window.
        if cfg!(target_os = "android") {
            for open in &mut running.windows {
                open.surface = None;
            }
        }
    }

    fn on_news(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        let now = self.start.elapsed().as_secs_f64();
        let event = match (event, &mut self.opening) {
            (UserEvent::CardLost(why), _) => {
                warn!("the graphics card was lost: {why}");
                // Only the program as a whole can be made anew with another device.
                if may_start_again(std::env::var_os(AFTER_LOSS).is_some(), self.start.elapsed()) {
                    std::env::set_var(AFTER_LOSS, "1");
                    self.again = true;
                    return event_loop.exit();
                }
                let error = "the graphics card stopped working again. Please restart the computer";
                return self.fail(event_loop, error.into());
            }
            (UserEvent::Ready(Some(shared)), _) => return self.finish(*shared),
            (UserEvent::Ready(None), _) => {
                return self.fail(event_loop, "the window cannot be made ready".into());
            }
            (UserEvent::Fonts(fonts), Some(opening)) => {
                opening.fonts = Some(fonts);
                return;
            }
            (event, _) => event,
        };
        let Some(running) = &mut self.running else {
            return;
        };
        match event {
            UserEvent::Wake => {
                running.poll(now);
                // Images on their way to the GPU would pile up without frames.
                running.gpu.queue.submit([]);
            }
            UserEvent::TouchLost(window, finger) => {
                let window = running.window(window).map(|open| open.window.id());
                if let Some(id) = window {
                    running.input(id, Input::Lost(finger), now);
                }
            }
            UserEvent::Problem(text) => running.shared.report_problem(&text),
            UserEvent::Fonts(fonts) => running.shared.set_fonts(fonts),
            UserEvent::MoreFonts(more) => running.shared.add_fonts(more),
            UserEvent::Folder(folder, path) => running.shared.folder_picked(folder, path),
            UserEvent::Import(window, path) => {
                if let Some(open) = running.window(window) {
                    open.viewer().dropped(vec![path]);
                }
            }
            UserEvent::Library(path) => running.shared.library_picked(path),
            UserEvent::ExportFolder(what, path) => running.shared.export_picked(what, path),
            UserEvent::SecondDisk(path) => running.shared.second_disk_picked(path),
            UserEvent::BackupFolder(path) => running.shared.backup_picked(Some(path)),
            // Nothing is there that could get lost.
            UserEvent::Backup(_, path)
                if matches!(running.shared.absence(), Some(Absence::Damaged(..))) =>
            {
                running.go_back(path);
            }
            UserEvent::Backup(window, path) => {
                if let Some(open) = running.window(window) {
                    open.viewer().ask_to_restore(path, None);
                }
            }
            UserEvent::Place(path) => running.place_picked(&path),
            UserEvent::OpenLibrary(path, new_window) => {
                running.library_to_open(&path, new_window);
            }
            UserEvent::Copied(folder, share) => {
                running
                    .shared
                    .set_absence(Some(Absence::Copying(folder, share)));
            }
            UserEvent::Erasing(share) => {
                running.shared.set_absence(Some(Absence::Erasing(share)));
            }
            UserEvent::Erased(result) => {
                let can_start = !platform::ONE_WINDOW && crate::program().is_some();
                match result {
                    Ok(()) if can_start => {
                        self.again = true;
                        return event_loop.exit();
                    }
                    Ok(()) => {
                        running.open_library(running.library.folder.clone());
                        running.say("The facial data is deleted".into());
                    }
                    Err(error) => {
                        running.open_library(running.library.folder.clone());
                        running.shared.report_problem(&format!(
                            "Not all of the facial data could be deleted: {error}. It is tried \
                             once more when Memories starts again"
                        ));
                    }
                }
            }
            UserEvent::Moved(folder, text) => {
                running.open_library(folder);
                running.say(text);
            }
            UserEvent::LibraryThere(folder, there) if folder == running.library.folder => {
                match there {
                    true if running.library.missing => {
                        info!("the library is back: {}", folder.display());
                        running.open_library(folder);
                        running.say("Your library is back".into());
                    }
                    false if !running.library.missing => running.library_left(),
                    _ => {}
                }
            }
            UserEvent::LibraryClosed(folder) => {
                if running.library.missing && folder == running.library.folder {
                    running.watch_library(false);
                }
            }
            UserEvent::LibraryThere(..) => {}
            UserEvent::Answered if running.phone == Phone::Asked => {
                running.find_phone_photos(false);
            }
            UserEvent::Answered | UserEvent::Ready(_) | UserEvent::CardLost(_) => {}
        }
        // News can concern any window. Drawing one that has none is cheap.
        running.redraw_all();
    }

    fn on_window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let now = self.start.elapsed().as_secs_f64();
        if let Some(opening) = &mut self.opening {
            return opening.event(event_loop, event, now);
        }
        let Some(running) = &mut self.running else {
            return;
        };
        // Also what does nothing shows that the user is there.
        if matches!(
            event,
            WindowEvent::KeyboardInput { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::MouseWheel { .. }
                | WindowEvent::CursorMoved { .. }
                | WindowEvent::Touch(_)
                | WindowEvent::PinchGesture { .. }
                | WindowEvent::RotationGesture { .. }
                | WindowEvent::DroppedFile(_)
                | WindowEvent::HoveredFile(_)
        ) {
            running.shared.used();
        }
        let Some(open) = running.window(id) else {
            return;
        };
        // One of several that show the same picture: only where something happens differs.
        let part = id;
        let id = open.window.id();
        let corner = open.span.as_ref().map(|span| span.corner_of(part));
        let corner = corner.unwrap_or_default();
        if part != id {
            match event {
                WindowEvent::RedrawRequested => return open.window.request_redraw(),
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    return running.resize_part(id, part);
                }
                WindowEvent::CloseRequested => return running.end_span(id),
                // The window with the controls says it for all.
                WindowEvent::Occluded(_) => return,
                _ => {}
            }
        }
        let (mouse, cursor) = (PointerKind::Mouse, open.cursor);
        let input = match event {
            WindowEvent::CloseRequested => {
                if open.tabs[0].viewer.id() == MAIN_VIEW {
                    event_loop.exit();
                } else {
                    running.close(id);
                }
                return;
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                return running.resize(id);
            }
            WindowEvent::RedrawRequested => {
                running.draw(id, now);
                return self.act(event_loop, id);
            }
            // Notices waited for the user.
            WindowEvent::Focused(true) => {
                open.window.request_redraw();
                running.set_in_front(true);
                running.came_back();
                running.look_at_screens(event_loop);
                return;
            }
            WindowEvent::Occluded(occluded) => {
                open.occluded = occluded;
                return open.window.request_redraw();
            }
            WindowEvent::HoveredFile(_) | WindowEvent::HoveredFileCancelled => {
                let hovering = matches!(event, WindowEvent::HoveredFile(_));
                open.viewer().set_hovering(hovering);
                // The other program that they come from is in front.
                open.wake();
                return open.window.request_redraw();
            }
            // See `about_to_wait`, when all of them have arrived.
            WindowEvent::DroppedFile(path) => return open.dropped.push(path),
            WindowEvent::Focused(false) => {
                running.input(id, Input::Cancel, now);
                return running.set_in_front(false);
            }
            // Fingers stay where they are.
            WindowEvent::CursorLeft { .. } => Input::Lost(MOUSE),
            WindowEvent::CursorMoved { position, .. } => {
                let [x, y] = point(position);
                open.cursor = [x + corner[0], y + corner[1]];
                Input::Move(mouse, MOUSE, open.cursor)
            }
            WindowEvent::MouseInput { state, button, .. } => {
                match (button, state == ElementState::Pressed) {
                    (MouseButton::Left, true) => Input::Down(mouse, MOUSE, cursor),
                    (MouseButton::Left, false) => Input::Up(mouse, MOUSE, cursor),
                    (MouseButton::Right, true) => Input::Secondary(cursor),
                    (MouseButton::Middle, true) => Input::Grab(cursor),
                    (MouseButton::Middle, false) => Input::Release,
                    (MouseButton::Back, true) => Input::Key(Key::Escape),
                    (MouseButton::Forward, true) => Input::Key(Key::Forward),
                    _ => return,
                }
            }
            WindowEvent::MouseWheel { delta, .. } => match delta {
                MouseScrollDelta::LineDelta(_, y) => Input::Wheel(cursor, y),
                MouseScrollDelta::PixelDelta(d) => Input::Scroll(d.x as f32, d.y as f32),
            },
            WindowEvent::PinchGesture { delta, .. } if delta.is_finite() => {
                Input::Magnify(cursor, (1.0 + delta as f32).max(0.1))
            }
            // Of the trackpad of a Mac. Touch screens tell about each finger.
            WindowEvent::RotationGesture { delta, phase, .. } if delta.is_finite() => match phase {
                TouchPhase::Started | TouchPhase::Moved => Input::Twist(-delta.to_radians()),
                TouchPhase::Ended => Input::TwistEnd,
                TouchPhase::Cancelled => Input::Cancel,
            },
            WindowEvent::Touch(touch) => {
                let [x, y] = point(touch.location);
                let at = [x + corner[0], y + corner[1]];
                let kind = PointerKind::Touch;
                match touch.phase {
                    TouchPhase::Started => Input::Down(kind, touch.id, at),
                    TouchPhase::Moved => Input::Move(kind, touch.id, at),
                    TouchPhase::Ended if messages::was_taken(touch.id) => Input::Lost(touch.id),
                    TouchPhase::Ended => Input::Up(kind, touch.id, at),
                    TouchPhase::Cancelled => Input::Cancel,
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                let state = modifiers.state();
                open.shift = state.shift_key();
                open.control = state.control_key() || state.super_key();
                open.alt = state.alt_key();
                let (shift, control) = (open.shift, open.control);
                running.input(id, Input::TurnKey(state.alt_key()), now);
                Input::Modifiers { shift, control }
            }
            WindowEvent::Ime(Ime::Commit(text)) if open.viewer().wants_text() => Input::Text(text),
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                // While a name is typed, letters are letters.
                // Not with control, where Windows still tells the letter. But with the right
                // Alt key, which is both on many keyboards and types signs.
                let letter = !open.control || open.alt;
                let mut takes = |text: &str| letter && open.viewer().takes_text(text);
                let typed = event.text.as_ref().filter(|text| takes(text));
                let letters = typed.filter(|text| !text.chars().any(char::is_control));
                if let Some(text) = letters {
                    return running.input(id, Input::Text(text.to_string()), now);
                }
                let found = if open.control {
                    tab_key(&event.logical_key, open.shift)
                } else {
                    key(&event.logical_key, open.shift)
                };
                match found {
                    Some(key) if !event.repeat || memories_ui::repeats(key) => Input::Key(key),
                    _ => return,
                }
            }
            _ => return,
        };
        running.input(id, input, now);
    }

    fn on_about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let mut wake: Option<Instant> = None;
        if self.shaders.is_some() {
            let modified = shaders_modified();
            if modified > self.shaders {
                self.shaders = modified;
                self.reload_shaders();
            }
            wake = Some(now + SHADER_CHECK);
        }
        if let Some(running) = &mut self.running {
            if running.shared.take_stopped() {
                running.start_engine_again(now);
            }
            let hidden = running.windows.iter().all(OpenWindow::is_hidden);
            running.shared.set_hidden(hidden);
            if let Some(at) = running.stay_awake(now) {
                wake = Some(wake.map_or(at, |wake| wake.min(at)));
            }
            let time = self.start.elapsed().as_secs_f64();
            if running.shared.due().is_some_and(|due| due <= time) {
                running.poll(time);
                running.redraw_all();
            }
            if let Some(missing) = running.shared.take_missing() {
                let proxy = self.proxy.clone();
                std::thread::spawn(move || {
                    let _ = proxy.send_event(UserEvent::MoreFonts(More::find(missing)));
                });
            }
            if let Some(font) = running.shared.take_font_request() {
                let proxy = self.proxy.clone();
                std::thread::spawn(move || {
                    let _ = proxy.send_event(UserEvent::Fonts(Fonts::load(&font)));
                });
            }
            if let Some(due) = running.shared.due() {
                // A little later rather than again and again just before.
                let at = now + Duration::from_secs_f64((due - time).max(0.0) + 0.01);
                wake = Some(wake.map_or(at, |wake| wake.min(at)));
            }
        }
        for open in self.running.iter_mut().flat_map(|r| &mut r.windows) {
            if !open.dropped.is_empty() {
                let paths = std::mem::take(&mut open.dropped);
                open.viewer().dropped(paths);
                open.wake();
                open.window.focus_window();
                open.window.request_redraw();
            }
            match open.next {
                Some(at) if at <= now => {
                    open.next = None;
                    open.window.request_redraw();
                }
                Some(at) => wake = Some(wake.map_or(at, |wake| wake.min(at))),
                None => {}
            }
        }
        event_loop.set_control_flow(wake.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

/// Together with Control or Command.
fn tab_key(key: &WinitKey, shift: bool) -> Option<Key> {
    memories_ui::key_for(stroke(key)?, shift, true)
}

/// Without Control and Command.
fn key(key: &WinitKey, shift: bool) -> Option<Key> {
    memories_ui::key_for(stroke(key)?, shift, false)
}

/// The name that the table of `memories_ui` has for a key: its character, or a word.
fn stroke(key: &WinitKey) -> Option<&str> {
    Some(match key {
        WinitKey::Character(text) => text,
        WinitKey::Named(named) => match named {
            NamedKey::ArrowLeft => "Left",
            NamedKey::ArrowRight => "Right",
            NamedKey::ArrowUp => "Up",
            NamedKey::ArrowDown => "Down",
            NamedKey::Home => "Home",
            NamedKey::Escape => "Esc",
            NamedKey::BrowserBack => "Back",
            NamedKey::BrowserForward => "Forward",
            NamedKey::Enter => "Enter",
            NamedKey::Space => "Space",
            NamedKey::Tab => "Tab",
            NamedKey::ContextMenu => "Menu",
            NamedKey::Backspace => "Backspace",
            NamedKey::Delete => "Delete",
            NamedKey::F1 => "F1",
            NamedKey::F2 => "F2",
            NamedKey::F3 => "F3",
            NamedKey::F4 => "F4",
            NamedKey::F5 => "F5",
            NamedKey::F6 => "F6",
            NamedKey::F7 => "F7",
            NamedKey::F8 => "F8",
            NamedKey::F10 => "F10",
            NamedKey::F11 => "F11",
            _ => return None,
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_shown_as_wanted_where_it_is_possible() {
        use wgpu::PresentMode::{AutoVsync, Fifo, Immediate, Mailbox};
        let all = [Fifo, Mailbox, Immediate];
        let wanted = |vsync, triple, low_latency| Frames {
            vsync,
            triple,
            low_latency,
        };
        assert_eq!(pace(&all, Frames::default()), (AutoVsync, 2));
        assert_eq!(pace(&all, wanted(true, false, true)), (AutoVsync, 1));
        assert_eq!(pace(&all, wanted(true, true, true)), (Mailbox, 2));
        assert_eq!(pace(&all, wanted(false, true, true)), (Immediate, 1));
        // Every window can wait for the screen.
        for frames in [wanted(false, false, false), wanted(true, true, false)] {
            assert_eq!(pace(&[Fifo], frames), (AutoVsync, 2));
        }
    }

    #[test]
    fn keys_of_the_window_are_found_by_their_names() {
        let named = |named| WinitKey::Named(named);
        assert_eq!(key(&named(NamedKey::F1), false), Some(Key::Help));
        assert_eq!(key(&named(NamedKey::F10), true), Some(Key::Menu));
        assert_eq!(key(&named(NamedKey::F10), false), None);
        assert_eq!(key(&named(NamedKey::Tab), true), Some(Key::Tab(true)));
        assert_eq!(
            tab_key(&named(NamedKey::Tab), true),
            Some(Key::NextTab(true))
        );
        assert_eq!(
            key(&named(NamedKey::ArrowRight), true),
            Some(Key::Tilt(true))
        );
    }
}

#[cfg(test)]
mod lost_card {
    use super::*;

    #[test]
    fn it_starts_again_but_not_for_ever() {
        let (soon, late) = (Duration::from_secs(5), Duration::from_secs(600));
        assert!(may_start_again(false, soon));
        assert!(!may_start_again(true, soon));
        assert!(may_start_again(true, late));
    }
}
