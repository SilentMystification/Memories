//! Which photos are visible, which images they are drawn with, and which
//! images are missing.

use crate::camera::{Camera, Movement};
use crate::motion::{Motion, FARTHEST};
use crate::originals::{self, Candidate};
use crate::overlay::Originals;
use crate::renderer::{original_texture, Draw, PhotoQuad, Pieces, Renderer, Shrinker, BARE};
use crate::versions::Versions;
use crate::{Point, Rect};
use memories_codec::bc1;
use memories_engine::{
    Original, PhotoId, Scene, Shortage, Source, Thumb, ThumbSize, TinyLines, Want, TINY_LINE,
    TINY_LINE_BYTES,
};
use memories_gpu::{wgpu, Gpu};
use memories_log::debug;
use memories_profile::scope;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::Range;

/// Photos larger than this many pixels are drawn one by one. Smaller ones come
/// from the base layer, which always holds the whole library.
const DETAIL_PX: f64 = 12.0;
/// The base layer stays visible below the others up to this size.
const BASE_PX: f64 = 64.0;
/// Below this size only some of the photos are drawn, but larger, so that the
/// whole library at a glance costs no more than a part of it.
const SMALLEST_PX: f64 = 1.5;
/// Photos of a view that are looked at for whether they have a thumbnail, and most that
/// are asked for at a time.
const MOST_LOOKED_AT: usize = 4000;
const MOST_UNMADE: usize = 256;
/// From this size on, the file of a photo is loaded if it has no thumbnail yet.
const WITHOUT_THUMB: f32 = 96.0;
/// Lower ranks are for the photo that the user points at, and those around it.
const FIRST_RANKS: u32 = 10_000;
/// Seconds for a sharper image to replace a softer one.
const FADE: f64 = 0.18;
/// And for an original over something so soft that everybody would see it change at once.
const SLOWEST_FADE: f64 = 0.35;
/// Seconds for which an image counts as still on screen. Several windows take
/// turns drawing.
const IN_USE: f64 = 0.25;
/// Bytes uploaded per frame. More would delay the frame.
const UPLOAD_BUDGET: usize = 8 << 20;
/// Limits for decoded originals on the GPU.
const MAX_ORIGINALS: usize = 32;
/// The longest side of an original of which only a part is shown.
const PART_PX: f32 = if cfg!(any(target_os = "android", target_os = "ios")) {
    800.0
} else {
    1600.0
};
/// Most such parts at a time that are from originals.
const MOST_PARTS: usize = if cfg!(any(target_os = "android", target_os = "ios")) {
    12
} else {
    24
};
/// Most originals that are loaded for one view.
const MAX_REQUESTED: usize = 12;

/// Bytes of originals to keep on a GPU of this kind.
fn original_limit(kind: wgpu::DeviceType) -> u64 {
    if cfg!(any(target_os = "android", target_os = "ios")) {
        // Phones end apps that take too much.
        160 << 20
    } else if kind == wgpu::DeviceType::DiscreteGpu {
        // Room for a few photos of 60 megapixels with all their pixels.
        1 << 30
    } else {
        // Shares its memory with everything else.
        512 << 20
    }
}
/// Bytes of originals copied to the GPU per frame.
pub(crate) const ORIGINAL_BUDGET: usize = 24 << 20;
const LAYERS: u32 = 3;

/// Whether the GPU can draw BC1 directly. If not, it is unpacked first.
#[derive(Clone, Copy, PartialEq)]
struct Format {
    compressed: bool,
}

impl Format {
    fn texture(self) -> wgpu::TextureFormat {
        if self.compressed {
            wgpu::TextureFormat::Bc1RgbaUnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8UnormSrgb
        }
    }

    /// Uploads BC1 data to a block-aligned place.
    fn write(
        self,
        gpu: &Gpu,
        texture: &wgpu::Texture,
        [x, y, layer]: [u32; 3],
        [width, height]: [u32; 2],
        bc1: &[u8],
    ) {
        let (blocks_x, blocks_y) = (width.div_ceil(4), height.div_ceil(4));
        let (size, row, unpacked);
        let data = if self.compressed {
            size = [blocks_x * 4, blocks_y * 4];
            row = blocks_x * 8;
            bc1
        } else {
            size = [width, height];
            row = width * 4;
            let image = bc1::decode(bc1, width, height);
            let pixels = image.rgb.as_chunks::<3>().0.iter();
            unpacked = pixels
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect::<Vec<u8>>();
            &unpacked
        };
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: layer },
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
        );
    }
}

fn atlas(gpu: &Gpu, label: &str, format: Format, side: [u32; 2], layers: u32) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: side[0],
            height: side[1],
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: format.texture(),
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

struct Slot {
    index: u32,
    width: u32,
    height: u32,
    /// Which version of the photo it shows.
    key: u64,
    last_used: f64,
    loaded: f64,
}

/// For numbers that the program itself gives, which nobody can choose to be slow. Some of
/// these are looked for several times for each photo of each frame.
#[derive(Default)]
struct NumberHasher(u64);

impl Hasher for NumberHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|byte| self.write_u64((*byte).into()));
    }

    fn write_u8(&mut self, number: u8) {
        self.write_u64(number.into());
    }

    fn write_u64(&mut self, number: u64) {
        // The upper bits are mixed best, and the table uses both ends.
        let mixed = (self.0 ^ number).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = mixed ^ mixed >> 32;
    }
}

type Numbered<K, V> = HashMap<K, V, BuildHasherDefault<NumberHasher>>;

/// Images of one [`ThumbSize`], in equal square places of one texture.
struct Tier {
    px: u32,
    side: u32,
    texture: wgpu::Texture,
    group: Option<(u32, wgpu::BindGroup)>,
    slots: Numbered<PhotoId, Slot>,
    free: Vec<u32>,
}

impl Tier {
    fn new(gpu: &Gpu, size: ThumbSize, format: Format) -> Self {
        // Unpacked images need eight times the memory.
        let side = if format.compressed { 4096 } else { 2048 };
        let per_line = side / size.px();
        Self {
            px: size.px(),
            side,
            texture: atlas(gpu, "thumbnails", format, [side; 2], LAYERS),
            group: None,
            slots: Numbered::default(),
            free: (0..per_line * per_line * LAYERS).rev().collect(),
        }
    }

    fn place(&self, index: u32) -> [u32; 3] {
        let per_line = self.side / self.px;
        let line = index / per_line;
        [
            index % per_line * self.px,
            line % per_line * self.px,
            line / per_line,
        ]
    }

    /// Finds room, evicting images that no window has just drawn.
    fn allocate(&mut self, now: f64) -> Option<u32> {
        if self.free.is_empty() {
            let mut old: Vec<(f64, PhotoId)> = self
                .slots
                .iter()
                .filter(|(_, slot)| now - slot.last_used > IN_USE)
                .map(|(photo, slot)| (slot.last_used, *photo))
                .collect();
            // Several at once, so that this search is rare.
            let count = (old.len() / 4).max(1).min(old.len());
            old.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            for (_, photo) in &old[..count] {
                self.free
                    .extend(self.slots.remove(photo).map(|slot| slot.index));
            }
        }
        self.free.pop()
    }

    fn quad(&self, slot: &Slot) -> (Texels, u32) {
        let [x, y, layer] = self.place(slot.index);
        let corner = [x, y].map(|v| v as f32);
        let size = [slot.width, slot.height].map(|v| v as f32);
        (Texels::part(corner, size, self.side as f32), layer)
    }
}

/// The part of a texture that is one image.
#[derive(Clone, Copy)]
struct Texels {
    uv: [f32; 4],
    bounds: [f32; 4],
}

impl Texels {
    const WHOLE: Self = Self {
        uv: [0.0, 0.0, 1.0, 1.0],
        bounds: [0.0, 0.0, 1.0, 1.0],
    };

    /// An image of `size` pixels at `corner` of a square atlas of `side` pixels.
    /// It covers its place exactly, as an original does, so that one can fade
    /// into the other without moving. Sampling stays half a pixel inside.
    fn part([x, y]: [f32; 2], [w, h]: [f32; 2], side: f32) -> Self {
        Self {
            uv: [x, y, x + w, y + h].map(|v| v / side),
            bounds: [x + 0.5, y + 0.5, x + w - 0.5, y + h - 0.5].map(|v| v / side),
        }
    }

    /// Only a part of it, as shares of its sides.
    fn only(self, [left, top, right, bottom]: [f32; 4]) -> Self {
        let [x0, y0, x1, y1] = self.uv;
        let (x, y) = (|at: f32| x0 + at * (x1 - x0), |at: f32| y0 + at * (y1 - y0));
        Self {
            uv: [x(left), y(top), x(right), y(bottom)],
            ..self
        }
    }
}

struct Texture {
    texture: wgpu::Texture,
    /// See [`Original::key`].
    key: u64,
    group: Option<(u32, wgpu::BindGroup)>,
    /// EXIF orientation of the stored pixels.
    orientation: u32,
}

impl Texture {
    /// With the smaller versions, which add a third.
    fn bytes(texture: &wgpu::Texture) -> u64 {
        texture.width() as u64 * texture.height() as u64 * 16 / 3
    }
}

