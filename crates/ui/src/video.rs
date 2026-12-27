//! What is particular about videos: how long they are, and playing the one that is open.

use crate::icons::Icon;
use crate::renderer::{original_texture, PhotoQuad, Renderer, Shrinker};
use crate::shape::Effect;
use crate::theme::alpha;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;
use memories_engine::{Opened, PhotoId, VideoAsk, VideoPlayer, VideoState};
use memories_gpu::{wgpu, Gpu};
use memories_log::info;
use std::path::PathBuf;

const PLAY: Id = 1500;
const TIME: Id = 1501;
const MUTE: Id = 1502;
const VOLUME: Id = 1503;
const ELSEWHERE: Id = 1504;

/// Logical pixels.
const PADDING: f32 = 8.0;
const GAP: f32 = 8.0;
const WIDEST: f32 = 720.0;
const CLOCK: f32 = 104.0;
/// With less room, the volume can only be switched off.
const ROOM_FOR_VOLUME: f32 = 480.0;
const VOLUME_WIDTH: f32 = 96.0;
/// Seconds until the controls of a video that plays are out of its way.
const PATIENCE: f64 = 2.5;
/// Seconds to appear, and to disappear.
const FADING: f64 = 0.2;
/// What the arrow keys do: milliseconds, and share of the volume.
const STEP: i64 = 5000;
const LOUDER: f32 = 0.1;
/// A video is only opened once the user stays with it for so many seconds.
const STAYING: f64 = 0.1;
/// Once a video has shrunk to this share of where it began to play, it stops.
const LEFT: f32 = 0.8;

