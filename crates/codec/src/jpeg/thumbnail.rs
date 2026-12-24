//! Thumbnails made entirely on the GPU: compressed file in, BC1 out.

use super::entropy::Scan;
use super::gpu::{EntropyDecoder, Failure, File, Options, TooLarge};
use super::Header;
use crate::color::Profile;
use memories_gpu::{storage_buffer, wgpu, Compute, Gpu};
use wgpu::util::DeviceExt as _;

/// One photo to make thumbnails of.
pub struct Photo<'a> {
    pub header: &'a Header,
    pub scan: &'a Scan,
    /// EXIF orientation, 1 to 8.
    pub orientation: u16,
    /// Color space, unless it is sRGB.
    pub profile: Option<&'a Profile>,
    /// Upright sizes, smallest first, none larger than the photo.
    pub sizes: &'a [(u32, u32)],
}

pub struct Thumbnailer {
    entropy: EntropyDecoder,
    planes: Compute,
    convert: Compute,
    shrink: Compute,
    compress: Compute,
}

/// Matches `Job` in thumbnail.wgsl, as 32-bit words.
#[derive(Clone, Copy, Default)]
struct Job {
    source: u32,
    target: u32,
    source_size: [u32; 2],
    target_size: [u32; 2],
    block_words: u32,
    blocks_per_mcu: u32,
    first_block: u32,
    quantization: u32,
    sampling: [u32; 2],
    block_size: [u32; 2],
    chroma: [u32; 2],
    chroma_scale: [f32; 2],
    chroma_size: [u32; 2],
    components: u32,
    orientation: u32,
    extent: [f32; 2],
    profile: u32,
}

impl Job {
    fn words(&self) -> [u32; 28] {
        let [a, b] = [self.source_size, self.target_size];
        let [c, d] = [self.sampling, self.block_size];
        let scale = self.chroma_scale.map(f32::to_bits);
        let extent = self.extent.map(f32::to_bits);
        [
            self.source,
            self.target,
            a[0],
            a[1],
            b[0],
            b[1],
            self.block_words,
            self.blocks_per_mcu,
            self.first_block,
            self.quantization,
            c[0],
            c[1],
            d[0],
            d[1],
            self.chroma[0],
            self.chroma[1],
            scale[0],
            scale[1],
            self.chroma_size[0],
            self.chroma_size[1],
            self.components,
            self.orientation,
            extent[0],
            extent[1],
            self.profile,
            0,
            0,
            0,
        ]
    }
}

/// As in thumbnail.wgsl.
const NO_PROFILE: u32 = u32::MAX;

#[derive(Clone, Copy)]
enum Step {
    Planes,
    Convert,
    Shrink,
    Compress,
}

/// How a photo is decoded at a reduced size.
struct Reduction {
    /// Pixels per 8x8 block of the component with the finest sampling.
    scale: u32,
    /// Coefficients needed per block.
    keep: u32,
}

impl Reduction {
    /// The smallest size that still covers the largest thumbnail.
    fn new(photo: &Photo) -> Self {
        let (w, h) = (photo.header.width, photo.header.height);
        let largest = photo.sizes.last().map_or(1, |&(w, h)| w.max(h));
        let scale = [1, 2, 4]
            .into_iter()
            .find(|scale| w.max(h) * scale / 8 >= largest)
            .unwrap_or(8);
        let (max_h, max_v) = photo.header.max_sampling();
        // A coarser component gets more pixels per block, up to all 8.
        let finest = |c: &super::Component| {
            let across = scale * max_h / c.h as u32;
            let down = scale * max_v / c.v as u32;
            across.max(down).min(8)
        };
        let needed = photo.header.components.iter().map(finest).max();
        Self {
            scale,
            // The last coefficient of a 1, 2 or 4 pixel block is number 0, 4 or
            // 24 in zigzag order.
            keep: match needed {
                Some(1) => 2,
                Some(2) => 6,
                Some(3 | 4) => 26,
                _ => 64,
            },
        }
    }
}

/// Block sizes the shader supports: a power of two, at most 8.
fn block_size(scale: u32, max: u32, own: u8) -> u32 {
    let wanted = (scale * max / own as u32).min(8);
    // Sampling factors of 3 round down, and interpolation does the rest.
    1 << wanted.ilog2()
}

/// BC1 data of one photo for each size, or why the CPU has to make it.
pub type Images = Result<Vec<Vec<u8>>, Failure>;

/// Results of one batch on their way back from the GPU.
pub struct Pending {
    buffer: wgpu::Buffer,
    /// Byte ranges per photo and size.
    ranges: Vec<Vec<std::ops::Range<usize>>>,
    submission: Option<wgpu::SubmissionIndex>,
}

impl Thumbnailer {
    pub fn new(gpu: &Gpu) -> Self {
        let module = gpu
            .device
            .create_shader_module(wgpu::include_wgsl!("thumbnail.wgsl"));
        let compute = |entry_point| Compute::new(gpu, &module, entry_point);
        Self {
            entropy: EntropyDecoder::new(gpu),
            planes: compute("planes_from_blocks"),
            convert: compute("convert"),
            shrink: compute("shrink"),
            compress: compute("compress"),
        }
    }