struct Sharp {
    image: Texture,
    /// The softer original that this one is fading in over.
    old: Option<Texture>,
    longest: u32,
    full: bool,
    /// See [`Original::substitute`].
    substitute: bool,
    last_used: f64,
    /// When it was first drawn, which is when it starts to fade in.
    shown: Option<f64>,
    /// Seconds that this takes, see [`fade_over`].
    fades: f64,
}

impl Sharp {
    fn bytes(&self) -> u64 {
        let old = self
            .old
            .as_ref()
            .map_or(0, |old| Texture::bytes(&old.texture));
        Texture::bytes(&self.image.texture) + old
    }

    /// How much of it shows, once it has been drawn.
    fn opacity(&self, now: f64) -> Option<f32> {
        let share = ((now - self.shown?) / self.fades).clamp(0.0, 1.0) as f32;
        // Begins and ends gently.
        Some(share * share * (3.0 - 2.0 * share))
    }

    /// Drawn in one of the last frames.
    fn on_screen(&self, now: f64) -> bool {
        self.shown.is_some() && now - self.last_used <= IN_USE
    }
}

/// A decoded photo on its way to the GPU.
struct Arriving {
    original: Original,
    texture: wgpu::Texture,
    /// Copied so far.
    rows: u32,
}

impl Arriving {
    fn is_complete(&self) -> bool {
        self.rows == self.original.height
    }
}

/// The base layer of one window.
pub struct Base {
    all: Pieces,
    /// Those with stars, once more.
    glowing: Pieces,
    /// The same for the next scene, and how many of its photos are there already.
    next: Option<([Pieces; 2], usize)>,
    /// Photos of the next scene that are copied to the GPU per frame.
    per_frame: usize,
}

/// Photos of the next scene that are copied to the GPU per frame, four megabytes. More would
/// make frames longer that show something in motion.
const PER_FRAME: usize = 100_000;
/// But nobody should wait for more frames than this, however many photos there are.
const MOST_FRAMES: usize = 24;

impl Base {
    pub fn new(gpu: &Gpu) -> Self {
        Self {
            all: Pieces::new(gpu, "base layer"),
            glowing: Pieces::new(gpu, "glow"),
            next: None,
            per_frame: PER_FRAME,
        }
    }

    /// Whether the scene has so many photos that copying them would delay a frame.
    pub fn is_large(&self, scene: &Scene) -> bool {
        scene.base.len() > self.per_frame
    }

    /// Copies some more of the next scene. Returns whether it is complete, which
    /// [`Base::set_scene`] then relies on.
    pub fn prepare(&mut self, gpu: &Gpu, scene: &Scene) -> bool {
        let (size, count) = (self.all.size, scene.base.len());
        let ([all, glowing], done) = self.next.get_or_insert_with(|| {
            let mut next = [Pieces::new(gpu, "base layer"), Pieces::new(gpu, "glow")];
            next.iter_mut().for_each(|pieces| pieces.size = size);
            next[0].reserve(gpu, count);
            (next, 0)
        });
        let part = self.per_frame.max(count.div_ceil(MOST_FRAMES));
        let end = (*done + part).min(count);
        all.write_part(gpu, &scene.base, *done..end);
        *done = end;
        // They are far fewer.
        if end == count {
            glowing.write(gpu, &scene.glowing);
        }
        end == count
    }

    /// Forgets what was copied of the next scene, because there is another one.
    pub fn start_again(&mut self) {
        self.next = None;
    }

    pub fn set_scene(&mut self, gpu: &Gpu, scene: &Scene) {
        match self.next.take() {
            Some(([all, glowing], done)) if done == scene.base.len() => {
                (self.all, self.glowing) = (all, glowing);
            }
            _ => {
                self.all.write(gpu, &scene.base);
                self.glowing.write(gpu, &scene.glowing);
            }
        }
    }

    /// Photos in each buffer.
    pub fn piece(&self) -> u32 {
        self.all.size
    }

    /// For tests: as if the GPU had room for only this many in a buffer, and time for
    /// as many in a frame.
    pub fn set_piece(&mut self, gpu: &Gpu, scene: &Scene, size: u32) {
        (self.all.size, self.glowing.size) = (size, size);
        (self.next, self.per_frame) = (None, size as usize);
        self.set_scene(gpu, scene);
    }
}

/// Bind groups to draw a plan with.
pub struct Draws<'a> {
    pub base: &'a Pieces,
    pub glow: Option<&'a Pieces>,
    pub photos: Vec<Draw<'a>>,
}

/// Images on the GPU, used by all windows.
pub struct Photos {
    format: Format,
    tiers: Numbered<ThumbSize, Tier>,
    originals: Numbered<PhotoId, Sharp>,
    /// Bytes of originals to keep at most.
    limit: u64,
    /// The same while the computer has enough memory.
    usual: u64,
    /// What suits this kind of GPU.
    fitting: u64,
    shortage: Shortage,
    arriving: VecDeque<Arriving>,
    pub(crate) shrinker: Shrinker,
    pub(crate) versions: Versions,
    unreadable: HashSet<PhotoId>,
    pending: VecDeque<(PhotoId, Thumb)>,
    tiny: wgpu::Texture,
    tiny_group: Option<([u32; 2], wgpu::BindGroup)>,
    /// Changes when `tiny` is replaced by a larger texture.
    tiny_generation: u32,
    /// Kept until a scene with the same epoch arrives.
    tiny_pending: Vec<TinyLines>,
    /// On their way to the GPU.
    tiny_waiting: VecDeque<TinyLines>,
    epoch: u32,
}

/// How the scene is looked at.
pub struct Look<'a> {
    pub camera: &'a Camera,
    pub motion: &'a Motion,
    pub size: [f32; 2],
    pub cursor: Point,
    /// Largest stored thumbnail.
    pub max: ThumbSize,
    /// Load all pixels, even if fewer are needed now.
    pub whole: bool,
    /// Where the camera is heading, and how.
    pub goal: &'a Camera,
    pub movement: Movement,
    /// The mouse has stayed on this photo for a moment, so it may be opened next.
    pub hovered: Option<usize>,
    /// Originals asked for in the last frame, with their sizes.
    pub asked: &'a HashMap<PhotoId, u32>,
    /// The photo that was opened, as an index into the scene.
    pub focused: Option<usize>,
    /// The photo that was clicked, which is likely to be opened next.
    pub selected: Option<usize>,
    /// How far the opened photo has become fully visible although its file is missing. See
    /// [`absent`].
    pub opened: f32,
    /// Something else is drawn in its place.
    pub hidden: Option<usize>,
    /// The marked months, and how far all others have faded. See [`Globals::months`].
    pub months: [f32; 4],
    /// Thumbnails are still being made.
    pub importing: bool,
    pub now: f64,
}

/// How much of a photo whose file is missing goes away.
const VEIL: f32 = 0.5;

/// How far a photo whose file is missing has faded, from 0 to 1, for how large it is in the
/// window. It looks like all others until its thumbnail is nearly as large as it can be, which
/// is when one would expect the file. One that was opened is shown as it is.
pub fn absent(size: [f32; 2], pixels: (u32, u32), max: ThumbSize, window: [f32; 2]) -> f32 {
    let longest = size[0].max(size[1]).max(1.0);
    let stored = match pixels.0.max(pixels.1) {
        0 => max.px(),
        known => known.min(max.px()),
    };
    // Large thumbnails can be more than there is room for.
    let fits = (window[0] / size[0].max(1.0)).min(window[1] / size[1].max(1.0)) * longest;
    let limit = (stored as f32).min(fits * 0.8);
    let t = ((longest / limit.max(1.0) - 0.75) / 0.2).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Look<'_> {
    fn opened_at(&self, index: usize) -> f32 {
        match self.focused == Some(index) || self.whole {
            true => self.opened,
            false => 0.0,
        }
    }
}

/// Images to draw this frame, by texture.
#[derive(Default)]
pub struct Plan {
    pub quads: Vec<PhotoQuad>,
    batches: Vec<(Images, Range<u32>)>,
    pub base: Vec<Range<u32>>,
    pub stride: u32,
    /// How far every other one of these has faded, 0 to 1.
    pub fading: f32,
    pub enlarge: f32,
    pub wants: Vec<Want>,
    /// Images are still fading in or waiting to be uploaded.
    pub busy: bool,
}

impl Plan {
    /// Only what has to be loaded stays.
    pub fn draw_nothing(&mut self) {
        self.quads.clear();
        self.batches.clear();
        self.base.clear();
    }
}

/// Where a photo is drawn that does not have to be in the scene.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub photo: PhotoId,
    /// Of the file. Unknown if one of them is 0.
    pub pixels: (u32, u32),
    pub rect: Rect,
    /// Only this part of the file, without the changes of the user: left, top, right and
    /// bottom in 65535ths. `pixels` is then the size of all of it.
    pub part: Option<[u16; 4]>,
}