/// Milliseconds as people write lengths: `0:07`, `12:30` or `1:02:03`.
pub(crate) fn length(milliseconds: u32) -> String {
    let seconds = milliseconds / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

/// The latest picture on the GPU.
struct Frame {
    texture: wgpu::Texture,
    images: Option<(u32, wgpu::BindGroup)>,
}

/// The video that is open in a window.
#[derive(Default)]
pub struct Screen {
    /// By its place in the scene.
    subject: Option<(usize, PhotoId)>,
    since: f64,
    asked: bool,
    /// The user looks at it. Until then, it is only made ready.
    open: bool,
    /// It has grown beyond its thumbnail, so it plays unless the user says something else.
    grown: bool,
    /// It begins to play as soon as it can.
    begins: bool,
    /// The user was told why it cannot be played.
    told: bool,
    player: Option<VideoPlayer>,
    state: VideoState,
    frame: Option<Frame>,
    /// Its longest side on the screen, as the player knows it.
    longest: u32,
    /// Where the system can open it, if it cannot be played here.
    elsewhere: Option<PathBuf>,
    error: Option<String>,
    /// Stay for the next video.
    volume: Option<f32>,
    muted: bool,
    /// Share of the length, while the user drags.
    dragged: Option<f32>,
    /// Of the controls.
    shown: f32,
    idle: f64,
}

/// What the user wants to do with it outside of this.
pub enum Wish {
    OpenElsewhere(PathBuf),
}

impl Screen {
    /// The video that is open now, if any. Another one ends the one before. Returns
    /// whether to ask the engine for it.
    pub fn look_at(&mut self, subject: Option<(usize, PhotoId)>, now: f64) -> Option<PhotoId> {
        if subject.map(|(_, photo)| photo) != self.subject.map(|(_, photo)| photo) {
            *self = Self {
                volume: self.volume,
                muted: self.muted,
                since: now,
                ..Self::default()
            };
        }
        self.subject = subject;
        let (_, photo) = subject?;
        if self.asked || now - self.since < STAYING {
            return None;
        }
        self.asked = true;
        Some(photo)
    }

    pub fn index(&self) -> Option<usize> {
        self.subject.map(|(index, _)| index)
    }

    /// Something can be done with it.
    pub fn is_ready(&self) -> bool {
        self.open && self.player.is_some() && self.state.error.is_none()
    }

    /// `opened` if the user chose it, and how large it is, as a share of the size from which
    /// on a thumbnail is not enough. It plays from there on, and stops when it is left.
    pub fn grow(&mut self, opened: bool, share: f32) {
        if self.subject.is_none() {
            return;
        }
        if !self.grown && share >= 1.0 {
            (self.grown, self.begins, self.idle) = (true, true, 0.0);
        } else if self.grown && share < LEFT {
            (self.grown, self.begins) = (false, false);
            self.pause();
        }
        self.open = opened || self.grown;
        if self.begins && self.is_ready() {
            self.begins = false;
            if !self.state.playing {
                self.toggle();
            }
        }
    }

    /// Why it cannot be played, once, and not before the user looks at it.
    pub fn news(&mut self) -> Option<String> {
        if !self.open || self.told {
            return None;
        }
        self.told = self.error.is_some();
        self.error.clone()
    }

    /// For tests.
    pub fn state(&self) -> &VideoState {
        &self.state
    }

    pub fn opened(&mut self, photo: PhotoId, opened: Opened) {
        if self.subject.is_none_or(|(_, own)| own != photo) {
            return;
        }
        match opened {
            Opened::Here(player) => {
                player.ask(VideoAsk::Volume(self.loudness()));
                self.player = Some(player);
                self.longest = 0;
            }
            Opened::Elsewhere(path) => self.elsewhere = Some(path),
            Opened::Failed(error) => self.error = Some(error),
        }
    }

    fn loudness(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            self.volume.unwrap_or(1.0)
        }
    }

    fn ask(&mut self, ask: VideoAsk) {
        if let Some(player) = &self.player {
            player.ask(ask);
        }
        self.idle = 0.0;
    }

    pub fn toggle(&mut self) {
        if !self.is_ready() {
            return;
        }
        if self.state.ended {
            self.ask(VideoAsk::Seek(0));
            (self.state.ended, self.state.position) = (false, 0);
        }
        let on = !self.state.playing;
        // At once, so that a second tap does the opposite.
        self.state.playing = on;
        self.ask(VideoAsk::Play(on));
    }

    pub fn pause(&mut self) {
        self.begins = false;
        if self.state.playing {
            self.toggle();
        }
    }

    /// The user has moved the mouse or touched something.
    pub fn stir(&mut self) {
        self.idle = 0.0;
    }

    /// Takes what is new. `longest` is the longest side on the screen, in pixels. Returns
    /// whether something changes by itself.
    pub fn update(
        &mut self,
        gpu: &Gpu,
        shrinker: &Shrinker,
        longest: f32,
        seconds: f64,
        steady: bool,
    ) -> bool {
        self.idle += seconds;
        let Some(player) = &self.player else {
            self.shown = 1.0;
            return self.subject.is_some() && !self.asked;
        };
        // Not while the camera moves: a new size takes a moment.
        let longest = (longest.max(16.0) as u32).next_multiple_of(64);
        if steady && self.longest != longest {
            self.longest = longest;
            player.ask(VideoAsk::Longest(longest));
        }
        if let Some(state) = player.state() {
            if !state.decoder.is_empty() && state.decoder != self.state.decoder {
                info!("a video is decoded by {}", state.decoder);
            }
            if let Some(error) = state.error.clone().filter(|_| self.error.is_none()) {
                self.error = Some(error);
            }
            self.state = state;
        }
        if let Some(picture) = player.picture() {
            let size = |t: &wgpu::Texture| (t.width(), t.height());
            let (width, height) = (picture.width.max(1), picture.height.max(1));
            let limit = gpu.device.limits().max_texture_dimension_2d;
            let whole = picture.rgba.len() == width as usize * height as usize * 4;
            if whole && width.max(height) <= limit {
                if self.frame.as_ref().map(|frame| size(&frame.texture)) != Some((width, height)) {
                    self.frame = Some(Frame {
                        texture: original_texture(gpu, width, height, 1),
                        images: None,
                    });
                }
                if let Some(frame) = &self.frame {
                    write(gpu, &frame.texture, &picture.rgba);
                    shrinker.run(gpu, &frame.texture);
                }
            }
        }
        let wanted = !self.state.playing || self.idle < PATIENCE || self.dragged.is_some();
        let goal = wanted as u32 as f32;
        let step = (seconds / FADING) as f32;
        self.shown += (goal - self.shown).clamp(-step, step);
        self.shown != goal || self.state.playing
    }

    /// The picture, given how the photo in its place would be drawn in full.
    pub fn quad(&self, photo: &PhotoQuad) -> Option<PhotoQuad> {
        self.frame.as_ref().filter(|_| self.open)?;
        Some(PhotoQuad {
            uv: [0.0, 0.0, 1.0, 1.0],
            layer: 0,
            // Players turn it upright.
            turn: photo.turn & !255 | 1,
            bounds: [0.0, 0.0, 1.0, 1.0],
            ..*photo
        })
    }

    /// Call before [`Screen::images`], after the quads were uploaded.
    pub fn bind(&mut self, gpu: &Gpu, renderer: &Renderer) {
        if let Some(frame) = &mut self.frame {
            let made = frame.images.as_ref().map(|(made, _)| *made);
            if made != Some(renderer.generation) {
                let group = renderer.image_group(gpu, &frame.texture, None);
                frame.images = Some((renderer.generation, group));
            }
        }
    }

    pub fn images(&self) -> Option<&wgpu::BindGroup> {
        Some(&self.frame.as_ref()?.images.as_ref()?.1)
    }

    /// The controls, in the middle of the bottom of `area` and above `below`.
    pub fn draw(&mut self, ui: &mut Widgets, area: Rect, below: &[Rect]) -> Option<Wish> {
        self.subject.filter(|_| self.open)?;
        let s = ui.scale;
        let (padding, gap, target) = (PADDING * s, GAP * s, TARGET * s);
        let elsewhere = self.elsewhere.clone();
        let width = match elsewhere {
            Some(_) => 280.0 * s,
            None if self.player.is_some() && self.error.is_none() => WIDEST * s,
            None => return None,
        };
        let width = width.min(area.w - 2.0 * gap);
        let height = target + 2.0 * padding;
        let mut rect = Rect::new(
            area.x + (area.w - width) / 2.0,
            area.y + area.h - height,
            width,
            height,
        );
        // Each one moves it up at most once.
        for _ in below {
            let around = rect.inset(-4.0 * s);
            if let Some(other) = below.iter().find(|other| other.overlaps(&around)) {
                rect.y = other.y - 4.5 * s - rect.h;
            }
        }
        if width < 3.0 * target || rect.y < area.y || self.shown == 0.0 {
            return None;
        }
        ui.shapes.effect(Effect {
            origin: rect.center(),
            scale: 1.0,
            opacity: self.shown,
            turn: 0.0,
        });
        ui.surface(rect, 16.0);
        let (mut left, y) = (rect.x + padding, rect.y + padding);
        let mut right = rect.x + rect.w - padding;
        let mut wish = None;
        if let Some(path) = elsewhere {
            let button = Rect::new(left, y, right - left, target);
            if ui.button(ELSEWHERE, button, None, "Play in another program", true) {
                wish = Some(Wish::OpenElsewhere(path));
            }
            ui.shapes.effect(Effect::NONE);
            return wish;
        }

        let icon = if self.state.playing {
            Icon::Pause
        } else {
            Icon::Play
        };
        if ui.plain_button(PLAY, Rect::new(left, y, target, target), icon) {
            self.toggle();
        }
        left += target + gap;
        if self.state.has_sound {
            if width > ROOM_FOR_VOLUME * s {
                let track = Rect::new(right - VOLUME_WIDTH * s, y, VOLUME_WIDTH * s, target);
                let now = self.loudness();
                if let Some(to) = slide(ui, VOLUME, track, now, LOUDER).0 {
                    (self.volume, self.muted) = (Some(to), to == 0.0);
                    self.ask(VideoAsk::Volume(to));
                }
                right = track.x - gap;
            }
            let icon = if self.loudness() == 0.0 {
                Icon::Muted
            } else {
                Icon::Sound
            };
            let button = Rect::new(right - target, y, target, target);
            if ui.plain_button(MUTE, button, icon) {
                self.muted = self.loudness() > 0.0;
                if !self.muted && self.volume == Some(0.0) {
                    self.volume = Some(1.0);
                }
                self.ask(VideoAsk::Volume(self.loudness()));
            }
            right = button.x - gap;
        }

        let all = self.state.duration.max(1);
        let mut at = self.state.position as f32 / all as f32;
        if right - left > (CLOCK + 80.0) * s {
            let shown = self.dragged.map_or(self.state.position, |share| {
                (share as f64 * all as f64) as u32
            });
            let text = format!("{} / {}", length(shown), length(self.state.duration));
            let wide = ui.text.width(&text, 13.0 * s);
            let x = right - wide - 4.0 * s;
            ui.label(&text, x, y + target / 2.0, wide + s, 13.0, 0.9);
            right -= CLOCK * s + gap;
        }
        let track = Rect::new(left, y, (right - left).max(target), target);
        at = self.dragged.unwrap_or(at);
        let share = STEP as f32 / all as f32;
        let (to, held) = slide(ui, TIME, track, at, share);
        if let Some(to) = to {
            self.ask(VideoAsk::Seek((to as f64 * all as f64) as u32));
        }
        self.dragged = to.filter(|_| held);
        ui.shapes.effect(Effect::NONE);
        wish
    }
}

