//! What is particular about videos: how long they are, and playing the one that is open.

use crate::icons::Icon;
use crate::renderer::{video_texture, PhotoQuad, Renderer, Shrinker};
use crate::shape::Effect;
use crate::theme::alpha;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;
use memories_engine::{
    Opened, PhotoId, VideoAsk, VideoCarry, VideoFrame, VideoOnCard, VideoPicture, VideoPlayer,
    VideoState,
};
use memories_gpu::{wgpu, Gpu};
use memories_log::info;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

const PLAY: Id = crate::widgets::Id(1500);
const TIME: Id = crate::widgets::Id(1501);
const MUTE: Id = crate::widgets::Id(1502);
const VOLUME: Id = crate::widgets::Id(1503);
const ELSEWHERE: Id = crate::widgets::Id(1504);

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
/// Most that go on playing beside the one that the user looks at.
const MOST_OTHERS: usize = 3;
/// A video is only opened once the user stays with it for so many seconds.
const STAYING: f64 = 0.1;
/// Seconds until a player has surely done what it was told.
const ANSWER: f64 = 1.0;

/// Whether it should play, which the player has not answered yet.
#[derive(Clone, Copy)]
struct Told {
    on: bool,
    /// Seconds.
    left: f64,
    /// It stood at its end, which the player says until it has begun anew.
    had_ended: bool,
}

impl Told {
    /// What was asked for counts as the state, until the player says the same, or that the
    /// video has ended since then.
    fn until_answered(mut self, state: &mut VideoState, seconds: f64) -> Option<Self> {
        let is_open = state.duration > 0;
        self.left -= seconds * if is_open { 1.0 } else { ANSWER / OPENING };
        self.had_ended &= state.ended;
        let ended = state.ended && !self.had_ended;
        let answered = state.playing == self.on || state.error.is_some() || ended;
        if answered || self.left <= 0.0 {
            return None;
        }
        (state.playing, state.ended) = (self.on, state.ended && !self.on);
        Some(self)
    }
}
/// The same for one that is still opening its file, which can take long.
const OPENING: f64 = 20.0;
/// Once a video has shrunk to this share of where it began to play, it begins again if it
/// grows.
const LEFT: f32 = 0.8;
/// Logical pixels on the longest side of a playing video from which on it can be seen.
pub const SEEN: f32 = 32.0;

/// Sizes at which players give pictures, each larger by a half than the one before, so that a
/// long zoom needs few of them.
fn step_above(longest: f32) -> u32 {
    let mut step = 256.0f32;
    while step < longest.min(16_384.0) {
        step *= 1.5;
    }
    step as u32
}

/// Milliseconds as people write lengths: `0:07`, `12:30` or `1:02:03`.
pub(crate) fn length(milliseconds: u32) -> String {
    let seconds = milliseconds / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

/// Most buffers that a video keeps: one is filled, one waits and one is read by the card.
const MOST_BOATS: usize = 3;

type Harbor = Arc<Mutex<Vec<wgpu::Buffer>>>;

/// The pixels of a picture in memory that the card can read. They were copied there on the
/// thread of the video, which takes 7 ms for one of 4K.
struct Boat {
    buffer: wgpu::Buffer,
    size: [u32; 2],
    /// Where the buffer goes once the card has read it.
    harbor: Harbor,
}

/// Bytes from one row to the next, as the card wants them.
fn row_in_buffer(width: u32) -> u32 {
    (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

impl Boat {
    fn fleet(gpu: Gpu) -> VideoCarry {
        let harbor = Harbor::default();
        Box::new(move |picture| match Self::load(&gpu, &harbor, &picture) {
            Some(boat) => VideoFrame::Carried(Box::new(boat)),
            None => VideoFrame::Pixels(picture),
        })
    }

    fn load(gpu: &Gpu, harbor: &Harbor, picture: &VideoPicture) -> Option<Self> {
        let size = [picture.width, picture.height];
        let own = size[0] as usize * 4;
        let row = row_in_buffer(size[0]) as usize;
        let bytes = row as u64 * size[1] as u64;
        let whole = picture.rgba.len() == own * size[1] as usize;
        if bytes == 0 || !whole || bytes > gpu.device.limits().max_buffer_size {
            return None;
        }
        let mut free = harbor.lock().unwrap_or_else(PoisonError::into_inner);
        free.retain(|buffer| buffer.size() == bytes);
        let known = free.pop();
        drop(free);
        let buffer = known.unwrap_or_else(|| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("video"),
                size: bytes,
                usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: true,
            })
        });
        let mut there = buffer.slice(..).get_mapped_range_mut().ok()?;
        for (i, from) in picture.rgba.chunks_exact(own).enumerate() {
            there.slice(i * row..i * row + own).copy_from_slice(from);
        }
        drop(there);
        buffer.unmap();
        Some(Self {
            buffer,
            size,
            harbor: harbor.clone(),
        })
    }

    fn unload(self, gpu: &Gpu, texture: &wgpu::Texture) {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let from = wgpu::TexelCopyBufferInfo {
            buffer: &self.buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row_in_buffer(self.size[0])),
                rows_per_image: None,
            },
        };
        let extent = wgpu::Extent3d {
            width: self.size[0],
            height: self.size[1],
            depth_or_array_layers: 1,
        };
        encoder.copy_buffer_to_texture(from, texture.as_image_copy(), extent);
        gpu.queue.submit([encoder.finish()]);
        let Self { buffer, harbor, .. } = self;
        let back = buffer.clone();
        buffer.map_async(wgpu::MapMode::Write, .., move |result| {
            let mut free = harbor.lock().unwrap_or_else(PoisonError::into_inner);
            if result.is_ok() && free.len() < MOST_BOATS {
                free.push(back);
            }
        });
    }
}