impl Place {
    /// The size of what is seen in the window, and how large the longest side of all of the
    /// photo would be then.
    fn size(&self) -> ([f32; 2], f32) {
        let (w, h) = (self.pixels.0 as f32, self.pixels.1 as f32);
        let [left, top, right, bottom] = self.part.unwrap_or([0, 0, u16::MAX, u16::MAX]);
        let share = |from: u16, to: u16| to.saturating_sub(from).max(1) as f32 / u16::MAX as f32;
        let (seen_w, seen_h) = (w * share(left, right), h * share(top, bottom));
        let scale = (self.rect.w / seen_w).min(self.rect.h / seen_h);
        ([seen_w * scale, seen_h * scale], w.max(h) * scale)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Images {
    Tiny,
    Tier(ThumbSize),
    /// Below [`Images::Original`], while that one fades in.
    Previous(PhotoId),
    Original(PhotoId),
}

/// What is drawn for a photo, for tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Tiny,
    Thumb(u32),
    /// A softer original that a sharper one is fading in over.
    Previous,
    Original,
}

impl Plan {
    /// What is drawn at a window position of a photo's center, bottom first.
    pub fn layers(&self, center: Point) -> Vec<(Layer, PhotoQuad)> {
        let mut found = Vec::new();
        for (images, range) in &self.batches {
            let layer = match images {
                Images::Tiny => Layer::Tiny,
                Images::Tier(size) => Layer::Thumb(size.px()),
                Images::Previous(_) => Layer::Previous,
                Images::Original(_) => Layer::Original,
            };
            let quads = &self.quads[range.start as usize..range.end as usize];
            let here =
                |q: &&PhotoQuad| (q.center[0] - center[0]).hypot(q.center[1] - center[1]) < 0.01;
            found.extend(quads.iter().filter(here).map(|q| (layer, *q)));
        }
        found
    }
}

/// Lines per layer of the 8 px atlas.
const TINY_LINES: u32 = 512;

impl Photos {
    pub fn new(gpu: &Gpu) -> Self {
        let features = gpu.device.features();
        let format = Format {
            compressed: features.contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
        };
        Self {
            format,
            tiers: Numbered::default(),
            originals: Numbered::default(),
            limit: original_limit(gpu.info.device_type),
            usual: original_limit(gpu.info.device_type),
            fitting: original_limit(gpu.info.device_type),
            shortage: Shortage::None,
            arriving: VecDeque::new(),
            shrinker: Shrinker::new(gpu),
            versions: Versions::default(),
            unreadable: HashSet::new(),
            pending: VecDeque::new(),
            tiny: atlas(gpu, "tiny", format, [TINY_LINE * 8; 2], 1),
            tiny_group: None,
            tiny_generation: 0,
            tiny_pending: Vec::new(),
            tiny_waiting: VecDeque::new(),
            epoch: 0,
        }
    }

    /// Keeps fewer originals while there is little memory. On a graphics card of its own as
    /// well, because the system moves what is there into the memory of the computer.
    pub fn set_shortage(&mut self, level: Shortage) {
        self.shortage = level;
        self.limit = match level {
            Shortage::None => self.usual,
            Shortage::Low => self.usual / 4,
            Shortage::Severe => self.usual / 8,
        };
    }

    /// Megabytes that the user has chosen for originals, or 0 for what suits the GPU.
    pub fn set_memory(&mut self, megabytes: u32) {
        self.usual = match megabytes {
            0 => self.fitting,
            some => (some as u64) << 20,
        };
        self.set_shortage(self.shortage);
    }

    /// Prepares for scenes with this [`Scene::epoch`].
    /// Returns whether photos that could not be read have to be asked for again: their files
    /// may be back, or in another place.
    #[must_use]
    pub fn set_epoch(&mut self, epoch: u32) -> bool {
        self.epoch = epoch;
        let again = !self.unreadable.is_empty();
        self.unreadable.clear();
        // Before those that came later.
        for lines in std::mem::take(&mut self.tiny_pending).into_iter().rev() {
            self.tiny_waiting.push_front(lines);
        }
        again
    }

    /// They are copied to the GPU with the next frames.
    pub fn add_tiny(&mut self, lines: TinyLines) {
        self.tiny_waiting.push_back(lines);
    }

    fn upload_tiny(&mut self, gpu: &Gpu) {
        let _scope = scope("frame: upload tiny images");
        let mut budget = UPLOAD_BUDGET;
        while budget > 0 {
            let Some(lines) = self.tiny_waiting.pop_front() else {
                return;
            };
            budget = budget.saturating_sub(lines.bytes.len());
            self.write_tiny(gpu, lines);
        }
    }

    fn write_tiny(&mut self, gpu: &Gpu, lines: TinyLines) {
        if lines.epoch != self.epoch {
            if lines.epoch > self.epoch {
                self.tiny_pending.push(lines);
            }
            return;
        }
        let count = (lines.bytes.len() / TINY_LINE_BYTES) as u32;
        let layers = (lines.first + count).div_ceil(TINY_LINES);
        if layers > self.tiny.depth_or_array_layers() {
            // Room for some more, copying what is there. Twice as much would be a lot for
            // very large libraries.
            let layers = (layers + layers / 4).min(gpu.device.limits().max_texture_array_layers);
            let new = atlas(gpu, "tiny", self.format, [TINY_LINE * 8; 2], layers);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_texture(
                self.tiny.as_image_copy(),
                new.as_image_copy(),
                self.tiny.size(),
            );
            gpu.queue.submit([encoder.finish()]);
            self.tiny = new;
            self.tiny_generation += 1;
        }
        for (i, bytes) in lines
            .bytes
            .as_chunks::<TINY_LINE_BYTES>()
            .0
            .iter()
            .enumerate()
        {
            let line = lines.first + i as u32;
            let layer = line / TINY_LINES;
            if layer < self.tiny.depth_or_array_layers() {
                let place = [0, line % TINY_LINES * 8, layer];
                self.format
                    .write(gpu, &self.tiny, place, [TINY_LINE * 8, 8], bytes);
            }
        }
    }

    pub fn add_thumbs(&mut self, thumbs: Vec<(PhotoId, Thumb)>) {
        self.pending.extend(thumbs);
    }

    pub fn add_original(&mut self, gpu: &Gpu, original: Original) {
        if !self.versions.is_current(original.photo, original.key) {
            return;
        }
        let longest = original.width.max(original.height);
        // A second answer to a request that was sent twice brings nothing.
        let held = self.have(original.photo);
        let substitute = self
            .originals
            .get(&original.photo)
            .is_some_and(|sharp| sharp.substitute)
            || held.is_none();
        if !substitute && held.is_some_and(|(held, _)| held >= longest) {
            return;
        }
        // A sharper version makes one that has not started superfluous.
        self.arriving
            .retain(|a| a.original.photo != original.photo || a.rows > 0);
        self.arriving.push_back(Arriving {
            texture: original_texture(gpu, original.width, original.height, 1),
            original,
            rows: 0,
        });
    }

    /// Longest side of the original that is here or on its way, and whether it
    /// cannot get any sharper.
    fn have(&self, photo: PhotoId) -> Option<(u32, bool)> {
        let arriving = self.arriving.iter().map(|a| &a.original);
        let arriving = arriving
            .filter(|o| o.photo == photo && self.versions.is_current(photo, o.key))
            .map(|o| (o.width.max(o.height), o.full));
        let held = self.originals.get(&photo);
        let held = held.filter(|sharp| self.versions.is_current(photo, sharp.image.key));
        arriving.chain(held.map(|s| (s.longest, s.full))).max()
    }

    /// The photo is on the GPU as it is now.
    pub fn is_here(&self, photo: PhotoId) -> bool {
        self.have(photo).is_some() && self.arriving.iter().all(|a| a.original.photo != photo)
    }

