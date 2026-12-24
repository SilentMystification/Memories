//! The window: translates between the system and the viewer.

use memories_engine::{Engine, FolderId, GpuImport};
use memories_gpu::{block_on, wgpu, Gpu};
use memories_ui::{Action, Fonts, Input, Key, Point, PointerKind, Viewer};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

/// Identifies the mouse among pointers. Touch identifiers are kept apart.
const MOUSE: u64 = u64::MAX;
/// How often development builds look for edited shaders.
const SHADER_CHECK: Duration = Duration::from_millis(500);

enum UserEvent {
    /// The engine has news.
    Wake,
    Fonts(Fonts),
    Folder(Option<FolderId>, PathBuf),
}

struct Surface {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    viewer: Viewer,
}

struct App {
    proxy: EventLoopProxy<UserEvent>,
    /// Taken when the window opens.
    data_dir: Option<PathBuf>,
    folders: Vec<PathBuf>,
    start: Instant,
    open: Option<Surface>,
    cursor: Point,
    shift: bool,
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
        open: None,
        cursor: [0.0; 2],
        shift: false,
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

impl App {
    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<Surface, String> {
        let text = |error: &dyn std::fmt::Display| error.to_string();
        let attributes = Window::default_attributes()
            .with_title("Memories")
            .with_inner_size(LogicalSize::new(1280.0, 800.0))
            .with_min_inner_size(LogicalSize::new(320.0, 320.0));
        let window = event_loop.create_window(attributes);
        let window = Arc::new(window.map_err(|e| text(&e))?);
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = instance.create_surface(window.clone());
        let surface = surface.map_err(|e| text(&e))?;
        let gpu = Gpu::for_surface(&instance, &surface).map_err(|e| text(&e))?;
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

        let proxy = self.proxy.clone();
        let waker = Arc::new(move || {
            let _ = proxy.send_event(UserEvent::Wake);
        });
        let data_dir = self.data_dir.take().ok_or("the window was opened twice")?;
        let engine = Engine::start(data_dir, GpuImport::Real, waker);
        self.folders.drain(..).for_each(|f| engine.add_folder(f));
        let viewer = Viewer::new(
            gpu.clone(),
            engine,
            format,
            [config.width as f32, config.height as f32],
            window.scale_factor() as f32,
        );
        window.request_redraw();
        Ok(Surface {
            window,
            surface,
            config,
            gpu,
            viewer,
        })
    }

    fn input(&mut self, input: Input) {
        if let Some(open) = &mut self.open {
            open.viewer.input(input);
            open.window.request_redraw();
        }
    }

    fn act(&mut self) {
        let Some(open) = &mut self.open else { return };
        for action in open.viewer.take_actions() {
            match action {
                Action::ToggleFullscreen => {
                    let full = open.window.fullscreen().is_some();
                    let new = (!full).then_some(Fullscreen::Borderless(None));
                    open.window.set_fullscreen(new);
                }
                Action::PickFolder(target) => {
                    // Created here, as macOS requires, but awaited elsewhere.
                    let dialog = rfd::AsyncFileDialog::new()
                        .set_title("Choose a photo folder")
                        .set_parent(&open.window)
                        .pick_folder();
                    let proxy = self.proxy.clone();
                    std::thread::spawn(move || {
                        if let Some(folder) = block_on(dialog) {
                            let path = folder.path().to_owned();
                            let _ = proxy.send_event(UserEvent::Folder(target, path));
                        }
                    });
                }
            }
        }
    }
}

impl Surface {
    fn resize(&mut self, size: PhysicalSize<u32>) {
        if size.width > 0 && size.height > 0 {
            (self.config.width, self.config.height) = (size.width, size.height);
            self.surface.configure(&self.gpu.device, &self.config);
            self.viewer.resize(
                [size.width as f32, size.height as f32],
                self.window.scale_factor() as f32,
            );
        }
        self.window.request_redraw();
    }

