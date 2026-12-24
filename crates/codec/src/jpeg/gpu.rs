//! Runs the algorithm of [`super::entropy`] on a GPU, many files per batch.

use super::entropy::{Block, Scan};
use super::Header;
use memories_gpu::{storage_buffer, wgpu, Compute, Gpu};

/// The batch needs more than this GPU allows. Split it, or use the CPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLarge;

/// Why a file must go to the CPU decoder. The rest of its batch is unaffected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The compressed data is damaged.
    Malformed,
    /// More synchronization passes would have been needed.
    NotSynchronized,
    /// The GPU stopped working.
    Lost,
}

impl Failure {
    pub(super) fn from_status(status: u32) -> Result<(), Self> {
        match status {
            0 => Ok(()),
            _ if status & 2 != 0 => Err(Self::NotSynchronized),
            _ => Err(Self::Malformed),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Smaller means more parallelism but more synchronization. At least 32.
    pub subsequence_bits: u32,
    pub sync_passes: u32,
}

impl Default for Options {
    /// Synthetic 4:2:0 images at quality 95 need 10 passes at this size and 18
    /// at half of it. To be tuned with real photos on real GPUs.
    fn default() -> Self {
        Self {
            subsequence_bits: 2048,
            sync_passes: 16,
        }
    }
}

/// A file to decode.
#[derive(Clone, Copy)]
pub struct File<'a> {
    pub header: &'a Header,
    pub scan: &'a Scan,
    /// Coefficients to keep per block, in zigzag order: even, at most 64. Small
    /// images need only the first few.
    pub keep: u32,
}

pub struct EntropyDecoder {
    guess: Compute,
    synchronize: Compute,
    write: Compute,
    sum_dc: Compute,
    apply_dc: Compute,
    scan_counts: memories_gpu::Scan,
    scan_dc: memories_gpu::Scan,
}

/// Results of one batch, still on the GPU.
pub struct Batch {
    /// Two 16-bit coefficients per word, [`File::keep`] per block, in zigzag order.
    pub coefficients: wgpu::Buffer,
    /// One word per file. Zero means success.
    pub status: wgpu::Buffer,
    /// Words of each file in `coefficients`.
    pub words: Vec<std::ops::Range<u32>>,
}

/// Everything the CPU prepares: one buffer to upload.
#[derive(Default)]
struct Input {
    tables: Vec<u32>,
    images: Vec<u32>,
    segments: Vec<u32>,
    subsequences: Vec<u32>,
    mcu_segments: Vec<u32>,
    data: Vec<u32>,
    words: Vec<std::ops::Range<u32>>,
}

const WORKGROUP: u32 = 64;

impl Input {
    fn new(files: &[File], subsequence_bits: u32) -> Option<Self> {
        let mut input = Self::default();
        let mut word_count = 0u32;
        for (image, file) in files.iter().enumerate() {
            let File { header, scan, keep } = *file;
            assert!(keep % 2 == 0 && (2..=64).contains(&keep));
            let block_words = keep / 2;
            let first_table = input.tables.len() as u32 / 96;
            let mut slots = [[0; 4]; 2];
            for (class, tables) in [&header.dc, &header.ac].into_iter().enumerate() {
                for (slot, table) in tables.iter().enumerate() {
                    if let Some(table) = table {
                        slots[class][slot] = input.tables.len() as u32 / 96;
                        table.pack(&mut input.tables);
                    }
                }
            }
            // Table numbers are packed into 8 bits.
            if first_table > 255 - 8 {
                return None;
            }

            let per_mcu = header.blocks_per_mcu();
            let start = input.images.len();
            input
                .images
                .extend([input.data.len() as u32, per_mcu, block_words]);
            for (component, c) in header.components.iter().enumerate() {
                let info = slots[0][c.dc as usize]
                    | slots[1][c.ac as usize] << 8
                    | (component as u32) << 16;
                input
                    .images
                    .extend(std::iter::repeat_n(info, (c.h * c.v).into()));
            }
            input.images.resize(start + 13, 0);

            let first_word = word_count;
            for segment in &scan.segments {
                let index = input.segments.len() as u32 / 8;
                let first = input.subsequences.len() as u32 / 3;
                let mut bit = segment.start_bit;
                while bit < segment.end_bit {
                    let end = bit.saturating_add(subsequence_bits).min(segment.end_bit);
                    input.subsequences.extend([index, bit, end]);
                    bit = end;
                }
                let count = input.subsequences.len() as u32 / 3 - first;
                input.segments.extend([
                    image as u32,
                    segment.end_bit,
                    first_word.checked_add(segment.first_block.checked_mul(block_words)?)?,
                    segment.blocks,
                    first,
                    count,
                    input.mcu_segments.len() as u32,
                    0,
                ]);
                let mcus = (segment.blocks / per_mcu) as usize;
                input.mcu_segments.extend(std::iter::repeat_n(index, mcus));
            }
            let words = (scan.block_count() as u32).checked_mul(block_words)?;
            word_count = word_count.checked_add(words)?;
            input.words.push(first_word..word_count);

            let mut words = scan.bytes.chunks(4).map(|chunk| {
                let mut word = [0xFF; 4];
                word[..chunk.len()].copy_from_slice(chunk);
                u32::from_be_bytes(word)
            });
            input.data.extend(&mut words);
            // Past the end the stream reads as ones, as in entropy.rs.
            input.data.extend([u32::MAX; 3]);
        }
        Some(input)
    }
}

impl EntropyDecoder {
    pub fn new(gpu: &Gpu) -> Self {
        let module = gpu
            .device
            .create_shader_module(wgpu::include_wgsl!("entropy.wgsl"));
        let compute = |entry_point| Compute::new(gpu, &module, entry_point);
        Self {
            guess: compute("guess"),
            synchronize: compute("synchronize"),
            write: compute("write"),
            sum_dc: compute("sum_dc"),
            apply_dc: compute("apply_dc"),
            scan_counts: memories_gpu::Scan::new(gpu, "u32", 1),
            scan_dc: memories_gpu::Scan::new(gpu, "vec4i", 4),
        }
    }

