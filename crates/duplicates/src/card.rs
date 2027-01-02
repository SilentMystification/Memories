//! The search for altered copies on the graphics card: the same as [`Changes::prints`] and
//! [`Index::near`], for many photos at once. Whoever uses it compares it with the processor
//! first, and goes on there if it fails.

use crate::possible::{Changes, Grid, Index, Sums, MOST_BITS};
use crate::{BANDS, MAX_NEIGHBORS};
use memories_faults::catch;
use memories_gpu::wgpu;
use memories_gpu::{storage_buffer, Compute, Gpu};
use std::collections::HashMap;
use std::time::Duration;

/// Photos that are looked up at once. Few enough that the card stays free for drawing.
pub const AT_ONCE: usize = 512;
/// Values of a band, and where the last one ends.
const VALUES: usize = (1 << 16) + 1;
/// Of a thumbnail of 64 pixels, with one more in each direction.
const MOST_SUMS: usize = 65 * 65;
const MOST_CHANGES: usize = 24;
/// Words of a [`Grid`] as `card.wgsl` reads it.
const GRID: usize = 1 + 2 * 36 + 2 * 9;
/// One side is always 64 pixels long, so that there are not many.
const MOST_SIZES: usize = 160;
/// Pairs for which there is room. Only photos that are all alike, such as black ones, give more.
const ROOM: usize = 1 << 16;
/// A driver that needs longer than this does not answer any more.
const PATIENCE: Duration = Duration::from_secs(20);

pub struct OnCard {
    gpu: Gpu,
    change: Compute,
    look_up: Compute,
    counts: wgpu::Buffer,
    jobs: wgpu::Buffer,
    changed: wgpu::Buffer,
    sums: wgpu::Buffer,
    grids: wgpu::Buffer,
    index: [wgpu::Buffer; 4],
    count: wgpu::Buffer,
    near: wgpu::Buffer,
    /// Where the grids of each size begin, and how many changes there are.
    sizes: HashMap<(u32, u32), (usize, usize)>,
}

/// Why the processor has to look up these photos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotFound {
    /// There is more than the card has room for. It can go on with others.
    TooMany,
    /// The card does not work any more.
    Failed,
}

/// What the card is working on.
pub struct Pending {
    photos: usize,
    result: wgpu::Buffer,
    submission: wgpu::SubmissionIndex,
}

fn bytes<T: Copy, const N: usize>(all: &[T], of: impl Fn(T) -> [u8; N]) -> Vec<u8> {
    let mut out = vec![0; all.len() * N];
    let both = out.as_chunks_mut::<N>().0.iter_mut().zip(all);
    both.for_each(|(out, one)| *out = of(*one));
    out
}

fn words(grid: &Grid) -> Vec<u32> {
    let mut out = vec![grid.swapped as u32];
    for (edges, most) in [(&grid.across, 36), (&grid.down, 36)] {
        let end = out.len() + most;
        out.extend(edges.iter().flat_map(|(at, share)| [*at, share.to_bits()]));
        out.resize(end, 0);
    }
    for sizes in [&grid.columns, &grid.rows] {
        let end = out.len() + 9;
        out.extend(sizes.iter().map(|size| size.to_bits()));
        out.resize(end, 0);
    }
    out
}

impl OnCard {
    /// `None` if the library is too large for this card, or the card does not work.
    pub fn new(gpu: &Gpu, index: &Index) -> Option<Self> {
        let limits = gpu.device.limits();
        let largest = (index.prints.len() * BANDS * 8) as u64;
        let fits = largest <= limits.max_storage_buffer_binding_size
            && largest <= limits.max_buffer_size
            && limits.max_storage_buffers_per_shader_stage >= 8;
        if !fits || index.prints.is_empty() {
            return None;
        }
        catch("looking for altered copies on the graphics card", || {
            Self::open(gpu, index)
        })
        .ok()
    }