    /// Copies a part of the next original. All at once would hold up the window,
    /// as large ones have hundreds of megabytes. Those that are complete take
    /// their place.
    fn upload_originals(&mut self, gpu: &Gpu, now: f64) {
        let _scope = scope("frame: upload originals");
        if let Some(next) = self.arriving.iter_mut().find(|a| !a.is_complete()) {
            let Original {
                width,
                height,
                rgba,
                ..
            } = &next.original;
            let row = *width as usize * 4;
            let rows = (ORIGINAL_BUDGET / row).max(1) as u32;
            let rows = rows.min(height - next.rows);
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &next.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: next.rows,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &rgba[next.rows as usize * row..][..rows as usize * row],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row as u32),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: *width,
                    height: rows,
                    depth_or_array_layers: 1,
                },
            );
            next.rows += rows;
            if next.is_complete() {
                self.shrinker.run(gpu, &next.texture);
            }
        }
        let mut i = 0;
        while i < self.arriving.len() {
            let next = &self.arriving[i];
            let photo = next.original.photo;
            // One fade at a time, so that never more than two are kept.
            let fading = self.originals.get(&photo).is_some_and(|sharp| {
                sharp.on_screen(now) && sharp.opacity(now).is_some_and(|share| share < 1.0)
            });
            let first = !self
                .arriving
                .iter()
                .take(i)
                .any(|a| a.original.photo == photo);
            if next.is_complete() && first && !fading {
                if let Some(done) = self.arriving.remove(i) {
                    self.keep_original(done, now);
                }
            } else {
                i += 1;
            }
        }
    }

    fn keep_original(
        &mut self,
        Arriving {
            original, texture, ..
        }: Arriving,
        now: f64,
    ) {
        let photo = original.photo;
        let previous = self.originals.remove(&photo);
        let mut sharp = Sharp {
            image: Texture {
                texture,
                key: original.key,
                group: None,
                orientation: original.orientation.into(),
            },
            old: None,
            longest: original.width.max(original.height),
            full: original.full,
            substitute: original.substitute,
            last_used: now,
            shown: None,
            fades: FADE,
        };
        if let Some(previous) = previous.filter(|p| p.shown.is_some()) {
            let both = sharp.bytes() + Texture::bytes(&previous.image.texture);
            if !previous.on_screen(now) {
                sharp.shown = previous.shown;
            } else if both <= self.limit {
                // Fades in over the softer one.
                sharp.old = Some(previous.image);
            } else {
                // No room for both. Fading in from the thumbnail again would
                // look worse than the change.
                sharp.shown = Some(now - FADE);
            }
        }
        self.originals.insert(photo, sharp);
        loop {
            let total: u64 = self.originals.values().map(Sharp::bytes).sum();
            if self.originals.len() <= MAX_ORIGINALS && total <= self.limit {
                break;
            }
            // Those on screen go last, and of the others the longest unused.
            let oldest = self
                .originals
                .iter()
                .filter(|(other, _)| **other != photo)
                .min_by(|(_, a), (_, b)| {
                    let key = |s: &Sharp| (s.on_screen(now), s.last_used);
                    let (a, b) = (key(a), key(b));
                    a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
                })
                .map(|(photo, _)| *photo);
            let Some(oldest) = oldest else { break };
            self.originals.remove(&oldest);
        }
    }

    /// Files shown in place of others are loaded again, in case those are back.
    #[must_use]
    pub fn forget_substitutes(&mut self) -> bool {
        let before = self.originals.len();
        self.originals.retain(|_, sharp| !sharp.substitute);
        self.originals.len() < before
    }

    pub fn set_unreadable(&mut self, photo: PhotoId) {
        self.unreadable.insert(photo);
    }

    /// Longest side of the original on the GPU.
    pub fn originals(&self) -> Originals {
        let held = self.originals.values().map(Sharp::bytes);
        let arriving = self.arriving.iter().map(|a| Texture::bytes(&a.texture));
        Originals {
            held: held.chain(arriving).sum(),
            limit: self.limit,
            arriving: self.arriving.len(),
        }
    }

    pub fn original_size(&self, photo: PhotoId) -> Option<u32> {
        self.originals.get(&photo).map(|sharp| sharp.longest)
    }

    /// Whether the original shows the photo as it is now, with nothing of an older one.
    pub fn is_original_current(&self, photo: PhotoId, now: f64) -> bool {
        self.originals.get(&photo).is_some_and(|sharp| {
            sharp.old.is_none()
                && sharp.opacity(now) == Some(1.0)
                && self.versions.is_current(photo, sharp.image.key)
        })
    }

    /// How much of the original shows, once it has been drawn.
    pub fn original_opacity(&self, photo: PhotoId, now: f64) -> Option<f32> {
        let sharp = self.originals.get(&photo)?;
        let opacity = sharp.opacity(now)?;
        Some(sharp.old.as_ref().map_or(opacity, |_| 1.0))
    }

    /// Whether there is anything to show for a photo.
    fn has_thumb(&self, scene: &Scene, index: usize) -> bool {
        let photo = scene.photo_id(index);
        let row = scene.base[index].slot as usize;
        let hashed = scene.snapshot.photos.content.get(row);
        hashed.is_some_and(|content| *content != 0)
            || self
                .tiers
                .values()
                .any(|tier| tier.slots.contains_key(&photo))
    }

    /// Asks for some of the photos in view that have no thumbnail yet, so that they are
    /// made before the others. For views in which photos are too small to be asked for
    /// one by one.
    fn want_unmade(
        &self,
        scene: &Scene,
        look: &Look,
        ranges: &[Range<u32>],
        wants: &mut Vec<Want>,
    ) {
        let all: usize = ranges.iter().map(ExactSizeIterator::len).sum();
        // From everywhere, and never more than a frame has time for.
        let step = all.div_ceil(MOST_LOOKED_AT).max(1);
        let zoom = look.camera.view.zoom as f32;
        let first = wants.len();
        for index in ranges.iter().cloned().flatten().step_by(step) {
            let index = index as usize;
            if self.has_thumb(scene, index) {
                continue;
            }
            let [x, y] = look.motion.photo(scene, index);
            let center = look.camera.to_window(x, y);
            let [w, h] = look.size;
            if !(0.0..w).contains(&center[0]) || !(0.0..h).contains(&center[1]) {
                continue;
            }
            let longest = scene.base[index].width.max(scene.base[index].height) * zoom;
            wants.push(Want {
                photo: scene.photo_id(index),
                source: Source::Thumb(ThumbSize::MIN),
                rank: look.rank(scene, index, [x, y], center, longest),
                near: false,
            });
        }
        wants[first..].sort_unstable_by_key(|want| (want.rank, want.photo));
        wants.truncate(first + MOST_UNMADE);
    }

    /// The originals to load for where the camera is heading.
    fn want_originals(&self, scene: &Scene, look: &Look, wants: &mut Vec<Want>) {
        let Look {
            camera,
            goal,
            motion,
            size,
            cursor,
            max,
            whole,
            movement,
            asked,
            ..
        } = *look;
        let zoom = goal.view.zoom;
        if zoom * 0.83 < DETAIL_PX {
            return;
        }
        let heading = matches!(movement, Movement::ZoomingIn | Movement::Flying);
        let foreseen = match movement {
            Movement::ZoomingIn => camera.foreseen() as f32,
            _ => 1.0,
        };
        let focus = if heading {
            camera.zoom_point()
        } else {
            goal.to_canvas(cursor)
        };
        let mut candidates = Vec::new();
        let [w, h] = size;
        for index in visible_photos(scene, motion, goal, size, 0.0) {
            let base = &scene.base[index];
            let longest = base.width.max(base.height) * zoom as f32;
            // Too small for anything to do, which most are when far out.
            let pixels = scene.photo_size(index);
            let pixels = pixels.0.max(pixels.1);
            let mut stored = stored_size(max, pixels).px();
            let photo = scene.photo_id(index);
            if look.importing && longest >= WITHOUT_THUMB && !self.has_thumb(scene, index) {
                // Nothing but a gray rectangle, so its file is worth loading. The
                // thumbnail may be ready before.
                stored = 0;
            }
            if !whole && longest * foreseen <= stored as f32 * originals::LEAD {
                continue;
            }
            let [x, y] = motion.photo(scene, index);
            let center = goal.to_window(x, y);
            let half = [base.width, base.height].map(|side| side / 2.0);
            let across = goal.box_of(half);
            if (center[0] - w / 2.0).abs() >= w / 2.0 + across[0] * zoom as f32
                || (center[1] - h / 2.0).abs() >= h / 2.0 + across[1] * zoom as f32
            {
                continue;
            }
            if self.unreadable.contains(&photo) {
                continue;
            }
            let beside = |at: f64, side: f32| (at.abs() - side as f64).max(0.0);
            let off = beside(focus[0] - x, half[0]).hypot(beside(focus[1] - y, half[1]));
            candidates.push(Candidate {
                photo,
                longest,
                foreseen,
                off: (off * zoom) as f32,
                pixels,
                stored,
                have: self.have(photo),
            });
        }
        let requests =
            originals::choose(&mut candidates, movement, whole, size, asked, MAX_REQUESTED);
        wants.extend(requests.into_iter().map(|request| Want {
            photo: request.photo,
            source: Source::Original(request.px),
            rank: request.rank,
            near: false,
        }));
        if !matches!(movement, Movement::ZoomingOut | Movement::Panning) && !whole {
            self.want_opened(scene, look, wants);
            self.want_neighbors(scene, look, wants);
            self.want_all_of_it(scene, look, wants);
        }
    }

    /// The photo that was opened, or only clicked or pointed at, however small it still is.
    /// It is there by the time it fills the window.
    fn want_opened(&self, scene: &Scene, look: &Look, wants: &mut Vec<Want>) {
        let [w, h] = look.size;
        let clicked = look.selected.filter(|_| look.focused.is_none());
        let resting = look.movement == Movement::Rest && !look.importing;
        let hovered = look.hovered.filter(|_| resting && look.focused.is_none());
        let all = [(look.focused, true), (clicked, false), (hovered, false)];
        for (index, opened) in all {
            let Some(index) = index.filter(|&i| i < scene.base.len()) else {
                continue;
            };
            let photo = scene.photo_id(index);
            let (width, height) = scene.photo_size(index);
            let px = originals::step(width.max(height), w.max(h) as u32);
            if self.is_enough(photo, width.max(height), look, wants)
                || !opened && self.used() + decoded_bytes(width, height, px) > self.limit
            {
                continue;
            }
            wants.push(Want {
                photo,
                source: Source::Original(look.asked.get(&photo).copied().unwrap_or(px)),
                rank: 0,
                near: !opened,
            });
        }
    }

    /// Nothing of this photo has to be loaded that is not here or asked for already.
    /// `all` is its longest side.
    fn is_enough(&self, photo: PhotoId, all: u32, look: &Look, wants: &[Want]) -> bool {
        let asked = |want: &Want| want.photo == photo && matches!(want.source, Source::Original(_));
        all <= stored_size(look.max, all).px()
            || self.unreadable.contains(&photo)
            || self.have(photo).is_some()
            || wants.iter().any(asked)
    }

    /// Memory of all originals that are here or on their way to the GPU.
    fn used(&self) -> u64 {
        let held = self.originals.values().map(Sharp::bytes).sum::<u64>();
        let arriving = self.arriving.iter();
        held + arriving.map(|a| Texture::bytes(&a.texture)).sum::<u64>()
    }

    /// The photos before and after an open one, so that going to them is
    /// immediate. Only once the open one is there, and only if there is room for
    /// them: otherwise they would push each other out and be decoded again.
    fn want_neighbors(&self, scene: &Scene, look: &Look, wants: &mut Vec<Want>) {
        let Some(open) = look.focused.filter(|&i| i < scene.base.len()) else {
            return;
        };
        let base = &scene.base[open];
        let [w, h] = look.size;
        let longest = base.width.max(base.height) * look.goal.view.zoom as f32;
        // Still open, and not left by zooming out.
        if longest < w.min(h) / 2.0 || self.have(scene.photo_id(open)).is_none() {
            return;
        }
        let mut used = self.used();
        let neighbors = [open.checked_add(1), open.checked_sub(1)];
        for index in neighbors.into_iter().flatten() {
            if index >= scene.base.len() {
                continue;
            }
            let photo = scene.photo_id(index);
            let (width, height) = scene.photo_size(index);
            if self.is_enough(photo, width.max(height), look, wants) {
                continue;
            }
            let px = originals::step(width.max(height), w.max(h) as u32);
            used += decoded_bytes(width, height, px);
            if used > self.limit {
                break;
            }
            wants.push(Want {
                photo,
                source: Source::Original(look.asked.get(&photo).copied().unwrap_or(px)),
                rank: MAX_REQUESTED as u32,
                near: true,
            });
        }
    }

    /// All pixels of the open photo, once it is there and nothing moves. Zooming in,
    /// out and in again then never reads its file a second time. Not for one that
    /// would push out most of the others that were viewed.
    fn want_all_of_it(&self, scene: &Scene, look: &Look, wants: &mut Vec<Want>) {
        let open = look.focused.filter(|&i| i < scene.base.len());
        let Some(open) = open.filter(|_| look.movement == Movement::Rest) else {
            return;
        };
        let base = &scene.base[open];
        let longest = base.width.max(base.height) * look.goal.view.zoom as f32;
        let photo = scene.photo_id(open);
        let (width, height) = scene.photo_size(open);
        let all = width.max(height);
        let some = self.have(photo);
        let more = some.is_some_and(|(longest, full)| !full && longest < all);
        // With its smaller versions, which take a third more.
        let bytes = width as u64 * height as u64 * 16 / 3;
        if longest < look.size[0].min(look.size[1]) / 2.0
            || !more
            || bytes > self.limit / 4
            || wants
                .iter()
                .any(|want| want.photo == photo && matches!(want.source, Source::Original(_)))
        {
            return;
        }
        wants.push(Want {
            photo,
            source: Source::Original(all),
            // After the neighbors, which show sooner.
            rank: MAX_REQUESTED as u32 + 1,
            near: true,
        });
    }

    fn upload_thumbs(&mut self, gpu: &Gpu, now: f64) {
        let _scope = scope("frame: upload thumbnails");
        let mut budget = UPLOAD_BUDGET;
        while budget > 0 {
            let Some((photo, thumb)) = self.pending.pop_front() else {
                return;
            };
            budget = budget.saturating_sub(thumb.bc1.len());
            let format = self.format;
            let tier = self
                .tiers
                .entry(thumb.size)
                .or_insert_with(|| Tier::new(gpu, thumb.size, format));
            let current = self.versions.is_current(photo, thumb.source_key);
            let (index, loaded) = match tier.slots.get(&photo) {
                Some(_) if !current => continue,
                // It takes the place of what is shown already.
                Some(slot) if slot.key != thumb.source_key => (slot.index, slot.loaded),
                Some(slot) => (slot.index, now),
                None => match tier.allocate(now) {
                    Some(index) => (index, now),
                    // Everything is on screen. The softer image has to do.
                    None => continue,
                },
            };
            let place = tier.place(index);
            let size = [thumb.width, thumb.height];
            format.write(gpu, &tier.texture, place, size, &thumb.bc1);
            tier.slots.insert(
                photo,
                Slot {
                    index,
                    width: thumb.width,
                    height: thumb.height,
                    key: thumb.source_key,
                    last_used: now,
                    loaded,
                },
            );
        }
    }

    /// Decides what to draw and what to load.
    pub fn plan(&mut self, gpu: &Gpu, scene: &Scene, look: &Look) -> Plan {
        let _scope = scope("frame: plan");
        let Look {
            camera,
            motion,
            size,
            max,
            now,
            ..
        } = *look;
        self.upload_tiny(gpu);
        self.upload_thumbs(gpu, now);
        self.upload_originals(gpu, now);
        let zoom = camera.view.zoom;
        let mut plan = Plan {
            stride: 1,
            enlarge: 1.0,
            busy: !self.pending.is_empty()
                || !self.arriving.is_empty()
                || !self.tiny_waiting.is_empty(),
            ..Default::default()
        };
        // A typical photo is 0.83 long, for a diagonal of 1.
        let typical = zoom * 0.83;
        if typical < SMALLEST_PX {
            (plan.stride, plan.fading, plan.enlarge) = thinned(typical);
        }
        self.want_originals(scene, look, &mut plan.wants);
        let detail = typical >= DETAIL_PX;
        let margin = if detail { 0.25 } else { 0.0 };
        if !detail {
            let ranges = visible_leaves(scene, motion, camera, size, margin);
            plan.base = ranges
                .iter()
                .map(|r| r.start.div_ceil(plan.stride)..r.end.div_ceil(plan.stride))
                .filter(|range| !range.is_empty())
                .collect();
            if look.importing {
                self.want_unmade(scene, look, &ranges, &mut plan.wants);
            }
            return plan;
        }

        // Softer images first, then those fading in on top of them.
        let mut below: Vec<(Images, PhotoQuad)> = Vec::new();
        let mut above: Vec<(Images, PhotoQuad)> = Vec::new();
        let [w, h] = size;
        let visible = visible_photos(scene, motion, camera, size, margin);
        if typical < BASE_PX {
            plan.base = few_ranges(&visible);
        }
        for index in visible {
            let base = &scene.base[index];
            // More than half are around the window, where nobody sees how they move.
            let anchor = motion.anchor(scene, index);
            let at = camera.to_window(anchor[0], anchor[1]);
            let reach = (REACH * motion.scale(base.group as usize) * zoom) as f32;
            let unseen = (at[0] - w / 2.0).abs() > w / 2.0 + reach
                || (at[1] - h / 2.0).abs() > h / 2.0 + reach;
            let ([x, y], swell) = match unseen {
                true => (anchor, motion.scale(base.group as usize) as f32),
                false => (
                    motion.photo(scene, index),
                    motion.swell(scene, index) as f32,
                ),
            };
            let center = camera.to_window(x, y);
            let quad_size = [base.width, base.height].map(|side| side * zoom as f32 * swell);
            let across = camera.box_of(quad_size);
            let outside = |scale: f32| {
                (center[0] - w / 2.0).abs() > w * scale + across[0] / 2.0
                    || (center[1] - h / 2.0).abs() > h * scale + across[1] / 2.0
            };
            if outside(0.5 + margin as f32) {
                continue;
            }
            let near = unseen || outside(0.5);
            let photo = scene.photo_id(index);
            let pixels = scene.photo_size(index);
            let longest = quad_size[0].max(quad_size[1]);
            let rank = look.rank(scene, index, [x, y], center, longest);
            let (best, sharper) = best_size(max, pixels, longest);
            let want = |source| Want {
                photo,
                source,
                rank,
                near,
            };
            let versions = &self.versions;
            let has = |tier: &Tier| {
                let slot = tier.slots.get(&photo);
                slot.is_some_and(|slot| versions.is_current(photo, slot.key))
            };
            let has_best = self.tiers.get(&best).is_some_and(has);
            if best > ThumbSize::MIN && !has_best {
                plan.wants.push(want(Source::Thumb(best)));
            }
            if near {
                continue;
            }

            if look.hidden == Some(index) {
                if let Some(sharp) = self.originals.get_mut(&photo) {
                    sharp.last_used = now;
                }
                continue;
            }
            let angle = (motion.angle(scene, index) + camera.turn()) as f32;
            let prominence = prominence(base.tiny_size, look.months);
            // What is behind it tells that the file is missing.
            let visible = match scene.is_absent(index) {
                true => {
                    let faded = absent(quad_size, pixels, max, size);
                    1.0 - VEIL * faded * (1.0 - look.opened_at(index))
                }
                false => 1.0,
            };
            let quad = |texels: Texels, layer, alpha: f32, turn: u32| PhotoQuad {
                center,
                size: quad_size,
                uv: texels.uv,
                layer,
                alpha: alpha * prominence * visible,
                turn: turn | (base.tiny_size >> 16 & 7) << 8,
                angle,
                bounds: texels.bounds,
            };
            let mut covered = false;
            // One from before the photo was changed, while its thumbnail is enough.
            let outdated = |sharp: &mut Sharp| {
                has_best && !sharper && !versions.is_current(photo, sharp.image.key)
            };
            if let Entry::Occupied(mut held) = self.originals.entry(photo) {
                if outdated(held.get_mut()) {
                    held.remove();
                }
            }
            if let Some(sharp) = self.originals.get_mut(&photo) {
                sharp.last_used = now;
                if sharp.shown.is_none() {
                    // What has been there until now.
                    let below = match &sharp.old {
                        Some(old) => old.texture.width().max(old.texture.height()),
                        None => stored_size(max, pixels.0.max(pixels.1)).px(),
                    };
                    let soft = longest / below.max(1) as f32;
                    (sharp.shown, sharp.fades) = (Some(now), fade_over(soft));
                    debug!(
                        "photo {} gets sharp at {:.0} % of what was there, in {:.2} s",
                        photo.0,
                        soft * 100.0,
                        sharp.fades
                    );
                }
                let alpha = sharp.opacity(now).unwrap_or(1.0);
                covered = alpha == 1.0;
                plan.busy |= !covered;
                if covered {
                    sharp.old = None;
                }
                if let Some(old) = &sharp.old {
                    let (turn, part) = versions.seen(photo, old.key, old.orientation);
                    let under = quad(Texels::WHOLE.only(part), 0, 1.0, turn);
                    above.push((Images::Previous(photo), under));
                    // Nothing else is needed below it.
                    covered = true;
                }
                let image = &sharp.image;
                let (turn, part) = versions.seen(photo, image.key, image.orientation);
                let texels = Texels::WHOLE.only(part);
                above.push((Images::Original(photo), quad(texels, 0, alpha, turn)));
            }
            // The best size, then sharper ones, then ever softer ones.
            let sharper = ThumbSize::MAX.ladder().filter(|s| *s >= best);
            let softer = best.ladder().rev().filter(|s| *s < best);
            for tier_size in sharper.chain(softer) {
                if covered {
                    break;
                }
                let Some(tier) = self.tiers.get_mut(&tier_size) else {
                    continue;
                };
                let Some(slot) = tier.slots.get_mut(&photo) else {
                    continue;
                };
                slot.last_used = now;
                let alpha = fade(slot.loaded, now);
                let slot = &tier.slots[&photo];
                let (texels, layer) = tier.quad(slot);
                let (turn, part) = versions.seen(photo, slot.key, 1);
                let item = (
                    Images::Tier(tier_size),
                    quad(texels.only(part), layer, alpha, turn),
                );
                if alpha == 1.0 {
                    below.push(item);
                    covered = true;
                } else {
                    plan.busy = true;
                    above.push(item);
                }
            }
            if !covered {
                let texels = tiny_texels(base.slot, base.tiny_size);
                let layer = base.slot / (TINY_LINE * TINY_LINES);
                if layer < self.tiny.depth_or_array_layers() {
                    below.push((Images::Tiny, quad(texels, layer, 1.0, 1)));
                }
            }
        }
        for mut items in [below, above] {
            // Photos do not overlap, so only the order of textures matters:
            // small thumbnails first and originals last.
            items.sort_by_key(|(images, _)| match images {
                Images::Tiny => (0, 0),
                Images::Tier(size) => (size.px(), 0),
                Images::Previous(photo) => (u32::MAX - 1, photo.0),
                Images::Original(photo) => (u32::MAX, photo.0),
            });
            for group in items.chunk_by(|a, b| a.0 == b.0) {
                let start = plan.quads.len() as u32;
                plan.quads.extend(group.iter().map(|(_, quad)| *quad));
                plan.batches
                    .push((group[0].0, start..plan.quads.len() as u32));
            }
        }
        plan
    }

    /// The same for photos that are not on the canvas. Each is as large as its place
    /// allows, from its thumbnail.
    pub fn plan_at(&mut self, gpu: &Gpu, places: &[Place], max: ThumbSize, now: f64) -> Plan {
        self.upload_tiny(gpu);
        self.upload_thumbs(gpu, now);
        self.upload_originals(gpu, now);
        let mut plan = Plan {
            stride: 1,
            enlarge: 1.0,
            busy: !self.pending.is_empty(),
            ..Default::default()
        };
        let known = |place: &&Place| place.pixels.0 > 0 && place.pixels.1 > 0;
        for (rank, place) in places.iter().filter(known).enumerate() {
            let (size, longest) = place.size();
            let (best, _) = best_size(max, place.pixels, longest);
            let photo = place.photo;
            let has = |tier: Option<&Tier>| tier.is_some_and(|t| t.slots.contains_key(&photo));
            let versions = &self.versions;
            let slot = self
                .tiers
                .get(&best)
                .and_then(|tier| tier.slots.get(&photo));
            if !slot.is_some_and(|slot| versions.is_current(photo, slot.key)) {
                plan.wants.push(Want {
                    photo,
                    source: Source::Thumb(best),
                    rank: rank as u32,
                    near: false,
                });
            }
            let sharper = ThumbSize::MAX.ladder().filter(|s| *s >= best);
            let softer = best.ladder().rev().filter(|s| *s < best);
            let found = sharper.chain(softer).find(|s| has(self.tiers.get(s)));
            let Some((tier_size, tier)) = found.and_then(|s| Some((s, self.tiers.get_mut(&s)?)))
            else {
                continue;
            };
            let Some(slot) = tier.slots.get_mut(&photo) else {
                continue;
            };
            slot.last_used = now;
            let alpha = fade(slot.loaded, now);
            plan.busy |= alpha < 1.0;
            let slot = &tier.slots[&photo];
            let (texels, layer) = tier.quad(slot);
            let (turn, part) = versions.part(photo, slot.key, 1, place.part);
            let texels = texels.only(part);
            let start = plan.quads.len() as u32;
            plan.quads.push(PhotoQuad {
                center: place.rect.center(),
                size,
                uv: texels.uv,
                layer,
                alpha,
                turn,
                angle: 0.0,
                bounds: texels.bounds,
            });
            plan.batches
                .push((Images::Tier(tier_size), start..start + 1));
        }
        plan
    }

    /// Whether a photo is as sharp as this many pixels need it, or as it can be.
    pub fn is_sharp(
        &self,
        photo: PhotoId,
        pixels: (u32, u32),
        longest: f32,
        max: ThumbSize,
    ) -> bool {
        let (best, more) = best_size(max, pixels, longest);
        if more && !self.unreadable.contains(&photo) {
            return self.is_here(photo);
        }
        let slot = self
            .tiers
            .get(&best)
            .and_then(|tier| tier.slots.get(&photo));
        slot.is_some_and(|slot| self.versions.is_current(photo, slot.key)) || self.is_here(photo)
    }

    /// Photos in front of everything else, each in its place, from the sharpest picture that
    /// there is. The last ones of `places` are only loaded if their opacity is 0.
    pub fn plan_slides(
        &mut self,
        gpu: &Gpu,
        places: &[(Place, f32)],
        asked: &HashMap<PhotoId, u32>,
        max: ThumbSize,
        now: f64,
    ) -> Plan {
        let mut plan = self.plan_at(gpu, &[], max, now);
        plan.busy |= !self.arriving.is_empty();
        // Of many faces, those that need it most.
        let mut parts: Vec<(usize, f32)> = places
            .iter()
            .enumerate()
            .filter(|(_, (place, _))| place.part.is_some())
            .map(|(i, (place, _))| (i, place.size().1))
            .collect();
        parts.sort_by(|a, b| b.1.total_cmp(&a.1));
        let soft_only: HashSet<usize> = parts.iter().skip(MOST_PARTS).map(|(i, _)| *i).collect();
        for (rank, (place, opacity)) in places.iter().enumerate() {
            let photo = place.photo;
            let (size, longest) = place.size();
            // Those of a small face would need a lot of memory.
            let longest = match place.part {
                Some(_) => longest.min(PART_PX),
                None => longest,
            };
            let soft = self.plan_at(gpu, std::slice::from_ref(place), max, now);
            plan.wants.extend(soft.wants.iter().copied());
            let pixels = place.pixels.0.max(place.pixels.1);
            let (_, more) = best_size(max, place.pixels, longest);
            let px = originals::step(pixels, longest.ceil() as u32);
            // One that came for a smaller place is not sharp enough for a larger one.
            let enough = |(held, full): (u32, bool)| full || held >= px;
            let more = more && !soft_only.contains(&rank);
            if more && !self.unreadable.contains(&photo) && !self.have(photo).is_some_and(enough) {
                plan.wants.push(Want {
                    photo,
                    source: Source::Original(asked.get(&photo).map_or(px, |asked| px.max(*asked))),
                    rank: rank as u32,
                    near: *opacity == 0.0,
                });
            }
            let versions = &self.versions;
            let sharp = self.originals.get_mut(&photo).map(|sharp| {
                sharp.last_used = now;
                sharp.shown.get_or_insert(now);
                let image = &sharp.image;
                versions.part(photo, image.key, image.orientation, place.part)
            });
            let start = plan.quads.len() as u32;
            let (images, quad) = match (sharp, soft.batches.first()) {
                (Some((turn, part)), _) => {
                    let texels = Texels::WHOLE.only(part);
                    let quad = PhotoQuad {
                        center: place.rect.center(),
                        size,
                        uv: texels.uv,
                        bounds: texels.bounds,
                        layer: 0,
                        alpha: *opacity,
                        turn,
                        angle: 0.0,
                    };
                    (Images::Original(photo), quad)
                }
                (None, Some((images, _))) => {
                    let mut quad = soft.quads[0];
                    quad.alpha *= opacity;
                    (*images, quad)
                }
                (None, None) => continue,
            };
            // No color label either.
            let bare = if place.part.is_some() { 0 } else { BARE };
            let turn = quad.turn & 0xFF | bare;
            plan.quads.push(PhotoQuad { turn, ..quad });
            plan.batches.push((images, start..start + 1));
        }
        plan
    }

    /// Bind groups for a plan. Its quads must have been uploaded.
    pub fn draws<'a>(
        &'a mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        plan: &Plan,
        base: &'a mut Base,
    ) -> Draws<'a> {
        let generation = renderer.generation;
        let refresh = |group: &mut Option<(u32, wgpu::BindGroup)>, texture: &wgpu::Texture| {
            if group.as_ref().is_none_or(|(made, _)| *made != generation) {
                *group = Some((generation, renderer.image_group(gpu, texture, None)));
            }
        };
        let atlas = self.tiny_generation;
        for pieces in [&mut base.all, &mut base.glowing] {
            pieces.bind(gpu, renderer, &self.tiny, atlas);
        }
        let current = [generation, atlas];
        if self
            .tiny_group
            .as_ref()
            .is_none_or(|(made, _)| *made != current)
        {
            let group = renderer.image_group(gpu, &self.tiny, None);
            self.tiny_group = Some((current, group));
        }
        for (images, _) in &plan.batches {
            match images {
                Images::Tiny => {}
                Images::Tier(size) => {
                    if let Some(tier) = self.tiers.get_mut(size) {
                        refresh(&mut tier.group, &tier.texture);
                    }
                }
                Images::Previous(photo) => {
                    let old = self.originals.get_mut(photo).and_then(|s| s.old.as_mut());
                    if let Some(old) = old {
                        refresh(&mut old.group, &old.texture);
                    }
                }
                Images::Original(photo) => {
                    if let Some(sharp) = self.originals.get_mut(photo) {
                        refresh(&mut sharp.image.group, &sharp.image.texture);
                    }
                }
            }
        }
        let group = |images: &Images| match images {
            Images::Tiny => self.tiny_group.as_ref().map(|(_, group)| group),
            Images::Tier(size) => Some(&self.tiers.get(size)?.group.as_ref()?.1),
            Images::Previous(photo) => {
                let old = self.originals.get(photo)?.old.as_ref()?;
                Some(&old.group.as_ref()?.1)
            }
            Images::Original(photo) => Some(&self.originals.get(photo)?.image.group.as_ref()?.1),
        };
        let draws = plan.batches.iter().filter_map(|(images, quads)| {
            Some(Draw {
                images: group(images)?,
                pair: None,
                edited: false,
                quads: quads.clone(),
            })
        });
        Draws {
            base: &base.all,
            glow: Some(&base.glowing).filter(|glowing| glowing.count > 0),
            photos: draws.collect(),
        }
    }
}