    /// Starts a batch. Fails without doing anything if it needs more memory
    /// than this GPU allows in one buffer; smaller batches may work.
    pub fn submit(
        &self,
        gpu: &Gpu,
        photos: &[Photo],
        options: Options,
    ) -> Result<Pending, TooLarge> {
        let reductions: Vec<Reduction> = photos.iter().map(Reduction::new).collect();
        let files: Vec<File> = photos
            .iter()
            .zip(&reductions)
            .map(|(photo, reduction)| File {
                header: photo.header,
                scan: photo.scan,
                keep: reduction.keep,
            })
            .collect();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let batch = self.entropy.decode(gpu, &mut encoder, &files, options)?;

        let mut plan = Plan::default();
        for ((photo, reduction), words) in photos.iter().zip(&reductions).zip(&batch.words) {
            plan.add(photo, reduction, words.start).ok_or(TooLarge)?;
        }
        let limits = gpu.device.limits();
        let largest = plan.plane_words.max(plan.pixel_words) as u64 * 4;
        let most_groups = plan.steps.iter().flat_map(|s| s.2).max().unwrap_or(0);
        if largest > limits.max_storage_buffer_binding_size
            || most_groups > limits.max_compute_workgroups_per_dimension
        {
            return Err(TooLarge);
        }

        let init = |label, usage, contents: &[u8]| {
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents,
                    usage,
                })
        };
        // All jobs in one buffer, at the distance uniform bindings need.
        let stride = limits.min_uniform_buffer_offset_alignment.max(128) as usize;
        let mut bytes = vec![0; plan.steps.len().max(1) * stride];
        for ((_, job, _), out) in plan.steps.iter().zip(bytes.chunks_mut(stride)) {
            for (word, out) in job.words().iter().zip(out.as_chunks_mut::<4>().0) {
                *out = word.to_le_bytes();
            }
        }
        let jobs = init("thumbnail jobs", wgpu::BufferUsages::UNIFORM, &bytes);
        let bytes: Vec<u8> = plan
            .quantization
            .iter()
            .flat_map(|q| q.to_le_bytes())
            .collect();
        let quantization = init("quantization", wgpu::BufferUsages::STORAGE, &bytes);
        let planes = storage_buffer(gpu, "planes", plan.plane_words.into());
        let pixels = storage_buffer(gpu, "pixels", plan.pixel_words.into());
        let blocks = storage_buffer(gpu, "BC1", plan.block_words.into());
        for (i, (step, _, groups)) in plan.steps.iter().enumerate() {
            let job = wgpu::BufferBinding {
                buffer: &jobs,
                offset: (i * stride) as u64,
                size: wgpu::BufferSize::new(4 * 28),
            };
            let (compute, buffers): (_, &[(u32, &wgpu::Buffer)]) = match step {
                Step::Planes => (
                    &self.planes,
                    &[(1, &batch.coefficients), (2, &quantization), (3, &planes)],
                ),
                Step::Convert => (
                    &self.convert,
                    &[(2, &quantization), (3, &planes), (4, &pixels)],
                ),
                Step::Shrink => (&self.shrink, &[(4, &pixels)]),
                Step::Compress => (&self.compress, &[(4, &pixels), (5, &blocks)]),
            };
            compute.dispatch_with(gpu, &mut encoder, Some(job), buffers, *groups);
        }

        // Status first, then the images.
        let status_size = batch.status.size();
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("thumbnails"),
            size: status_size + blocks.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_buffer_to_buffer(&batch.status, 0, &buffer, 0, status_size);
        encoder.copy_buffer_to_buffer(&blocks, 0, &buffer, status_size, blocks.size());
        let submission = gpu.queue.submit([encoder.finish()]);
        for range in plan.ranges.iter_mut().flatten() {
            range.start += status_size as usize;
            range.end += status_size as usize;
        }
        Ok(Pending {
            buffer,
            ranges: plan.ranges,
            submission,
        })
    }
}

/// Dispatches and buffer sizes for a batch.
#[derive(Default)]
struct Plan {
    steps: Vec<(Step, Job, [u32; 2])>,
    quantization: Vec<f32>,
    plane_words: u32,
    pixel_words: u32,
    block_words: u32,
    ranges: Vec<Vec<std::ops::Range<usize>>>,
}

/// Reserves words in a buffer. `None` if positions no longer fit 32 bits.
fn reserve(total: &mut u32, words: u64) -> Option<u32> {
    let start = *total;
    *total = u32::try_from(start as u64 + words).ok()?;
    Some(start)
}