    fn open(gpu: &Gpu, index: &Index) -> Self {
        let source = format!(
            "const BANDS = {BANDS}u;\nconst VALUES = {VALUES}u;\nconst MOST_BITS = {MOST_BITS}u;\n\
             const MAX_NEIGHBORS = {MAX_NEIGHBORS}u;\n{}",
            include_str!("card.wgsl")
        );
        let module = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("altered copies"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
        let empty = |label: &str, words: usize| storage_buffer(gpu, label, words as u64);
        let photos = index.prints.len();
        let of_index = [
            empty("starts", BANDS * VALUES),
            empty("halves", BANDS * photos * 2),
            empty("order", BANDS * photos),
            empty("prints", photos * 4),
        ];
        let [starts, halves, order, prints] = &of_index;
        // One after the other, so that there is no second copy of everything in memory.
        for (n, band) in index.bands.iter().enumerate() {
            let fill = |buffer: &wgpu::Buffer, data: Vec<u8>| {
                let at = n * data.len();
                gpu.queue.write_buffer(buffer, at as u64, &data);
            };
            fill(starts, bytes(&band.starts, u32::to_le_bytes));
            fill(halves, bytes(&band.halves, u64::to_le_bytes));
            fill(order, bytes(&band.order, u32::to_le_bytes));
            gpu.queue.submit([]);
        }
        let all = bytes(index.prints, |print| print.0.to_le_bytes());
        gpu.queue.write_buffer(prints, 0, &all);
        let counts = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("counts"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            change: Compute::new(gpu, &module, "change"),
            look_up: Compute::new(gpu, &module, "look_up"),
            counts,
            jobs: empty("jobs", AT_ONCE * MOST_CHANGES * 4),
            changed: empty("changed", AT_ONCE * MOST_CHANGES * 4),
            sums: empty("sums", AT_ONCE * MOST_SUMS),
            grids: empty("grids", MOST_SIZES * MOST_CHANGES * 2 * GRID),
            index: of_index,
            count: empty("count", 1),
            near: empty("near", ROOM * 2),
            sizes: HashMap::new(),
            gpu: gpu.clone(),
        }
    }

    /// Begins to look up at most [`AT_ONCE`] photos. `None` if the card cannot.
    pub fn begin(&mut self, changes: &Changes, photos: &[Option<Sums>]) -> Option<Pending> {
        let begin = || self.submit(changes, photos);
        catch("looking for altered copies on the graphics card", begin).ok()?
    }

    fn submit(&mut self, changes: &Changes, photos: &[Option<Sums>]) -> Option<Pending> {
        if photos.len() > AT_ONCE {
            return None;
        }
        // Straight into the memory of the driver: to gather several megabytes in new memory
        // first took longer than the card needs for all of it.
        let all: usize = photos.iter().flatten().map(|own| own.sums.len()).sum();
        let mut sums = match wgpu::BufferSize::new(all as u64 * 4) {
            Some(size) if all <= AT_ONCE * MOST_SUMS => {
                Some(self.gpu.queue.write_buffer_with(&self.sums, 0, size)?)
            }
            Some(_) => return None,
            None => None,
        };
        let (mut begin, mut jobs) = (0, Vec::new());
        for (photo, own) in photos.iter().enumerate() {
            let Some(own) = own else { continue };
            if own.sums.len() > MOST_SUMS {
                return None;
            }
            let (from, count) = self.grids_of(changes, own.size())?;
            let (at, row) = (begin as u32, own.size().0 + 1);
            jobs.extend((0..count).flat_map(|change| {
                let grids = (from + change) * 2 * GRID;
                [at, row, grids as u32, photo as u32]
            }));
            let end = begin + own.sums.len();
            if let Some(sums) = &mut sums {
                let own = bytes(&own.sums, |sum| sum.to_le_bytes());
                sums.slice(begin * 4..end * 4).copy_from_slice(&own);
            }
            begin = end;
        }
        let (gpu, count) = (&self.gpu, jobs.len() / 4);
        drop(sums);
        gpu.queue
            .write_buffer(&self.jobs, 0, &bytes(&jobs, u32::to_le_bytes));
        let counts = bytes(&[count as u32, ROOM as u32], u32::to_le_bytes);
        gpu.queue.write_buffer(&self.counts, 0, &counts);
        let result = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("found"),
            size: 8 + self.near.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.clear_buffer(&self.count, 0, None);
        let of_change = [
            (0, &self.counts),
            (1, &self.jobs),
            (2, &self.changed),
            (3, &self.sums),
            (4, &self.grids),
        ];
        let groups = count.div_ceil(64) as u32;
        self.change.dispatch(gpu, &mut encoder, &of_change, groups);
        let [starts, halves, order, prints] = &self.index;
        let of_look_up = [
            (0, &self.counts),
            (1, &self.jobs),
            (2, &self.changed),
            (5, starts),
            (6, halves),
            (7, order),
            (8, prints),
            (9, &self.count),
            (10, &self.near),
        ];
        let groups = (count * BANDS).div_ceil(64) as u32;
        self.look_up
            .dispatch(gpu, &mut encoder, &of_look_up, groups);
        encoder.copy_buffer_to_buffer(&self.count, 0, &result, 0, 4);
        encoder.copy_buffer_to_buffer(&self.near, 0, &result, 8, self.near.size());
        Some(Pending {
            photos: photos.len(),
            submission: gpu.queue.submit([encoder.finish()])?,
            result,
        })
    }

    /// Where the grids for thumbnails of this size are on the card, and how many changes.
    fn grids_of(&mut self, changes: &Changes, size: (u32, u32)) -> Option<(usize, usize)> {
        if let Some(known) = self.sizes.get(&size) {
            return Some(*known);
        }
        let all = changes.of(size);
        if self.sizes.len() == MOST_SIZES || all.len() > MOST_CHANGES {
            return None;
        }
        let from = self.sizes.len() * MOST_CHANGES;
        let data: Vec<u32> = all.iter().flatten().flat_map(words).collect();
        let at = from * 2 * GRID * 4;
        self.gpu
            .queue
            .write_buffer(&self.grids, at as u64, &bytes(&data, u32::to_le_bytes));
        self.sizes.insert(size, (from, all.len()));
        Some((from, all.len()))
    }

    /// Waits for what was found for each of the photos: the places of others, in order.
    pub fn wait(&self, pending: Pending) -> Result<Vec<Vec<u32>>, NotFound> {
        let wait = || self.read(pending);
        catch("looking for altered copies on the graphics card", wait)
            .unwrap_or(Err(NotFound::Failed))
    }

    fn read(&self, pending: Pending) -> Result<Vec<Vec<u32>>, NotFound> {
        let (sender, mapped) = std::sync::mpsc::channel();
        let all = pending.result.slice(..);
        all.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result.is_ok());
        });
        let waited = self.gpu.device.poll(wgpu::PollType::Wait {
            submission_index: Some(pending.submission),
            timeout: Some(PATIENCE),
        });
        if waited.is_err() || !mapped.try_recv().unwrap_or(false) {
            return Err(NotFound::Failed);
        }
        let data = all.get_mapped_range().map_err(|_| NotFound::Failed)?;
        let words = data.as_chunks::<4>().0;
        let word = |at: usize| u32::from_le_bytes(words[at]) as usize;
        let count = word(0);
        if count > ROOM {
            return Err(NotFound::TooMany);
        }
        let mut found = vec![Vec::new(); pending.photos];
        for i in 0..count {
            let own = found.get_mut(word(2 + i * 2)).ok_or(NotFound::Failed)?;
            own.push(word(3 + i * 2) as u32);
        }
        for found in &mut found {
            found.sort_unstable();
            found.dedup();
        }
        Ok(found)
    }
}
