//! The windows: translates between the system and the viewer.

use crate::system::SystemNotices;
use memories_engine::{Engine, FolderId, GpuImport, ViewId, MAIN_VIEW};
use memories_gpu::{block_on, wgpu, Gpu};
use memories_ui::{Action, Fonts, Input, Key, Next, Point, PointerKind, Shared, Viewer};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

/// Identifies the mouse among pointers. Touch identifiers are kept apart.
const MOUSE: u64 = u64::MAX;
/// Between frames that show only slow movement.
const SLOW_FRAME: Duration = Duration::from_millis(33);
/// How often development builds look for edited shaders.
const SHADER_CHECK: Duration = Duration::from_millis(500);

enum UserEvent {
    /// The engine has news.
    Wake,
    Fonts(Fonts),
    Folder(Option<FolderId>, PathBuf),
    /// Something for the user to know.
    Problem(String),
}

struct OpenWindow {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    viewer: Viewer,
    cursor: Point,
    shift: bool,
    /// The system was told that text is wanted.
    typing: bool,
    /// When to draw again if nothing happens before.
    next: Option<Instant>,
}

/// What exists once the first window is open.
struct Running {
    instance: wgpu::Instance,
    gpu: Gpu,
    /// Of every window, because the pipelines are made for it.
    format: wgpu::TextureFormat,
    shared: Shared,
    system: SystemNotices,
    /// The main window is the first one.
    windows: Vec<OpenWindow>,
}

struct App {
    proxy: EventLoopProxy<UserEvent>,
    /// Taken when the first window opens.
    data_dir: Option<PathBuf>,
    folders: Vec<PathBuf>,
    start: Instant,
    running: Option<Running>,
    shaders: Option<SystemTime>,
    error: Option<String>,
}