/// How the base layer is drawn if a typical photo has so many pixels: every so many
/// photos, how far every other one of them has faded, and how much larger they are.
/// What is drawn at one zoom contains what is drawn further out, so nothing appears or
/// disappears at once, and the area that is covered stays the same.
fn thinned(typical: f64) -> (u32, f32, f32) {
    let spare = (SMALLEST_PX / typical).powi(2).clamp(1.0, 4096.0).log2();
    let level = spare.floor();
    let fading = spare - level;
    let stride = 1 << level as u32;
    let enlarge = (2.0 * stride as f64 / (2.0 - fading)).sqrt();
    (stride, fading as f32, enlarge as f32)
}

/// Any order, but always the same for a photo.
fn shuffled(photo: PhotoId) -> u32 {
    (photo.0.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as u32 % FIRST_RANKS
}

impl Look<'_> {
    /// Which images are loaded or made first: that of the photo which was opened or is
    /// under the mouse, then those around it, then what the view is zooming in on.
    /// Within that they come in any order, so that a cloud fills everywhere at once.
    fn rank(
        &self,
        scene: &Scene,
        index: usize,
        place: [f64; 2],
        center: Point,
        longest: f32,
    ) -> u32 {
        if self.focused == Some(index) {
            return 0;
        }
        let from = match self.focused.filter(|&i| i < scene.base.len()) {
            Some(open) => {
                let [x, y] = self.motion.photo(scene, open);
                self.camera.to_window(x, y)
            }
            None => self.cursor,
        };
        let distance = (center[0] - from[0]).hypot(center[1] - from[1]);
        let around = (distance / longest.max(1.0)) as u32;
        if around == 0 || self.focused.is_some() && around <= 3 {
            return 1 + around;
        }
        let mut rank = FIRST_RANKS + shuffled(scene.photo_id(index));
        if self.goal.view.zoom > self.camera.view.zoom * 1.1 {
            let [x, y] = self.goal.to_window(place[0], place[1]);
            let inside = (0.0..self.size[0]).contains(&x) && (0.0..self.size[1]).contains(&y);
            rank += if inside { 0 } else { FIRST_RANKS };
        }
        rank
    }
}

