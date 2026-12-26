//! Full screen on several screens at a time. The first window stays the one where everything
//! happens; the others only show their part of its picture. See `screens.rs` in `ui`.

use crate::window::{configure, text, GpuParts};
use memories_gpu::wgpu;
use memories_log::warn;
use memories_ui::screens::{arrange, Canvas, Screen};
use memories_ui::Viewer;
use std::sync::Arc;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::monitor::MonitorHandle;
use winit::window::{Fullscreen, Window, WindowId};

pub struct Span {
    pub canvas: Canvas,
    /// Of the first window.
    corner: [u32; 2],
    home: [u32; 2],
    parts: Vec<Part>,
}

/// A window that shows a part of the picture on another screen.
struct Part {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    corner: [u32; 2],
}

/// The name that the system has for a screen, and where it is, because two of the same kind
/// have the same name.
pub fn screen_name(screen: &MonitorHandle) -> String {
    let at = screen.position();
    let name = screen.name().unwrap_or_default();
    format!("{name} at {}, {}", at.x, at.y)
}

/// Such as `900x600+0+0,700x600+900+0`: for trying this out on a computer with one screen. The
/// windows are where these screens would be.
const PRETENDED: &str = "MEMORIES_SCREENS";

fn pretended() -> Option<Vec<Screen>> {
    let text = std::env::var(PRETENDED).ok()?;
    let screen = |text: &str| {
        let (size, place) = text.split_once('+')?;
        let ((width, height), (x, y)) = (size.split_once('x')?, place.split_once('+')?);
        Some(Screen {
            name: text.into(),
            label: format!("Pretended  ·  {width} × {height}"),
            at: [x.parse().ok()?, y.parse().ok()?],
            size: [width.parse().ok()?, height.parse().ok()?],
        })
    };
    text.split(',').map(screen).collect()
}

/// All that there are, for the settings.
pub fn screens(event_loop: &ActiveEventLoop) -> Vec<Screen> {
    if let Some(screens) = pretended() {
        return screens;
    }
    let all = event_loop.available_monitors().map(|monitor| {
        let (at, size) = (monitor.position(), monitor.size());
        let name = monitor.name().unwrap_or_default();
        Screen {
            name: screen_name(&monitor),
            label: format!("{name}  ·  {} × {}", size.width, size.height),
            at: [at.x, at.y],
            size: [size.width, size.height],
        }
    });
    let mut all: Vec<Screen> = all.filter(|s| s.size[0] > 0 && s.size[1] > 0).collect();
    all.sort_by_key(|screen| screen.at);
    all
}

impl Span {
    /// Opens a window on each screen but the first one, which `home` fills.
    pub fn open(
        event_loop: &ActiveEventLoop,
        gpu: &GpuParts,
        home: &Window,
        screens: &[Screen],
    ) -> Result<Self, String> {
        let place = arrange(screens);
        let canvas = Canvas::new(gpu.gpu, gpu.format, place.size);
        let canvas = canvas.ok_or("These screens together are too large for the graphics card")?;
        let pretended = pretended().is_some();
        let find = |screen: &Screen| {
            let mut all = event_loop.available_monitors();
            all.find(|monitor| screen_name(monitor) == screen.name)
        };
        let mut parts = Vec::new();
        for (screen, corner) in screens.iter().zip(&place.corners).skip(1) {
            let full = match find(screen) {
                Some(monitor) => Some(Fullscreen::Borderless(Some(monitor))),
                None if pretended => None,
                None => return Err("One of the screens is not there".into()),
            };
            let attributes = Window::default_attributes()
                .with_title("Memories")
                .with_decorations(false)
                .with_position(PhysicalPosition::new(screen.at[0], screen.at[1]))
                .with_inner_size(PhysicalSize::new(screen.size[0], screen.size[1]))
                .with_fullscreen(full);
            let window = Arc::new(event_loop.create_window(attributes).map_err(text)?);
            let surface = gpu.instance.create_surface(window.clone()).map_err(text)?;
            let (mut config, format) = configure(gpu.gpu, &surface, &window)?;
            if format != gpu.format {
                return Err("One of the screens needs another color format".into());
            }
            // No screen waits for another one, which can be slower.
            let modes = surface.get_capabilities(&gpu.gpu.adapter).present_modes;
            if modes.contains(&wgpu::PresentMode::Mailbox) {
                config.present_mode = wgpu::PresentMode::Mailbox;
                surface.configure(&gpu.gpu.device, &config);
            }
            parts.push(Part {
                window,
                surface,
                config,
                corner: *corner,
            });
        }
        if pretended {
            let [w, h] = screens[0].size;
            home.set_outer_position(PhysicalPosition::new(screens[0].at[0], screens[0].at[1]));
            let _ = home.request_inner_size(PhysicalSize::new(w, h));
        } else {
            home.set_fullscreen(Some(Fullscreen::Borderless(find(&screens[0]))));
        }
        Ok(Self {
            canvas,
            corner: place.corners[0],
            home: screens[0].size,
            parts,
        })
    }

    /// Everything is laid out for all screens, with the controls on the first one.
    pub fn fit(&self, viewer: &mut Viewer, scale: f32) {
        let size = self.canvas.size().map(|side| side as f32);
        viewer.resize(size, scale);
        let home = self.home.map(|side| side as f32);
        let [x, y] = self.corner.map(|side| side as f32);
        viewer.set_insets([x, y, size[0] - x - home[0], size[1] - y - home[1]]);
        viewer.set_room(Some(home));
    }

    /// Where the window begins in the picture.
    pub fn corner_of(&self, id: WindowId) -> [f32; 2] {
        let part = self.parts.iter().find(|part| part.window.id() == id);
        part.map_or(self.corner, |part| part.corner)
            .map(|side| side as f32)
    }

    pub fn has(&self, id: WindowId) -> bool {
        self.parts.iter().any(|part| part.window.id() == id)
    }

    pub fn windows(&self) -> impl Iterator<Item = &Window> {
        self.parts.iter().map(|part| &*part.window)
    }

    pub fn has_focus(&self) -> bool {
        self.windows().any(Window::has_focus)
    }

    /// One of the other windows has another size now.
    pub fn resize(&mut self, gpu: &GpuParts, id: WindowId) {
        let Some(part) = self.parts.iter_mut().find(|part| part.window.id() == id) else {
            return;
        };
        let size = part.window.inner_size();
        if size.width > 0 && size.height > 0 {
            (part.config.width, part.config.height) = (size.width, size.height);
            part.surface.configure(&gpu.gpu.device, &part.config);
        }
    }

    /// Shows the picture, which was just drawn, on all screens. `home` is that of the first
    /// window.
    pub fn show(&self, gpu: &GpuParts, home: &wgpu::TextureView) {
        use wgpu::CurrentSurfaceTexture as Current;
        self.canvas.show(gpu.gpu, home, self.corner);
        for part in &self.parts {
            let texture = match part.surface.get_current_texture() {
                Current::Success(texture) | Current::Suboptimal(texture) => texture,
                Current::Outdated | Current::Lost => {
                    part.surface.configure(&gpu.gpu.device, &part.config);
                    part.window.request_redraw();
                    continue;
                }
                other => {
                    if !matches!(other, Current::Occluded | Current::Timeout) {
                        warn!("one of the screens cannot be drawn to");
                    }
                    continue;
                }
            };
            let view = texture.texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(gpu.format),
                ..Default::default()
            });
            self.canvas.show(gpu.gpu, &view, part.corner);
            part.window.pre_present_notify();
            gpu.gpu.queue.present(texture);
        }
    }
}