pub fn run(data_dir: PathBuf, folders: Vec<PathBuf>) -> Result<(), String> {
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .map_err(|error| error.to_string())?;
    let proxy = event_loop.create_proxy();
    let mut app = App {
        proxy: proxy.clone(),
        data_dir: Some(data_dir),
        folders,
        start: Instant::now(),
        running: None,
        shaders: shaders_modified(),
        error: None,
    };
    // Finding system fonts reads many files. The window does not wait for it.
    std::thread::spawn(move || {
        let _ = proxy.send_event(UserEvent::Fonts(Fonts::load()));
    });
    event_loop
        .run_app(&mut app)
        .map_err(|error| error.to_string())?;
    app.error.map_or(Ok(()), Err)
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

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn create_window(event_loop: &ActiveEventLoop, title: &str) -> Result<Arc<Window>, String> {
    let attributes = Window::default_attributes()
        .with_title(title)
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .with_min_inner_size(LogicalSize::new(320.0, 320.0));
    Ok(Arc::new(
        event_loop.create_window(attributes).map_err(text)?,
    ))
}

/// Prepares a window for drawing. Returns the format shaders write to.
fn configure(
    gpu: &Gpu,
    surface: &wgpu::Surface,
    window: &Window,
) -> Result<(wgpu::SurfaceConfiguration, wgpu::TextureFormat), String> {
    let size = window.inner_size();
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
    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<Running, String> {
        let window = create_window(event_loop, "Memories")?;
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = instance.create_surface(window.clone()).map_err(text)?;
        let gpu = Gpu::for_surface(&instance, &surface).map_err(text)?;
        let (config, format) = configure(&gpu, &surface, &window)?;

        let proxy = self.proxy.clone();
        let waker = Arc::new(move || {
            let _ = proxy.send_event(UserEvent::Wake);
        });
        let data_dir = self.data_dir.take().ok_or("the window was opened twice")?;
        let engine = Engine::start(data_dir, GpuImport::Real, waker);
        self.folders.drain(..).for_each(|f| engine.add_folder(f));
        let shared = Shared::new(gpu.clone(), engine, format);
        let proxy = self.proxy.clone();
        let system = SystemNotices::start(move |text| {
            let _ = proxy.send_event(UserEvent::Problem(text));
        });
        let mut running = Running {
            system,
            instance,
            gpu,
            format,
            shared,
            windows: Vec::new(),
        };
        running.add(window, surface, config, MAIN_VIEW);
        Ok(running)
    }

    fn reload_shaders(&mut self) {
        if let Some(running) = &mut self.running {
            let message = running.shared.reload_shaders();
            if let Some(main) = running.windows.first_mut() {
                main.viewer.show_message(message.into());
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
        for action in open.viewer.take_actions() {
            match action {
                Action::ToggleFullscreen => {
                    let full = window.fullscreen().is_some();
                    let new = (!full).then_some(Fullscreen::Borderless(None));
                    window.set_fullscreen(new);
                }
                Action::PickFolder(target) => {
                    // Created here, as macOS requires, but awaited elsewhere.
                    let dialog = rfd::AsyncFileDialog::new()
                        .set_title("Choose a photo folder")
                        .set_parent(&window)
                        .pick_folder();
                    let proxy = self.proxy.clone();
                    std::thread::spawn(move || {
                        if let Some(folder) = block_on(dialog) {
                            let path = folder.path().to_owned();
                            let _ = proxy.send_event(UserEvent::Folder(target, path));
                        }
                    });
                }
                Action::OpenWindow(view, title) => {
                    if let Err(error) = running.pop_out(event_loop, view, &title) {
                        running.shared.report_problem(&error);
                    }
                }
                Action::CloseWindow => running.close(id),
            }
        }
    }
}

impl Running {
    fn add(
        &mut self,
        window: Arc<Window>,
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
        view: ViewId,
    ) {
        let size = [config.width as f32, config.height as f32];
        let scale = window.scale_factor() as f32;
        window.request_redraw();
        self.windows.push(OpenWindow {
            viewer: Viewer::with_id(&self.shared, view, size, scale),
            window,
            surface,
            config,
            cursor: [0.0; 2],
            shift: false,
            typing: false,
            next: None,
        });
    }

    fn pop_out(
        &mut self,
        event_loop: &ActiveEventLoop,
        view: ViewId,
        title: &str,
    ) -> Result<(), String> {
        let window = create_window(event_loop, title)?;
        let surface = self.instance.create_surface(window.clone()).map_err(text)?;
        let (config, format) = configure(&self.gpu, &surface, &window)?;
        if format != self.format {
            return Err("the new window needs another color format".into());
        }
        self.add(window, surface, config, view);
        Ok(())
    }

    fn window(&mut self, id: WindowId) -> Option<&mut OpenWindow> {
        self.windows.iter_mut().find(|open| open.window.id() == id)
    }

    fn close(&mut self, id: WindowId) {
        if let Some(i) = self.windows.iter().position(|w| w.window.id() == id) {
            let closed = self.windows.remove(i);
            self.shared.close(&closed.viewer);
        }
    }

    fn redraw_all(&self) {
        self.windows
            .iter()
            .for_each(|open| open.window.request_redraw());
    }

    fn input(&mut self, id: WindowId, input: Input) {
        if let Some(open) = self.windows.iter_mut().find(|w| w.window.id() == id) {
            open.viewer.input(&mut self.shared, input);
            open.window.request_redraw();
        }
    }

    fn resize(&mut self, id: WindowId, size: PhysicalSize<u32>) {
        let device = self.gpu.device.clone();
        let Some(open) = self.window(id) else { return };
        if size.width > 0 && size.height > 0 {
            (open.config.width, open.config.height) = (size.width, size.height);
            open.surface.configure(&device, &open.config);
            open.viewer.resize(
                [size.width as f32, size.height as f32],
                open.window.scale_factor() as f32,
            );
        }
        open.window.request_redraw();
    }

    /// Takes the engine's news. Also called while no window can draw, or the
    /// user would not hear of them.
    fn poll(&mut self, now: f64) {
        let active = self.windows.iter().any(|open| open.window.has_focus());
        self.shared.set_active(active);
        let mut viewers: Vec<&mut Viewer> =
            self.windows.iter_mut().map(|w| &mut w.viewer).collect();
        self.shared.poll(now, &mut viewers);
        for notice in self.shared.take_system_notices() {
            self.system.show(notice);
        }
    }

    fn draw(&mut self, id: WindowId, now: f64) {
        use wgpu::CurrentSurfaceTexture as Current;
        self.poll(now);
        let Some(open) = self.windows.iter_mut().find(|w| w.window.id() == id) else {
            return;
        };
        let texture = match open.surface.get_current_texture() {
            Current::Success(texture) | Current::Suboptimal(texture) => texture,
            // Minimized or covered. An event follows when that changes.
            Current::Occluded => return,
            Current::Outdated | Current::Lost => {
                open.surface.configure(&self.gpu.device, &open.config);
                return open.window.request_redraw();
            }
            _ => return open.window.request_redraw(),
        };
        let view = texture.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.format),
            ..Default::default()
        });
        let next = open.viewer.frame(&mut self.shared, &view, now);
        // Lets the system compose letters, and show its keyboard if it has one.
        let typing = open.viewer.wants_text();
        if typing != open.typing {
            open.window.set_ime_allowed(typing);
            open.typing = typing;
        }
        open.window.pre_present_notify();
        self.gpu.queue.present(texture);
        open.next = match next {
            Next::Now => {
                open.window.request_redraw();
                None
            }
            Next::Soon => Some(Instant::now() + SLOW_FRAME),
            Next::OnChange => None,
        };
    }
}