/// Memory of the smallest size that a JPEG is decoded to of which the longest side has
/// `px` pixels, with its smaller versions.
fn decoded_bytes(width: u32, height: u32, px: u32) -> u64 {
    let mut divisor = 1;
    while divisor < 8 && width.max(height) / (divisor * 2) >= px {
        divisor *= 2;
    }
    (width / divisor) as u64 * (height / divisor) as u64 * 16 / 3
}

/// The same as in photos.wgsl.
fn prominence(tiny_size: u32, [from, to, faded, _]: [f32; 4]) -> f32 {
    let month = (tiny_size >> 22) as f32;
    let marked = month >= from && month <= to;
    if marked {
        1.0
    } else {
        1.0 - faded
    }
}

/// Seconds for an original to fade in over something that is enlarged so many times. As long
/// as that has a pixel for each one of the window, both look the same. After that, the
/// difference grows with each step of the zoom.
fn fade_over(enlarged: f32) -> f64 {
    let steps = enlarged.max(1.0).log2() as f64;
    (FADE + steps * 0.15).min(SLOWEST_FADE)
}

fn fade(loaded: f64, now: f64) -> f32 {
    ((now - loaded) / FADE).clamp(0.0, 1.0) as f32
}

/// The largest thumbnail that is stored for a photo of this longest side.
/// Photos are not enlarged, so sizes beyond it are not.
pub(crate) fn stored_size(max: ThumbSize, photo: u32) -> ThumbSize {
    max.ladder().find(|size| size.px() >= photo).unwrap_or(max)
}