    /// Records the work for a batch. Later commands of the same encoder can use
    /// the results.
    pub fn decode(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        files: &[File],
        options: Options,
    ) -> Result<Batch, TooLarge> {
        assert!(options.subsequence_bits >= 32 && options.sync_passes > 0);
        let input = Input::new(files, options.subsequence_bits).ok_or(TooLarge)?;
        let subsequences = input.subsequences.len() as u32 / 3;
        let mcus = input.mcu_segments.len() as u32;
        let coefficient_words = input.words.last().map_or(0, |range| range.end);

        let mut words = input.tables;
        let mut offsets = Vec::new();
        for part in [
            input.images,
            input.segments,
            input.subsequences,
            input.mcu_segments,
            input.data,
        ] {
            offsets.push(words.len() as u32);
            words.extend(part);
        }
        offsets.extend([subsequences, mcus, 0]);

        let limits = gpu.device.limits();
        let largest = (words.len() as u64)
            .max(coefficient_words as u64)
            .max(subsequences as u64 * 2 + 2)
            .max(mcus as u64 * 4);
        let groups = subsequences.max(mcus).div_ceil(WORKGROUP);
        if largest * 4
            > limits
                .max_storage_buffer_binding_size
                .min(limits.max_buffer_size)
            || groups > limits.max_compute_workgroups_per_dimension
        {
            return Err(TooLarge);
        }

        let upload = |label, usage, words: &[u32]| {
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: bytes.len() as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.queue.write_buffer(&buffer, 0, &bytes);
            buffer
        };
        let params = upload("JPEG parameters", wgpu::BufferUsages::UNIFORM, &offsets);
        let input_buffer = upload("JPEG input", wgpu::BufferUsages::STORAGE, &words);
        let buffer = |label, words: u32| storage_buffer(gpu, label, words.into());
        let starts = buffer("JPEG starts", subsequences * 2);
        let mut ends = [
            buffer("JPEG ends A", subsequences * 2),
            buffer("JPEG ends B", subsequences * 2),
        ];
        let counts = buffer("JPEG block counts", subsequences + 1);
        let dc = buffer("JPEG DC sums", mcus * 4);
        let coefficients = buffer("JPEG coefficients", coefficient_words);
        let status = buffer("JPEG status", files.len() as u32);

        let per_subsequence = subsequences.div_ceil(WORKGROUP);
        let per_mcu = mcus.div_ceil(WORKGROUP);
        self.guess.dispatch(
            gpu,
            encoder,
            &[
                (0, &params),
                (1, &input_buffer),
                (2, &starts),
                (4, &ends[0]),
                (5, &counts),
            ],
            per_subsequence,
        );
        for _ in 0..options.sync_passes {
            self.synchronize.dispatch(
                gpu,
                encoder,
                &[
                    (0, &params),
                    (1, &input_buffer),
                    (2, &starts),
                    (3, &ends[0]),
                    (4, &ends[1]),
                    (5, &counts),
                ],
                per_subsequence,
            );
            ends.swap(0, 1);
        }
        self.scan_counts.record(gpu, encoder, &counts);
        self.write.dispatch(
            gpu,
            encoder,
            &[
                (0, &params),
                (1, &input_buffer),
                (2, &starts),
                (3, &ends[0]),
                (5, &counts),
                (6, &coefficients),
                (7, &status),
            ],
            per_subsequence,
        );
        let dc_buffers = [
            (0, &params),
            (1, &input_buffer),
            (6, &coefficients),
            (8, &dc),
        ];
        self.sum_dc.dispatch(gpu, encoder, &dc_buffers, per_mcu);
        self.scan_dc.record(gpu, encoder, &dc);
        self.apply_dc.dispatch(gpu, encoder, &dc_buffers, per_mcu);
        Ok(Batch {
            coefficients,
            status,
            words: input.words,
        })
    }
}

impl Batch {
    /// Copies all coefficients back. For tests: it stalls, and needs files with
    /// all coefficients kept.
    pub fn read(&self, gpu: &Gpu) -> Vec<Result<Vec<Block>, Failure>> {
        let status = gpu.read_u32(&self.status);
        let words = gpu.read_u32(&self.coefficients);
        self.words
            .iter()
            .zip(status)
            .map(|(range, status)| {
                Failure::from_status(status)?;
                let blocks = words[range.start as usize..range.end as usize]
                    .as_chunks::<32>()
                    .0
                    .iter()
                    .map(|words| {
                        std::array::from_fn(|i| (words[i / 2] >> (i % 2 * 16)) as u16 as i16)
                    });
                Ok(blocks.collect())
            })
            .collect()
    }
}