/// A line with a dot on it that can be dragged, tapped, and moved with the arrow keys by
/// `step`. Returns the new place from 0 to 1, and whether it is still being dragged.
fn slide(ui: &mut Widgets, id: Id, rect: Rect, at: f32, step: f32) -> (Option<f32>, bool) {
    let s = ui.scale;
    let held = ui.track(id, rect);
    let radius = (6.0 + 1.5 * held.reaction) * s;
    let (from, width) = (rect.x + 8.0 * s, (rect.w - 16.0 * s).max(1.0));
    let to = match held.at {
        Some([x, _]) => Some((x - from) / width),
        None if held.nudge != 0 => Some(at + held.nudge as f32 * step),
        None => None,
    };
    let to = to.map(|to| to.clamp(0.0, 1.0));
    let (at, middle) = (to.unwrap_or(at).clamp(0.0, 1.0), rect.center()[1]);
    let line = |part: f32| Rect::new(from, middle - 2.0 * s, width * part, 4.0 * s);
    let theme = ui.theme;
    ui.shapes
        .rounded(line(1.0), 2.0 * s, alpha(theme.ink, 0.25));
    ui.shapes.rounded(line(at), 2.0 * s, theme.accent);
    let dot = [from + width * at, middle];
    ui.shapes
        .circle(dot, radius, theme.accent, 0.0, theme.accent);
    (to, held.dragged)
}

pub(crate) fn write(gpu: &Gpu, texture: &wgpu::Texture, rgba: &[u8]) {
    gpu.queue.write_texture(
        texture.as_image_copy(),
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(texture.width() * 4),
            rows_per_image: None,
        },
        wgpu::Extent3d {
            width: texture.width(),
            height: texture.height(),
            depth_or_array_layers: 1,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_are_easy_to_read() {
        let texts = [0, 7_999, 750_000, 3_723_000, u32::MAX].map(length);
        assert_eq!(texts, ["0:00", "0:07", "12:30", "1:02:03", "1193:02:47"]);
    }
}