/// The thumbnail to use for a photo that covers `longest` pixels, and whether
/// the original has more to offer.
fn best_size(max: ThumbSize, (w, h): (u32, u32), longest: f32) -> (ThumbSize, bool) {
    let photo = w.max(h);
    let stored = stored_size(max, photo);
    match max.source_for(longest) {
        memories_engine::PhotoSource::Thumb(size) => (size.min(stored), false),
        memories_engine::PhotoSource::Original => (stored, photo > stored.px()),
    }
}

fn tiny_texels(slot: u32, size: u32) -> Texels {
    let side = (TINY_LINE * 8) as f32;
    let x = (slot % TINY_LINE * 8) as f32;
    let y = (slot / TINY_LINE % TINY_LINES * 8) as f32;
    let (w, h) = ((size & 255) as f32, (size >> 8 & 255) as f32);
    Texels::part([x, y], [w, h], side)
}

/// Calls `visit` for every group in the window, outer groups first, with its
/// center and radius in pixels. Returning false skips what is inside.
pub fn visit_groups(
    scene: &Scene,
    motion: &Motion,
    camera: &Camera,
    size: [f32; 2],
    margin: f64,
    mut visit: impl FnMut(u32, Point, f32) -> bool,
) {
    let groups = &scene.layout.groups;
    let [w, h] = size.map(|side| side * (0.5 + margin as f32));
    let mut index = 0;
    while let Some(group) = groups.get(index) {
        let center = camera.to_window(motion.group(index)[0], motion.group(index)[1]);
        let radius = (group.radius * motion.scale(index) * camera.view.zoom) as f32;
        // Distance from the window to the center of the circle.
        let dx = ((center[0] - size[0] / 2.0).abs() - w).max(0.0);
        let dy = ((center[1] - size[1] / 2.0).abs() - h).max(0.0);
        let visible = dx * dx + dy * dy <= radius * radius;
        index = if visible && visit(index as u32, center, radius) {
            index + 1
        } else {
            group.end as usize
        };
    }
}

/// Ranges of photos whose group is at least partly visible.
pub fn visible_leaves(
    scene: &Scene,
    motion: &Motion,
    camera: &Camera,
    size: [f32; 2],
    margin: f64,
) -> Vec<Range<u32>> {
    let mut ranges: Vec<Range<u32>> = Vec::new();
    visit_groups(scene, motion, camera, size, margin, |index, _, _| {
        if scene.layout.is_leaf(index) {
            let photos = scene.layout.groups[index as usize].photos.clone();
            match ranges.last_mut() {
                Some(last) if last.end == photos.start => last.end = photos.end,
                _ => ranges.push(photos),
            }
        }
        true
    });
    ranges
}