    fn draw(&mut self, now: f64) {
        use wgpu::CurrentSurfaceTexture as Current;
        let texture = match self.surface.get_current_texture() {
            Current::Success(texture) | Current::Suboptimal(texture) => texture,
            // Minimized or covered. An event follows when that changes.
            Current::Occluded => return,
            Current::Outdated | Current::Lost => {
                self.surface.configure(&self.gpu.device, &self.config);
                return self.window.request_redraw();
            }
            _ => return self.window.request_redraw(),
        };
        let view = texture.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.config.format.add_srgb_suffix()),
            ..Default::default()
        });
        let busy = self.viewer.frame(&view, now);
        self.window.pre_present_notify();
        self.gpu.queue.present(texture);
        if busy {
            self.window.request_redraw();
        }
    }
}

fn point(position: PhysicalPosition<f64>) -> Point {
    [position.x as f32, position.y as f32]
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.open.is_some() {
            return;
        }
        match self.open(event_loop) {
            Ok(open) => self.open = Some(open),
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: UserEvent) {
        let Some(open) = &mut self.open else { return };
        match event {
            UserEvent::Wake => {}
            UserEvent::Fonts(fonts) => open.viewer.set_fonts(fonts),
            UserEvent::Folder(folder, path) => open.viewer.folder_picked(folder, path),
        }
        open.window.request_redraw();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(open) = &mut self.open {
                    open.resize(size);
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(open) = &mut self.open {
                    open.resize(open.window.inner_size());
                }
            }
            WindowEvent::RedrawRequested => {
                let now = self.start.elapsed().as_secs_f64();
                if let Some(open) = &mut self.open {
                    open.draw(now);
                }
                self.act();
            }
            WindowEvent::Focused(false) | WindowEvent::CursorLeft { .. } => {
                self.input(Input::Cancel)
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = point(position);
                self.input(Input::Move(PointerKind::Mouse, MOUSE, self.cursor));
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = state == ElementState::Pressed;
                match button {
                    MouseButton::Left if pressed => {
                        self.input(Input::Down(PointerKind::Mouse, MOUSE, self.cursor))
                    }
                    MouseButton::Left => {
                        self.input(Input::Up(PointerKind::Mouse, MOUSE, self.cursor))
                    }
                    MouseButton::Right if pressed => self.input(Input::Secondary(self.cursor)),
                    MouseButton::Back if pressed => self.input(Input::Key(Key::Escape)),
                    _ => {}
                }
            }
            WindowEvent::MouseWheel { delta, .. } => self.input(match delta {
                MouseScrollDelta::LineDelta(_, y) => Input::Wheel(self.cursor, y),
                MouseScrollDelta::PixelDelta(d) => Input::Scroll(d.x as f32, d.y as f32),
            }),
            WindowEvent::PinchGesture { delta, .. } if delta.is_finite() => {
                self.input(Input::Magnify(self.cursor, (1.0 + delta as f32).max(0.1)))
            }
            WindowEvent::Touch(touch) => {
                let at = point(touch.location);
                let kind = PointerKind::Touch;
                self.input(match touch.phase {
                    TouchPhase::Started => Input::Down(kind, touch.id, at),
                    TouchPhase::Moved => Input::Move(kind, touch.id, at),
                    TouchPhase::Ended => Input::Up(kind, touch.id, at),
                    TouchPhase::Cancelled => Input::Cancel,
                });
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.shift = modifiers.state().shift_key();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                if let Some(key) = key(&event.logical_key, self.shift) {
                    self.input(Input::Key(key));
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.shaders.is_none() {
            return;
        }
        let modified = shaders_modified();
        if modified > self.shaders {
            self.shaders = modified;
            if let Some(open) = &mut self.open {
                open.viewer.reload_shaders();
                open.window.request_redraw();
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + SHADER_CHECK));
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
            NamedKey::F5 => Key::Rescan,
            NamedKey::F11 => Key::Fullscreen,
            _ => return None,
        },
        WinitKey::Character(text) => match text.as_str() {
            "+" | "=" => Key::Plus,
            "-" => Key::Minus,
            "0" => Key::Home,
            "," | "s" | "S" => Key::Settings,
            "o" | "O" => Key::AddFolder,
            "d" | "D" => Key::FindDuplicates,
            "f" | "F" => Key::Fullscreen,
            _ => return None,
        },
        _ => return None,
    })
}