/// The latest picture on the GPU.
struct Frame {
    texture: wgpu::Texture,
    images: Option<(u32, wgpu::BindGroup)>,
}

/// A video in a window. There is one that the user looks at, and others can still play.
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
    /// It belongs to a photo, which is shown unless it plays.
    live: bool,
    /// The user was told why it cannot be played.
    told: bool,
    /// The user was told why it cannot be heard.
    told_unheard: bool,
    /// Another one is heard.
    quiet: bool,
    player: Option<VideoPlayer>,
    state: VideoState,
    /// The player was told to play or to stop, and has not done so yet. For so many seconds,
    /// that counts more than what it says.
    told_to_play: Option<Told>,
    frame: Option<Frame>,
    /// Textures of the decoder that were opened, by their number.
    opened: Vec<(u64, wgpu::Texture)>,
    /// Its longest side on the screen, as the player knows it.
    longest: u32,
    /// Where the system can open it, if it cannot be played here.
    elsewhere: Option<PathBuf>,
    /// For the case that it turns out that it cannot.
    file: Option<PathBuf>,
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
    pub fn photo(&self) -> Option<PhotoId> {
        self.subject.map(|(_, photo)| photo)
    }

    /// The user looks at another video, or at none. One that plays goes on in `others`, and
    /// comes back from there.
    pub fn turn_to(&mut self, photo: Option<PhotoId>, others: &mut Vec<Self>, now: f64) {
        if photo == self.photo() {
            return;
        }
        let new = Self {
            volume: self.volume,
            muted: self.muted,
            since: now,
            ..Self::default()
        };
        let known = others.iter().position(|own| own.photo() == photo);
        let new = match known {
            Some(at) => Self {
                volume: self.volume,
                muted: self.muted,
                ..others.remove(at)
            },
            None => new,
        };
        let old = std::mem::replace(self, new);
        if old.plays() {
            others.push(old);
        }
        // Decoders need much memory.
        let many = others.len().saturating_sub(MOST_OTHERS);
        others.drain(..many);
    }

    /// The user looks at a photo with a short video.
    pub fn belongs_to_photo(&mut self, live: bool) {
        self.live = live;
    }

    pub fn is_live(&self) -> bool {
        self.live
    }

    pub fn plays(&self) -> bool {
        self.player.is_some() && self.state.playing && !self.state.ended
    }

    /// Several at once cannot be understood, so only one is heard.
    pub fn hush(&mut self, quiet: bool) {
        if self.quiet != quiet {
            self.quiet = quiet;
            let loudness = self.loudness();
            if let Some(player) = &self.player {
                player.ask(VideoAsk::Volume(loudness));
            }
        }
    }

    /// Where it is among other photos. Returns whether it is still there.
    pub fn follow(&mut self, find: impl Fn(PhotoId) -> Option<usize>) -> bool {
        let Some((index, photo)) = &mut self.subject else {
            return true;
        };
        match find(*photo) {
            Some(new) => *index = new,
            None => *self = Self::default(),
        }
        self.subject.is_some()
    }

    /// The video that is open now, if any, after [`Screen::turn_to`]. Returns whether to ask
    /// the engine for it.
    pub fn look_at(&mut self, subject: Option<(usize, PhotoId)>, now: f64) -> Option<PhotoId> {
        self.subject = subject;
        let (_, photo) = subject?;
        if self.asked || now - self.since < STAYING {
            return None;
        }
        self.asked = true;
        Some(photo)
    }

    /// A video that could not be opened is asked for once more.
    pub fn try_again(&mut self) {
        if self.error.is_some() {
            (self.error, self.player, self.told) = (None, None, false);
            (self.state, self.asked) = (VideoState::default(), false);
        }
    }

    pub fn index(&self) -> Option<usize> {
        self.subject.map(|(index, _)| index)
    }

    /// Something can be done with it.
    pub fn is_ready(&self) -> bool {
        self.open && self.player.is_some() && self.state.error.is_none()
    }

    /// `opened` if the user chose it, `seen` if any of it is in the window, and how large it is,
    /// as a share of the size from which on a thumbnail is not enough. It plays from there on,
    /// until nothing of it can be seen.
    pub fn grow(&mut self, opened: bool, seen: bool, share: f32) {
        if self.subject.is_none() {
            return;
        }
        if !seen {
            self.grown = false;
            self.pause();
        } else if !self.grown && share >= 1.0 {
            (self.grown, self.begins, self.idle) = (true, !self.live, 0.0);
        } else if self.grown && share < LEFT {
            (self.grown, self.begins) = (false, false);
        }
        self.open = opened || self.grown || self.plays();
        if self.begins && self.is_ready() {
            self.begins = false;
            if !self.state.playing {
                self.toggle();
            }
        }
    }

    /// Why it cannot be played, once, and not before the user looks at it.
    pub fn news(&mut self) -> Option<String> {
        // Nobody has asked to see the video of a photo.
        if !self.open || self.told || self.live {
            return None;
        }
        self.told = self.error.is_some();
        self.error.clone()
    }

    /// The kind of sound that this computer cannot decode, once, when it plays.
    pub fn unheard(&mut self) -> Option<&'static str> {
        let name = self.state.unheard.filter(|_| self.plays())?;
        (!std::mem::replace(&mut self.told_unheard, true)).then_some(name)
    }

    /// For tests.
    pub fn state(&self) -> &VideoState {
        &self.state
    }

    pub fn opened(&mut self, gpu: &Gpu, photo: PhotoId, opened: Opened) {
        if self.subject.is_none_or(|(_, own)| own != photo) {
            return;
        }
        match opened {
            Opened::Here(player, file) => {
                // On other systems there is no way to hand it over.
                let others = cfg!(any(windows, target_os = "macos", target_os = "linux"));
                self.file = others.then_some(file);
                player.ask(VideoAsk::Volume(self.loudness()));
                player.carry_with(Boat::fleet(gpu.clone()));
                self.player = Some(player);
                self.longest = 0;
            }
            Opened::Elsewhere(path) => self.elsewhere = Some(path),
            Opened::Failed(error) => self.error = Some(error),
            Opened::Still => {}
        }
    }

    fn loudness(&self) -> f32 {
        if self.muted || self.quiet {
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
        let had_ended = self.state.ended;
        if had_ended {
            self.ask(VideoAsk::Seek(0));
            (self.state.ended, self.state.position) = (false, 0);
        }
        let on = !self.state.playing;
        // At once, so that a second tap does the opposite.
        self.state.playing = on;
        self.told_to_play = Some(Told {
            on,
            left: ANSWER,
            had_ended,
        });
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

    /// Pictures with that many pixels on the longest side are needed.
    fn sharpen(&mut self, longest: f32, steady: bool) {
        let Some(player) = &self.player else { return };
        // A sharper one at once, but in few steps, because each takes a moment. A smaller one
        // only saves work, so it waits for the camera.
        let longest = step_above(longest);
        if longest > self.longest || steady && longest < self.longest {
            self.longest = longest;
            player.ask(VideoAsk::Longest(longest));
        }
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
        if self.player.is_none() {
            let waits = self.live && self.idle < PATIENCE;
            self.shown = (!self.live || waits) as u32 as f32;
            return self.subject.is_some() && !self.asked || waits;
        }
        self.sharpen(longest, steady);
        let Some(player) = &self.player else {
            return false;
        };
        if let Some(mut state) = player.state() {
            let told = self.told_to_play.take();
            self.told_to_play = told.and_then(|told| told.until_answered(&mut state, seconds));
            if !state.decoder.is_empty() && state.decoder != self.state.decoder {
                info!("a video is decoded by {}", state.decoder);
            }
            if let Some(error) = state.error.clone().filter(|_| self.error.is_none()) {
                self.error = Some(error);
            }
            self.state = state;
        }
        let picture = player.picture();
        let _scope = picture
            .is_some()
            .then(|| memories_profile::scope("frame: video picture"));
        match picture {
            Some(VideoFrame::Pixels(picture)) => {
                let (width, height) = (picture.width.max(1), picture.height.max(1));
                let whole = picture.rgba.len() == width as usize * height as usize * 4;
                if let Some(texture) = self.texture(gpu, [width, height]).filter(|_| whole) {
                    write(gpu, &texture, &picture.rgba);
                    shrinker.run(gpu, &texture);
                }
            }
            Some(VideoFrame::OnCard(picture)) => self.bring(gpu, shrinker, picture),
            Some(VideoFrame::Carried(boat)) => {
                let boat = boat.downcast::<Boat>().ok();
                let texture = boat.as_ref().and_then(|boat| self.texture(gpu, boat.size));
                if let (Some(boat), Some(texture)) = (boat, texture) {
                    boat.unload(gpu, &texture);
                    shrinker.run(gpu, &texture);
                }
            }
            None => {}
        }
        let stays = !self.state.playing && !self.live;
        let wanted = stays || self.idle < PATIENCE || self.dragged.is_some();
        let goal = wanted as u32 as f32;
        let step = (seconds / FADING) as f32;
        self.shown += (goal - self.shown).clamp(-step, step);
        self.shown != goal || self.state.playing || self.live && wanted
    }

    /// For pictures of this size. The last one is used again if it can be.
    fn texture(&mut self, gpu: &Gpu, [width, height]: [u32; 2]) -> Option<wgpu::Texture> {
        if width.max(height) > gpu.device.limits().max_texture_dimension_2d {
            return None;
        }
        let size = |t: &wgpu::Texture| [t.width(), t.height()];
        if self.frame.as_ref().map(|frame| size(&frame.texture)) != Some([width, height]) {
            self.frame = Some(Frame {
                texture: video_texture(gpu, width, height),
                images: None,
            });
        }
        self.frame.as_ref().map(|frame| frame.texture.clone())
    }

    /// Takes a picture that is on the card already, where it stays.
    fn bring(&mut self, gpu: &Gpu, shrinker: &Shrinker, picture: VideoOnCard) {
        let size = [picture.width, picture.height];
        let known = self.opened.iter().find(|(id, _)| *id == picture.id);
        let from = match known {
            Some((_, texture)) => texture.clone(),
            None => {
                // SAFETY: it is one of this size, whose decoder waits until it is written, and
                // until `picture` is dropped before it is written again.
                let Some(new) = (unsafe { gpu.open_shared(picture.handle, size) }) else {
                    if let Some(player) = &self.player {
                        player.ask(VideoAsk::Pixels);
                    }
                    return;
                };
                // Those of another size are not used any more.
                self.opened
                    .retain(|(_, old)| [old.width(), old.height()] == size);
                self.opened.push((picture.id, new.clone()));
                new
            }
        };
        if let Some(texture) = self.texture(gpu, size) {
            shrinker.bring(gpu, &from, &texture, move || drop(picture));
            shrinker.run(gpu, &texture);
        }
    }

    /// The picture, given how the photo in its place would be drawn in full.
    pub fn quad(&self, photo: &PhotoQuad) -> Option<PhotoQuad> {
        let covers = self.open && (!self.live || self.plays());
        self.frame.as_ref().filter(|_| covers)?;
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
        let failed = self.error.is_some() || self.state.error.is_some();
        let other = self.file.as_ref().filter(|_| failed);
        let elsewhere = self.elsewhere.as_ref().or(other).cloned();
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
    fn a_video_that_was_told_to_play_can_have_ended_since() {
        let says = |playing, ended| VideoState {
            duration: 3000,
            playing,
            ended,
            ..Default::default()
        };
        let told = |had_ended| Told {
            on: true,
            left: ANSWER,
            had_ended,
        };
        // It has not begun yet, but looks as if it had.
        let mut state = says(false, false);
        let told_still = told(false).until_answered(&mut state, 0.01);
        assert!(state.playing);
        // The first answer can be that it is over already.
        let mut state = says(false, true);
        let after = told_still.unwrap().until_answered(&mut state, 0.01);
        assert!(after.is_none() && state.ended && !state.playing);
        // The end before that is old news, until it has left it.
        let mut state = says(false, true);
        let again = told(true).until_answered(&mut state, 0.01).unwrap();
        assert!(state.playing && !state.ended);
        let again = again.until_answered(&mut says(false, false), 0.01).unwrap();
        assert!(again.until_answered(&mut says(false, true), 0.01).is_none());
    }
}