/// How far a photo can reach from its place in the layout, in photo units: it drifts, it is
/// half as long as its diagonal of 1, and it grows a little when it shakes.
const REACH: f64 = FARTHEST + 1.0;

/// The photos that can be seen, and some around them, in order. Of a crowded group only
/// those near the window, so that what a frame costs does not grow with the group.
pub fn visible_photos(
    scene: &Scene,
    motion: &Motion,
    camera: &Camera,
    size: [f32; 2],
    margin: f64,
) -> Vec<usize> {
    let [low, high] = camera.around(size.map(|side| side * margin as f32));
    let mut found = Vec::new();
    visit_groups(scene, motion, camera, size, margin, |index, _, _| {
        if scene.layout.is_leaf(index) {
            let group = motion.group(index as usize);
            let scale = motion.scale(index as usize);
            let low = [0, 1].map(|i| ((low[i] - group[i]) / scale - REACH) as f32);
            let high = [0, 1].map(|i| ((high[i] - group[i]) / scale + REACH) as f32);
            let near = |photo: u32| found.push(photo as usize);
            if !scene.near.within(index, low, high, near) {
                let photos = &scene.layout.groups[index as usize].photos;
                found.extend(photos.start as usize..photos.end as usize);
            }
        }
        true
    });
    found.sort_unstable();
    found
}

/// The most ranges that the base layer is drawn in when only a part of a group is visible.
const MOST_RANGES: usize = 256;

/// Ranges with all of these photos, which are in order. Neighbors in a crowded group have
/// numbers far from each other: some that cannot be seen are cheaper than many ranges.
fn few_ranges(photos: &[usize]) -> Vec<Range<u32>> {
    let mut gap = 0;
    loop {
        let mut ranges: Vec<Range<u32>> = Vec::new();
        for photo in photos.iter().map(|photo| *photo as u32) {
            match ranges.last_mut() {
                Some(last) if photo <= last.end + gap => last.end = photo + 1,
                _ => ranges.push(photo..photo + 1),
            }
        }
        if ranges.len() <= MOST_RANGES {
            return ranges;
        }
        gap = gap * 2 + 16;
    }
}

/// The photo at a canvas position.
pub fn photo_at(scene: &Scene, motion: &Motion, [x, y]: [f64; 2]) -> Option<usize> {
    let groups = &scene.layout.groups;
    let mut index = 0;
    while let Some(group) = groups.get(index) {
        let [group_x, group_y] = motion.group(index);
        let scale = motion.scale(index);
        let inside = (group_x - x).hypot(group_y - y) <= group.radius * scale;
        if inside && scene.layout.is_leaf(index as u32) {
            let there = |i: usize| {
                // Most are far away, and there can be a million.
                let anchor = &scene.base[i];
                let far = |to: f64, at: f32| (to - at as f64 * scale).abs() > 0.5 + FARTHEST;
                if far(x - group_x, anchor.x) || far(y - group_y, anchor.y) {
                    return false;
                }
                let ([px, py], p) = (motion.photo(scene, i), &scene.base[i]);
                // Turned back, so that the photo is upright.
                let (sin, cos) = motion.angle(scene, i).sin_cos();
                let (dx, dy) = (x - px, y - py);
                (dx * cos + dy * sin).abs() <= p.width as f64 / 2.0 * scale
                    && (dy * cos - dx * sin).abs() <= p.height as f64 / 2.0 * scale
            };
            let at = [(x - group_x) / scale, (y - group_y) / scale];
            let low = at.map(|v| (v - REACH) as f32);
            let high = at.map(|v| (v + REACH) as f32);
            let mut first: Option<usize> = None;
            let crowded = scene.near.within(index as u32, low, high, |i| {
                let i = i as usize;
                if first.is_none_or(|first| i < first) && there(i) {
                    first = Some(i);
                }
            });
            let photos = group.photos.start as usize..group.photos.end as usize;
            return match crowded {
                true => first,
                false => photos.into_iter().find(|&i| there(i)),
            };
        }
        index = if inside {
            index + 1
        } else {
            group.end as usize
        };
    }
    None
}

/// The photo whose middle is closest to a canvas position.
pub fn nearest_photo(scene: &Scene, motion: &Motion, [x, y]: [f64; 2]) -> Option<usize> {
    let groups = &scene.layout.groups;
    // No photo in a group can be closer than its edge.
    let least = |index: usize| {
        let [group_x, group_y] = motion.group(index);
        (group_x - x).hypot(group_y - y) - groups[index].radius * motion.scale(index)
    };
    let mut best = (f64::INFINITY, None);
    let mut look_at = |leaf: usize| {
        let ([group_x, group_y], scale) = (motion.group(leaf), motion.scale(leaf));
        let photos = &groups[leaf].photos;
        for i in photos.start as usize..photos.end as usize {
            // Most are far away, and there can be a million.
            let anchor = &scene.base[i];
            let away = (x - group_x - anchor.x as f64 * scale)
                .abs()
                .max((y - group_y - anchor.y as f64 * scale).abs());
            if away - FARTHEST >= best.0 {
                continue;
            }
            let [photo_x, photo_y] = motion.photo(scene, i);
            let distance = (photo_x - x).hypot(photo_y - y);
            if distance < best.0 {
                best = (distance, Some(i));
            }
        }
        best.0
    };
    let leaves = || (0..groups.len()).filter(|&i| scene.layout.is_leaf(i as u32));
    // It is likely in the closest group, and then hardly any other has to be looked at.
    let first = leaves().min_by(|a, b| least(*a).total_cmp(&least(*b)))?;
    let mut closest = look_at(first);
    let mut index = 0;
    while index < groups.len() {
        if least(index) >= closest {
            index = groups[index].end as usize;
            continue;
        }
        if index != first && scene.layout.is_leaf(index as u32) {
            closest = look_at(index);
        }
        index += 1;
    }
    best.1
}

/// The innermost group at a canvas position.
pub fn group_at(scene: &Scene, motion: &Motion, [x, y]: [f64; 2]) -> Option<u32> {
    let groups = &scene.layout.groups;
    let (mut index, mut found) = (0, None);
    while let Some(group) = groups.get(index) {
        let [group_x, group_y] = motion.group(index);
        let scale = motion.scale(index);
        let inside = (group_x - x).hypot(group_y - y) <= group.radius * scale;
        if inside && !group.alone {
            found = Some(index as u32);
        }
        index = if inside {
            index + 1
        } else {
            group.end as usize
        };
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photos_far_from_the_window_are_not_drawn_with_those_in_it() {
        assert!(few_ranges(&[]).is_empty());
        assert_eq!(few_ranges(&[3, 4, 5, 900_000]), [3..6, 900_000..900_001]);
        // As in rows of a crowded group.
        let rows: Vec<usize> = (0..1000)
            .flat_map(|row| (0..5).map(move |i| row * 1000 + i))
            .collect();
        let ranges = few_ranges(&rows);
        assert!(ranges.len() <= MOST_RANGES);
        for photo in rows {
            assert!(ranges.iter().any(|range| range.contains(&(photo as u32))));
        }
    }

    #[test]
    fn a_soft_picture_gets_sharp_slowly() {
        assert_eq!([0.2, 1.0].map(fade_over), [FADE; 2]);
        assert!(fade_over(1.4) > FADE * 1.2 && fade_over(1.4) < fade_over(2.0));
        assert_eq!(fade_over(40.0), SLOWEST_FADE);
    }

    #[test]
    fn asks_only_for_sizes_that_exist() {
        let size = |px| ThumbSize::new(px).unwrap();
        let max = size(512);
        assert_eq!(best_size(max, (6000, 4000), 100.0), (size(128), false));
        assert_eq!(best_size(max, (6000, 4000), 900.0), (max, true));
        assert_eq!(best_size(max, (300, 200), 100.0), (size(128), false));
        // The 512 px thumbnail already has every pixel of this photo.
        assert_eq!(best_size(max, (300, 200), 900.0), (max, false));
        assert_eq!(best_size(max, (20, 10), 900.0), (size(32), false));
    }

    #[test]
    fn far_out_photos_fade_and_none_appear_or_disappear_at_once() {
        assert_eq!(thinned(SMALLEST_PX), (1, 0.0, 1.0));
        let mut before = thinned(SMALLEST_PX);
        for step in 1..3000 {
            let typical = SMALLEST_PX * 0.998f64.powi(step);
            let now = thinned(typical);
            assert!(now.0.is_power_of_two() && (0.0..1.0).contains(&now.1));
            // How strongly the photo with this number is drawn.
            let strength = |(stride, fading, _): (u32, f32, f32), number: u32| match number
                .is_multiple_of(stride)
            {
                false => 0.0,
                true if (number / stride).is_multiple_of(2) => 1.0,
                true => 1.0 - fading,
            };
            for number in 0..64 {
                let change = strength(before, number) - strength(now, number);
                assert!(
                    (-0.001..0.02).contains(&change),
                    "{number}: {before:?} {now:?}"
                );
            }
            assert!((now.2 / before.2 - 1.0).abs() < 0.01);
            // As much of the window is covered as if all of them were drawn.
            let (stride, fading, enlarge) = now;
            let drawn = (1.0 - fading / 2.0) / stride as f32 * enlarge * enlarge;
            assert!(stride == 4096 || (drawn - 1.0).abs() < 0.001);
            before = now;
        }
    }
}