fn point(position: PhysicalPosition<f64>) -> Point {
    [position.x as f32, position.y as f32]
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.running.is_some() {
            return;
        }
        match self.open(event_loop) {
            Ok(running) => self.running = Some(running),
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: UserEvent) {
        let now = self.start.elapsed().as_secs_f64();
        let Some(running) = &mut self.running else {
            return;
        };
        match event {
            UserEvent::Wake => {
                running.poll(now);
                // Images on their way to the GPU would pile up without frames.
                running.gpu.queue.submit([]);
            }
            UserEvent::Problem(text) => running.shared.report_problem(&text),
            UserEvent::Fonts(fonts) => running.shared.set_fonts(fonts),
            UserEvent::Folder(folder, path) => running.shared.folder_picked(folder, path),
        }
        // News can concern any window. Drawing one that has none is cheap.
        running.redraw_all();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let now = self.start.elapsed().as_secs_f64();
        let Some(running) = &mut self.running else {
            return;
        };
        let Some(open) = running.window(id) else {
            return;
        };
        let (mouse, cursor) = (PointerKind::Mouse, open.cursor);
        let input = match event {
            WindowEvent::CloseRequested => {
                if open.viewer.id() == MAIN_VIEW {
                    event_loop.exit();
                } else {
                    running.close(id);
                }
                return;
            }
            WindowEvent::Resized(size) => return running.resize(id, size),
            WindowEvent::ScaleFactorChanged { .. } => {
                let size = open.window.inner_size();
                return running.resize(id, size);
            }
            WindowEvent::RedrawRequested => {
                running.draw(id, now);
                return self.act(event_loop, id);
            }
            // Notices waited for the user.
            WindowEvent::Focused(true) => return open.window.request_redraw(),
            WindowEvent::Focused(false) | WindowEvent::CursorLeft { .. } => Input::Cancel,
            WindowEvent::CursorMoved { position, .. } => {
                open.cursor = point(position);
                Input::Move(mouse, MOUSE, open.cursor)
            }
            WindowEvent::MouseInput { state, button, .. } => {
                match (button, state == ElementState::Pressed) {
                    (MouseButton::Left, true) => Input::Down(mouse, MOUSE, cursor),
                    (MouseButton::Left, false) => Input::Up(mouse, MOUSE, cursor),
                    (MouseButton::Right, true) => Input::Secondary(cursor),
                    (MouseButton::Back, true) => Input::Key(Key::Escape),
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
            WindowEvent::Touch(touch) => {
                let at = point(touch.location);
                let kind = PointerKind::Touch;
                match touch.phase {
                    TouchPhase::Started => Input::Down(kind, touch.id, at),
                    TouchPhase::Moved => Input::Move(kind, touch.id, at),
                    TouchPhase::Ended => Input::Up(kind, touch.id, at),
                    TouchPhase::Cancelled => Input::Cancel,
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                open.shift = modifiers.state().shift_key();
                return;
            }
            WindowEvent::Ime(Ime::Commit(text)) if open.viewer.wants_text() => Input::Text(text),
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                // While a name is typed, letters are letters.
                let typed = event.text.as_ref().filter(|_| open.viewer.wants_text());
                let letters = typed.filter(|text| !text.chars().any(char::is_control));
                if let Some(text) = letters {
                    return running.input(id, Input::Text(text.to_string()));
                }
                match key(&event.logical_key, open.shift) {
                    Some(key) => Input::Key(key),
                    None => return,
                }
            }
            _ => return,
        };
        running.input(id, input);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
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
            let time = self.start.elapsed().as_secs_f64();
            if running.shared.due().is_some_and(|due| due <= time) {
                running.poll(time);
                running.redraw_all();
            }
            if let Some(due) = running.shared.due() {
                // A little later rather than again and again just before.
                let at = now + Duration::from_secs_f64((due - time).max(0.0) + 0.01);
                wake = Some(wake.map_or(at, |wake| wake.min(at)));
            }
        }
        for open in self.running.iter_mut().flat_map(|r| &mut r.windows) {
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

fn key(key: &WinitKey, shift: bool) -> Option<Key> {
    Some(match key {
        WinitKey::Named(named) => match named {
            NamedKey::ArrowLeft => Key::Left,
            NamedKey::ArrowRight => Key::Right,
            NamedKey::ArrowUp => Key::Up,
            NamedKey::ArrowDown => Key::Down,
            NamedKey::Home => Key::Home,
            NamedKey::Escape | NamedKey::BrowserBack => Key::Escape,
            NamedKey::Enter | NamedKey::Space => Key::Enter,
            NamedKey::Tab => Key::Tab(shift),
            NamedKey::ContextMenu => Key::Menu,
            NamedKey::F10 if shift => Key::Menu,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::F5 => Key::Rescan,
            NamedKey::F11 => Key::Fullscreen,
            _ => return None,
        },
        WinitKey::Character(text) => match text.as_str() {
            "+" | "=" => Key::Plus,
            "-" => Key::Minus,
            "g" | "G" => Key::AddToGroup,
            digit if digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit() => {
                Key::Digit(digit.as_bytes()[0] - b'0')
            }
            "," | "s" | "S" => Key::Settings,
            "o" | "O" => Key::AddFolder,
            "d" | "D" => Key::FindDuplicates,
            "m" | "M" => Key::Menu,
            "f" | "F" => Key::Fullscreen,
            _ => return None,
        },
        _ => return None,
    })
}