impl Plan {
    fn add(&mut self, photo: &Photo, reduction: &Reduction, coefficients: u32) -> Option<()> {
        let header = photo.header;
        let (mcus_x, mcus_y) = header.mcus();
        let (max_h, max_v) = header.max_sampling();
        let mut first_block = 0;
        // Offset, size and block size of each plane.
        let mut planes = Vec::new();
        for c in &header.components {
            let (h, v) = (c.h as u32, c.v as u32);
            let size = [
                block_size(reduction.scale, max_h, c.h),
                block_size(reduction.scale, max_v, c.v),
            ];
            let plane = [mcus_x * h * size[0], mcus_y * v * size[1]];
            let target = reserve(&mut self.plane_words, plane[0] as u64 * plane[1] as u64)?;
            let quantization = self.quantization.len() as u32;
            let table = header.quant[c.quant as usize].as_ref()?;
            self.quantization.extend(table.map(f32::from));
            let job = Job {
                source: coefficients,
                target,
                source_size: [mcus_x, mcus_y],
                block_words: reduction.keep / 2,
                blocks_per_mcu: header.blocks_per_mcu(),
                first_block,
                quantization,
                sampling: [h, v],
                block_size: size,
                ..Default::default()
            };
            let groups = (mcus_x * mcus_y * h * v).div_ceil(64);
            self.steps.push((Step::Planes, job, [groups, 1]));
            first_block += h * v;
            // Samples per full-size pixel.
            let density = [
                (h * size[0]) as f32 / (8 * max_h) as f32,
                (v * size[1]) as f32 / (8 * max_v) as f32,
            ];
            planes.push((target, plane, density));
        }

        // The first component is the finest in every normal file; if not, the
        // CPU decoder is the better choice.
        let (source, luma_size, density) = planes[0];
        let exact = [
            header.width as f32 * density[0],
            header.height as f32 * density[1],
        ];
        let stored = exact.map(|side| (side.ceil() as u32).max(1));
        let sideways = photo.orientation >= 5 && photo.orientation <= 8;
        let turn = |[a, b]: [u32; 2]| if sideways { [b, a] } else { [a, b] };
        let mut size = turn(stored);
        let mut extent = if sideways {
            [exact[1], exact[0]]
        } else {
            exact
        };
        let words = |[w, h]: [u32; 2]| w as u64 * h as u64 * 3;
        let mut pixels = reserve(&mut self.pixel_words, words(size))?;
        let mut job = Job {
            source,
            target: pixels,
            source_size: luma_size,
            target_size: size,
            components: planes.len() as u32,
            orientation: photo.orientation.into(),
            profile: NO_PROFILE,
            ..Default::default()
        };
        if let [_, cb, cr] = planes[..] {
            if cb.1 != cr.1 {
                return None;
            }
            job.chroma = [cb.0, cr.0];
            job.chroma_size = cb.1;
            job.chroma_scale = [cb.2[0] / density[0], cb.2[1] / density[1]];
        }
        if let Some(profile) = photo.profile {
            job.profile = self.quantization.len() as u32;
            self.quantization.extend(profile.curves.iter().flatten());
            self.quantization.extend(profile.matrix.iter().flatten());
        }
        let tiles = |[w, h]: [u32; 2]| [w.div_ceil(8), h.div_ceil(8)];
        self.steps.push((Step::Convert, job, tiles(size)));

        let mut ranges = Vec::new();
        for &(w, h) in photo.sizes.iter().rev() {
            let new = [w, h];
            let target = reserve(&mut self.pixel_words, words(new))?;
            let job = Job {
                source: pixels,
                target,
                source_size: size,
                target_size: new,
                extent,
                ..Default::default()
            };
            self.steps.push((Step::Shrink, job, tiles(new)));
            (pixels, size, extent) = (target, new, new.map(|side| side as f32));

            let blocks = new.map(|side| side.div_ceil(4));
            let count = blocks[0] as u64 * blocks[1] as u64 * 2;
            let target = reserve(&mut self.block_words, count)?;
            let job = Job {
                source: pixels,
                target,
                source_size: new,
                ..Default::default()
            };
            self.steps.push((Step::Compress, job, tiles(blocks)));
            let start = target as usize * 4;
            ranges.push(start..start + count as usize * 4);
        }
        ranges.reverse();
        self.ranges.push(ranges);
        Some(())
    }
}

impl Pending {
    /// Waits for the batch. Gives the BC1 data of each size per photo.
    pub fn wait(self, gpu: &Gpu) -> Result<Vec<Images>, wgpu::PollError> {
        let (sender, mapped) = std::sync::mpsc::channel();
        self.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = sender.send(result.is_ok());
            });
        gpu.device.poll(wgpu::PollType::Wait {
            submission_index: self.submission.clone(),
            timeout: None,
        })?;
        let view = match mapped.recv() {
            Ok(true) => self.buffer.slice(..).get_mapped_range().ok(),
            _ => None,
        };
        let results = self.ranges.iter().enumerate().map(|(i, ranges)| {
            // Without data the GPU was lost, and the CPU has to take over.
            let data = view.as_deref().ok_or(Failure::Lost)?;
            let status = data.get(i * 4).copied().unwrap_or(1);
            Failure::from_status(status.into())?;
            Ok(ranges.iter().map(|r| data[r.clone()].to_vec()).collect())
        });
        Ok(results.collect())
    }
}
