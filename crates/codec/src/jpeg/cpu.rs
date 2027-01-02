//! One baseline JPEG on all processor cores, for a photo that the user is waiting for.
//!
//! The compressed data has no marks to start from, but a decoder that starts anywhere
//! soon falls into step (see `entropy.rs`). So:
//!
//! 1. Each piece of the data is decoded from a guess up to its end. Where each group of
//!    blocks (MCU) starts is written down.
//! 2. Each piece goes on into the next one until both agree on where a group starts. From
//!    there on, the next piece was right.
//! 3. Now it is known where on the picture each group is, and how bright the one before it
//!    was, which brightness is relative to. Rows are put together and turned into colors.
//!
//! Blocks become pixels in step 1, at the size that is wanted. A block with half the colors
//! gets twice the size, so nothing is enlarged afterwards.

use super::entropy::{Scan, Segment};
use super::{Error, Header, HuffTable};
use std::sync::{Mutex, PoisonError};

/// Runs a function for each number below a count, on several threads, and returns when all
/// are done.
pub type Split<'a> = &'a dyn Fn(usize, &(dyn Fn(usize) + Sync));

/// What this gives for each number below a count, in their order.
pub(crate) fn each<T: Send>(
    split: Split,
    count: usize,
    make: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    let made: Vec<Mutex<Option<T>>> = (0..count).map(|_| Mutex::new(None)).collect();
    split(count, &|i| {
        let one = make(i);
        *made[i].lock().unwrap_or_else(PoisonError::into_inner) = Some(one);
    });
    let made = made.into_iter().map(|one| one.into_inner());
    made.map(|one| {
        one.unwrap_or_else(PoisonError::into_inner)
            .expect("all are made")
    })
    .collect()
}

/// Bytes of a piece at least. Falling into step takes a few hundred.
const PIECE: u32 = 32 << 10;
const MOST_PIECES: u32 = 64;
/// Pixels are kept with four bits behind the point.
const POINT: f32 = 16.0;

const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// Codes up to this length are looked up at once.
const FAST: u32 = 11;

struct Table<'a> {
    /// Length of the code and its symbol. 0 if the code is longer.
    fast: Vec<u16>,
    slow: &'a HuffTable,
}

impl<'a> Table<'a> {
    fn new(slow: &'a HuffTable) -> Self {
        let entry = |bits: u32| match slow.lookup(bits << (16 - FAST)) {
            Some((length, symbol)) if length <= FAST => (length as u16) << 8 | symbol as u16,
            _ => 0,
        };
        Self {
            fast: (0..1 << FAST).map(entry).collect(),
            slow,
        }
    }
}

/// Codes of frequencies together with the values that follow them, for all that fit into
/// [`FAST`] bits, which are nearly all: bits in the lowest byte, then how many places it
/// goes on, then the value. 0 for the others.
fn values_too(slow: &HuffTable) -> Vec<u32> {
    let entry = |bits: u32| {
        let (length, symbol) = slow.lookup(bits << (16 - FAST))?;
        let (run, size) = ((symbol >> 4) as u32, (symbol & 15) as u32);
        let left = FAST.checked_sub(length + size)?;
        if size == 0 || size > 10 {
            return None;
        }
        let raw = (bits >> left & ((1 << size) - 1)) as i32;
        let value = extended(raw, size);
        Some((value as i16 as u16 as u32) << 16 | (run + 1) << 8 | (length + size))
    };
    (0..1 << FAST)
        .map(|bits| entry(bits).unwrap_or(0))
        .collect()
}

/// A value of so many bits as JPEG writes them: those that begin with 0 are negative.
#[inline(always)]
fn extended(raw: i32, size: u32) -> i32 {
    if raw < 1 << (size - 1) {
        raw - (1 << size) + 1
    } else {
        raw
    }
}

/// What a frequency adds to the pixels.
#[derive(Clone, Copy)]
struct Wave {
    /// The line of frequencies, or 8 for one that is finer than the pixels.
    line: u8,
    /// Along the line, with the quantization.
    along: [f32; 16],
}

/// How a block of a component becomes pixels.
struct Kind<'a> {
    component: usize,
    dc: Table<'a>,
    ac: Table<'a>,
    values: Vec<u32>,
    /// By their place in the file.
    waves: Vec<Wave>,
    width: usize,
    height: usize,
    down: Basis,
}

/// For each frequency its value at each pixel.
type Basis = [[f32; 16]; 8];

fn basis(size: usize) -> Basis {
    std::array::from_fn(|u| {
        std::array::from_fn(|x| {
            if u >= size || x >= size {
                return 0.0;
            }
            let angle = (2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / (2 * size) as f64;
            let scale = if u == 0 { 0.5f64.sqrt() } else { 1.0 };
            (angle.cos() * scale / 2.0) as f32
        })
    })
}

/// Reads bits of data without byte stuffing. Past the end there are ones.
struct Bits<'a> {
    data: &'a [u8],
    /// The next byte to load.
    at: usize,
    buffer: u64,
    /// Bits in the buffer, at its top.
    count: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8], bit: u32) -> Self {
        let mut out = Self {
            data,
            at: bit as usize / 8,
            buffer: 0,
            count: 0,
        };
        out.fill();
        out.skip(bit % 8);
        out
    }

    fn position(&self) -> u32 {
        (self.at as u32 * 8).wrapping_sub(self.count)
    }

    /// At least 56 bits, enough for a code and its value.
    #[inline(always)]
    fn fill(&mut self) {
        if let Some(bytes) = self.data.get(self.at..self.at + 8) {
            let next = u64::from_be_bytes(bytes.try_into().unwrap_or_default());
            self.buffer |= next >> self.count;
            let taken = (63 - self.count) / 8;
            self.at += taken as usize;
            self.count += taken * 8;
            // What is below is not counted, and comes again.
            self.buffer &= u64::MAX << (64 - self.count);
        } else {
            while self.count <= 56 {
                let byte = self.data.get(self.at).copied().unwrap_or(0xFF);
                self.buffer |= (byte as u64) << (56 - self.count);
                self.at += 1;
                self.count += 8;
            }
        }
    }

    #[inline(always)]
    fn skip(&mut self, bits: u32) {
        self.buffer <<= bits;
        self.count -= bits;
    }

    /// The next code. `None` if there is no such code.
    #[inline(always)]
    fn code(&mut self, table: &Table) -> Option<u8> {
        let entry = table.fast[(self.buffer >> (64 - FAST)) as usize];
        if entry != 0 {
            self.skip((entry >> 8) as u32);
            return Some(entry as u8);
        }
        let (length, symbol) = table.slow.lookup((self.buffer >> 48) as u32)?;
        self.skip(length);
        Some(symbol)
    }

    /// A value of 1 to 11 bits.
    #[inline(always)]
    fn value(&mut self, size: u32) -> i32 {
        let raw = (self.buffer >> (64 - size)) as i32;
        self.skip(size);
        extended(raw, size)
    }
}

type Dc = [i32; 3];

/// Groups of blocks that were decoded in one go.
#[derive(Default)]
struct Piece {
    pixels: Vec<i16>,
    /// Bit where each group starts, and the brightness before it.
    starts: Vec<(u32, Dc)>,
    /// The first group with an error, counted from the end of the list: errors before the
    /// piece fell into step do not matter.
    last_error: Option<usize>,
    /// Behind the last group.
    end: (u32, Dc),
    /// The first group that is right.
    first: usize,
}

struct Decoder<'a> {
    scan: &'a Scan,
    /// Of each block in a group.
    blocks: Vec<Kind<'a>>,
    /// Pixels of a group, all blocks one after the other.
    group: usize,
}

impl Decoder<'_> {
    /// Decodes one block. Returns whether it is valid.
    #[inline(always)]
    fn block(&self, bits: &mut Bits, kind: &Kind, dc: &mut Dc, out: &mut [i16]) -> bool {
        // The compiler makes a loop without a rest of each.
        match kind.width {
            16 => self.block_of::<16>(bits, kind, dc, out),
            8 => self.block_of::<8>(bits, kind, dc, out),
            4 => self.block_of::<4>(bits, kind, dc, out),
            2 => self.block_of::<2>(bits, kind, dc, out),
            _ => self.block_of::<1>(bits, kind, dc, out),
        }
    }

    #[inline(always)]
    fn block_of<const W: usize>(
        &self,
        bits: &mut Bits,
        kind: &Kind,
        dc: &mut Dc,
        out: &mut [i16],
    ) -> bool {
        let mut valid = true;
        bits.fill();
        match bits.code(&kind.dc) {
            Some(size @ 1..=11) => {
                let sum = &mut dc[kind.component];
                *sum = sum.wrapping_add(bits.value(size.into()));
            }
            Some(0) => {}
            _ => {
                bits.skip(1);
                valid = false;
            }
        }
        // Columns are done at once, one line of frequencies after the other.
        let mut lines = [[0f32; W]; 8];
        let mut used = 1usize;
        lines[0].fill(dc[kind.component] as f32 * kind.waves[0].along[0]);
        let mut place = 1;
        let mut flat = true;
        let (values, waves) = (&kind.values[..1 << FAST], &kind.waves[..64]);
        while place < 64 {
            // Enough for the longest code and its value.
            if bits.count < 32 {
                bits.fill();
            }
            let known = values[(bits.buffer >> (64 - FAST)) as usize];
            let value = if known != 0 {
                bits.skip(known & 0xFF);
                place += (known >> 8 & 0xFF) as usize - 1;
                if place > 63 {
                    valid = false;
                    break;
                }
                known as i32 >> 16
            } else {
                let Some(symbol) = bits.code(&kind.ac) else {
                    // Behind the end there are only such bits, so a block ends here.
                    bits.skip(1);
                    valid = false;
                    break;
                };
                let (run, size) = ((symbol >> 4) as usize, (symbol & 15) as u32);
                if size == 0 {
                    if run == 15 {
                        place += 16;
                        continue;
                    }
                    valid &= run == 0;
                    break;
                }
                place += run;
                if place > 63 || size > 10 {
                    valid = false;
                    bits.skip(size);
                    break;
                }
                bits.value(size)
            };
            let wave = &waves[place];
            if let Some(line) = lines.get_mut(wave.line as usize) {
                let value = value as f32;
                for x in 0..W {
                    line[x] += value * wave.along[x];
                }
                used = used.max(wave.line as usize + 1);
                flat = false;
            }
            place += 1;
        }
        if flat {
            let value = lines[0][0] * kind.down[0][0];
            out.fill(value.round_ties_even() as i32 as i16);
            return valid;
        }
        for (y, row) in out.as_chunks_mut::<W>().0.iter_mut().enumerate() {
            let mut sum = [0f32; W];
            for (line, wave) in lines[..used].iter().zip(&kind.down) {
                let by = wave[y & 15];
                for x in 0..W {
                    sum[x] += line[x] * by;
                }
            }
            // The offset rounds to whole numbers, and is far cheaper than a call.
            for x in 0..W {
                row[x] = ((sum[x] + 32768.5) as i32 - 32768) as i16;
            }
        }
        valid
    }

    /// Decodes groups until one starts at or behind a bit, or `stop` says so.
    fn run(&self, piece: &mut Piece, from: (u32, Dc), end: u32, stop: &mut dyn FnMut(u32) -> bool) {
        #[cfg(target_arch = "x86_64")]
        if has_wide() {
            // SAFETY: the processor has what the function needs.
            return unsafe { self.run_wide(piece, from, end, stop) };
        }
        self.run_with(piece, from, end, stop);
    }

    /// The same, made by the compiler for processors that work on eight numbers at once.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma,bmi2")]
    fn run_wide(
        &self,
        piece: &mut Piece,
        from: (u32, Dc),
        end: u32,
        stop: &mut dyn FnMut(u32) -> bool,
    ) {
        self.run_with(piece, from, end, stop);
    }

    #[inline(always)]
    fn run_with(
        &self,
        piece: &mut Piece,
        (bit, mut dc): (u32, Dc),
        end: u32,
        stop: &mut dyn FnMut(u32) -> bool,
    ) {
        let mut bits = Bits::new(&self.scan.bytes, bit);
        loop {
            let at = bits.position();
            piece.end = (at, dc);
            if at >= end || stop(at) {
                return;
            }
            piece.starts.push((at, dc));
            let from = piece.pixels.len();
            piece.pixels.resize(from + self.group, 0);
            let mut out = &mut piece.pixels[from..];
            for kind in &self.blocks {
                let (block, rest) = out.split_at_mut(kind.width * kind.height);
                out = rest;
                if !self.block(&mut bits, kind, &mut dc, block) {
                    piece.last_error = Some(piece.starts.len() - 1);
                }
            }
        }
    }
}

/// All processors since about 2015 have these.
#[cfg(target_arch = "x86_64")]
fn has_wide() -> bool {
    std::arch::is_x86_feature_detected!("avx2")
        && std::arch::is_x86_feature_detected!("fma")
        && std::arch::is_x86_feature_detected!("bmi2")
}

/// Decodes a JPEG into RGBA, `divisor` times smaller in each direction: 1, 2, 4 or 8.
pub fn decode(file: &[u8], divisor: u32, split: Split) -> Result<(u32, u32, Vec<u8>), Error> {
    let header = Header::parse(file)?;
    let scan = Scan::new(&header, file)?;
    let (most_h, most_v) = header.max_sampling();
    let size = 8 / divisor as usize;
    let mut blocks = Vec::new();
    for (component, c) in header.components.iter().enumerate() {
        let (h, v) = (c.h as u32, c.v as u32);
        let even = |most: u32, own: u32| most == own || most == 2 * own;
        if !even(most_h, h) || !even(most_v, v) {
            return Err(Error::Unsupported("sampling"));
        }
        let quant = header.quant[c.quant as usize].ok_or(Error::Malformed("missing table"))?;
        let (width, height) = (size * (most_h / h) as usize, size * (most_v / v) as usize);
        for _ in 0..h * v {
            let missing = Error::Malformed("missing table");
            let dc = header.dc[c.dc as usize].as_ref().ok_or(missing)?;
            let ac = header.ac[c.ac as usize].as_ref().ok_or(missing)?;
            let across = basis(width);
            let waves = (0..64).map(|place| {
                let at = ZIGZAG[place] as usize;
                let (u, v) = (at % 8, at / 8);
                let by = quant[place] as f32 * POINT;
                Wave {
                    line: if u < width && v < height { v as u8 } else { 8 },
                    along: across[u].map(|value| value * by),
                }
            });
            blocks.push(Kind {
                component,
                dc: Table::new(dc),
                ac: Table::new(ac),
                values: values_too(ac),
                waves: waves.collect(),
                width,
                height,
                down: basis(height),
            });
        }
    }
    let group = blocks.iter().map(|kind| kind.width * kind.height).sum();
    let decoder = Decoder {
        scan: &scan,
        blocks,
        group,
    };
    let pieces = decode_pieces(&decoder, &header, split)?;
    Ok(put_together(&decoder, &header, &pieces, size, split))
}

/// Steps 1 and 2.
fn decode_pieces(decoder: &Decoder, header: &Header, split: Split) -> Result<Vec<Piece>, Error> {
    let scan = decoder.scan;
    let (mcus_x, mcus_y) = header.mcus();
    let groups = (mcus_x * mcus_y) as usize;
    if scan.segments.len() > 1 {
        return decode_segments(decoder, groups, split);
    }
    let segment = &scan.segments[0];
    let length = segment.end_bit - segment.start_bit;
    let count = (length / 8 / PIECE).clamp(1, MOST_PIECES) as usize;
    let border = |i: usize| segment.start_bit + (length as u64 * i as u64 / count as u64) as u32;
    let slots: Vec<Mutex<Piece>> = (0..count).map(|_| Mutex::default()).collect();
    let lock = |i: usize| slots[i].lock().unwrap_or_else(PoisonError::into_inner);
    // The last bits only fill up a byte.
    let last = segment.end_bit.saturating_sub(7);
    let reserve = groups * 5 / 4 / count + 16;
    split(count, &|i| {
        let mut piece = lock(i);
        piece.pixels.reserve(reserve * decoder.group);
        let mut known = 0;
        decoder.run(
            &mut piece,
            (border(i), [0; 3]),
            border(i + 1).min(last),
            &mut |_| {
                known += 1;
                known > groups + 1
            },
        );
    });

    // Where each went on from, so that no two pieces wait for each other.
    let starts: Vec<Vec<u32>> = (0..count)
        .map(|i| lock(i).starts.iter().map(|start| start.0).collect())
        .collect();
    let meets: Vec<Mutex<Option<usize>>> = (0..count).map(|_| Mutex::new(Some(0))).collect();
    split(count - 1, &|i| {
        let mut piece = lock(i);
        let next = &starts[i + 1];
        let mut found = None;
        let from = piece.end;
        decoder.run(&mut piece, from, border(i + 2).min(last), &mut |at| {
            found = next.binary_search(&at).ok();
            found.is_some()
        });
        *meets[i + 1].lock().unwrap_or_else(PoisonError::into_inner) = found;
    });
    let mut pieces = Vec::with_capacity(count);
    for (slot, meets) in slots.into_iter().zip(meets) {
        let mut piece = slot.into_inner().unwrap_or_else(PoisonError::into_inner);
        let meets = meets.into_inner().unwrap_or_else(PoisonError::into_inner);
        piece.first = meets.ok_or(Error::Malformed("pieces do not meet"))?;
        if piece.last_error.is_some_and(|error| error >= piece.first) {
            return Err(Error::Malformed("bad code in image data"));
        }
        pieces.push(piece);
    }
    let found: usize = pieces
        .iter()
        .map(|piece| piece.starts.len() - piece.first)
        .sum();
    if found != groups {
        return Err(Error::Malformed("wrong amount of image data"));
    }
    Ok(pieces)
}

/// The same with marks in the data, where brightness starts anew. Nothing is guessed.
fn decode_segments(decoder: &Decoder, groups: usize, split: Split) -> Result<Vec<Piece>, Error> {
    let segments = &decoder.scan.segments;
    let count = segments.len().min(MOST_PIECES as usize);
    let per_group = decoder.blocks.len() as u32;
    let slots: Vec<Mutex<(Piece, bool)>> = (0..count).map(|_| Mutex::default()).collect();
    split(count, &|i| {
        let mut slot = slots[i].lock().unwrap_or_else(PoisonError::into_inner);
        let (piece, valid) = &mut *slot;
        let of = |i: usize| segments.len() * i / count;
        let mine: &[Segment] = &segments[of(i)..of(i + 1)];
        let wanted: usize = mine.iter().map(|s| (s.blocks / per_group) as usize).sum();
        piece.pixels.reserve(wanted * decoder.group);
        *valid = true;
        for segment in mine {
            let before = piece.starts.len();
            let wanted = (segment.blocks / per_group) as usize;
            let mut left = wanted;
            decoder.run(
                piece,
                (segment.start_bit, [0; 3]),
                segment.end_bit,
                &mut |_| {
                    let done = left == 0;
                    left = left.saturating_sub(1);
                    done
                },
            );
            *valid &= piece.starts.len() - before == wanted && piece.end.0 <= segment.end_bit;
        }
    });
    let mut pieces = Vec::with_capacity(count);
    for slot in slots {
        let (piece, valid) = slot.into_inner().unwrap_or_else(PoisonError::into_inner);
        if !valid || piece.last_error.is_some() {
            return Err(Error::Malformed("bad code in image data"));
        }
        pieces.push(piece);
    }
    let found: usize = pieces.iter().map(|piece| piece.starts.len()).sum();
    (found == groups)
        .then_some(pieces)
        .ok_or(Error::Malformed("wrong amount of image data"))
}

/// Step 3.
fn put_together(
    decoder: &Decoder,
    header: &Header,
    pieces: &[Piece],
    size: usize,
    split: Split,
) -> (u32, u32, Vec<u8>) {
    // What each piece took for black, against what the one before it says.
    let mut shifts: Vec<[i16; 3]> = Vec::with_capacity(pieces.len());
    let mut firsts = Vec::with_capacity(pieces.len());
    let mut count = 0;
    let mut before: Option<Dc> = None;
    let mut own = [0; 3];
    for piece in pieces {
        firsts.push(count);
        count += piece.starts.len() - piece.first;
        let guessed = piece
            .starts
            .get(piece.first)
            .map_or(piece.end.1, |start| start.1);
        // With marks, all are right as they are.
        let right = before
            .filter(|_| decoder.scan.segments.len() == 1)
            .unwrap_or(guessed);
        let mut shift = [0; 3];
        for (c, component) in header.components.iter().enumerate() {
            own[c] = right[c].wrapping_sub(guessed[c]);
            let quant = header.quant[component.quant as usize].map_or(1, |table| table[0] as i32);
            // A frequency of zero is an eighth of its value.
            shift[c] = own[c].wrapping_mul(quant).wrapping_mul(POINT as i32 / 8) as i16;
        }
        shifts.push(shift);
        before = Some(std::array::from_fn(|c| piece.end.1[c].wrapping_add(own[c])));
    }

    let (_, most_v) = header.max_sampling();
    let divisor = 8 / size as u32;
    let (width, height) = (
        header.width.div_ceil(divisor),
        header.height.div_ceil(divisor),
    );
    let down = size * most_v as usize;
    let row_bytes = width as usize * 4;
    let mut out = vec![255u8; row_bytes * height as usize];
    let strips: Vec<Mutex<&mut [u8]>> = out.chunks_mut(row_bytes * down).map(Mutex::new).collect();
    let work = Rows {
        decoder,
        header,
        pieces,
        shifts: &shifts,
        firsts: &firsts,
        size,
        width: width as usize,
    };
    split(strips.len(), &|row| {
        let mut strip = strips[row].lock().unwrap_or_else(PoisonError::into_inner);
        #[cfg(target_arch = "x86_64")]
        if has_wide() {
            // SAFETY: the processor has what the function needs.
            return unsafe { work.make_wide(row, &mut strip) };
        }
        work.make(row, &mut strip);
    });
    drop(strips);
    (width, height, out)
}

/// What is needed to put rows of groups together.
struct Rows<'a> {
    decoder: &'a Decoder<'a>,
    header: &'a Header,
    pieces: &'a [Piece],
    shifts: &'a [[i16; 3]],
    /// The number of the first group of each piece.
    firsts: &'a [usize],
    size: usize,
    /// Of the picture, in pixels.
    width: usize,
}

impl Rows<'_> {
    /// See `Decoder::run_wide`.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma,bmi2")]
    fn make_wide(&self, row: usize, strip: &mut [u8]) {
        self.make(row, strip);
    }

    #[inline(always)]
    fn make(&self, row: usize, strip: &mut [u8]) {
        let Self {
            decoder,
            header,
            pieces,
            shifts,
            firsts,
            size,
            width,
        } = *self;
        let (most_h, most_v) = header.max_sampling();
        let (mcus_x, _) = header.mcus();
        let (across, down) = (size * most_h as usize, size * most_v as usize);
        let row_bytes = width * 4;
        let first = row * mcus_x as usize;
        let mut piece = firsts.partition_point(|&start| start <= first) - 1;
        let planes = header.components.len();
        let mut group = vec![[0i16; 16 * 4]; planes * down];
        for column in 0..mcus_x as usize {
            let index = first + column;
            while piece + 1 < pieces.len() && firsts[piece + 1] <= index {
                piece += 1;
            }
            let at = (index - firsts[piece] + pieces[piece].first) * decoder.group;
            let mut pixels = &pieces[piece].pixels[at..at + decoder.group];
            // The blocks of a component side by side.
            let mut placed = [0usize; 3];
            for kind in &decoder.blocks {
                let c = kind.component;
                let h = header.components[c].h as usize;
                let (x, y) = (placed[c] % h * kind.width, placed[c] / h * kind.height);
                placed[c] += 1;
                let (block, rest) = pixels.split_at(kind.width * kind.height);
                pixels = rest;
                let shift = shifts[piece][c];
                let lines = &mut group[c * down + y..];
                match kind.width {
                    16 => place::<16>(block, lines, x, shift),
                    8 => place::<8>(block, lines, x, shift),
                    4 => place::<4>(block, lines, x, shift),
                    2 => place::<2>(block, lines, x, shift),
                    _ => place::<1>(block, lines, x, shift),
                }
            }
            let left = column * across;
            let wide = across.min(width.saturating_sub(left));
            for (y, line) in strip.chunks_exact_mut(row_bytes).enumerate() {
                let to = &mut line[left * 4..(left + wide) * 4];
                let bright = &group[y];
                if planes == 1 {
                    for (pixel, value) in to.as_chunks_mut::<4>().0.iter_mut().zip(bright) {
                        let value = ((*value as i32 + (128 << 4) + 8) >> 4).clamp(0, 255) as u8;
                        *pixel = [value, value, value, 255];
                    }
                } else {
                    colors(to, bright, &group[down + y], &group[2 * down + y]);
                }
            }
        }
    }
}

#[inline(always)]
fn place<const W: usize>(block: &[i16], lines: &mut [[i16; 64]], x: usize, shift: i16) {
    for (from, to) in block.as_chunks::<W>().0.iter().zip(lines) {
        if let Some(to) = to[x..].first_chunk_mut::<W>() {
            for i in 0..W {
                to[i] = from[i].wrapping_add(shift);
            }
        }
    }
}

/// One line of a group.
#[inline(always)]
fn colors(to: &mut [u8], bright: &[i16], blue: &[i16], red: &[i16]) {
    // 14 bits behind the point.
    const RED: i32 = 22970;
    const GREEN_BLUE: i32 = 5638;
    const GREEN_RED: i32 = 11700;
    const BLUE: i32 = 29032;
    let pixels = to.as_chunks_mut::<4>().0.iter_mut();
    for (((pixel, &y), &cb), &cr) in pixels.zip(bright).zip(blue).zip(red) {
        let y = ((y as i32 + (128 << 4)) << 14) + (1 << 17);
        let (cb, cr) = (cb as i32, cr as i32);
        let part = |value: i32| (value >> 18).clamp(0, 255) as u8;
        *pixel = [
            part(y.wrapping_add(RED * cr)),
            part(y.wrapping_sub(GREEN_BLUE * cb + GREEN_RED * cr)),
            part(y.wrapping_add(BLUE * cb)),
            255,
        ];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image;
    use memories_testkit::photo::{jpeg, JpegSpec, Sampling};

    fn threads(count: usize, run: &(dyn Fn(usize) + Sync)) {
        std::thread::scope(|scope| {
            for i in 0..count {
                scope.spawn(move || run(i));
            }
        });
    }

    #[test]
    fn makes_the_same_pixels_as_the_other_decoder() {
        for sampling in [
            Sampling::S444,
            Sampling::S422,
            Sampling::S420,
            Sampling::Gray,
        ] {
            let file = jpeg(&JpegSpec {
                width: 1501,
                height: 1003,
                quality: 90,
                sampling,
                ..Default::default()
            });
            for divisor in [1, 2, 4, 8] {
                let (width, height, new) = decode(&file, divisor, &threads).unwrap();
                let old = image::decode_rgba(&file, 1501 / divisor).unwrap();
                assert_eq!((width, height), (old.width, old.height), "{sampling:?}");
                let off = new.iter().zip(&old.pixels);
                let off: u64 = off.map(|(a, b)| a.abs_diff(*b) as u64).sum();
                let off = off as f64 / new.len() as f64;
                assert!(off < 4.0, "{sampling:?} 1/{divisor}: {off}");
            }
        }
    }

    #[test]
    fn marks_in_the_data_are_used() {
        for interval in [1, 7, 60] {
            let file = jpeg(&JpegSpec {
                width: 700,
                height: 500,
                restart_interval: interval,
                ..Default::default()
            });
            let (_, _, new) = decode(&file, 2, &threads).unwrap();
            let old = image::decode_rgba(&file, 350).unwrap();
            let off = new.iter().zip(&old.pixels);
            let off: u64 = off.map(|(a, b)| a.abs_diff(*b) as u64).sum();
            assert!(off < 4 * new.len() as u64, "{interval}: {off}");
        }
    }

    #[test]
    fn damaged_files_are_errors_and_nothing_worse() {
        let file = jpeg(&JpegSpec {
            width: 900,
            height: 600,
            ..Default::default()
        });
        assert!(decode(&file[..file.len() / 2], 2, &threads).is_err());
        let mut seed = 1u64;
        for _ in 0..60 {
            let mut bad = file.clone();
            for _ in 0..3 {
                seed = seed.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(1);
                let at = (seed >> 33) as usize % bad.len();
                bad[at] = (seed >> 20) as u8;
            }
            // Any answer is fine, as long as there is one.
            let _ = decode(&bad, 2, &threads);
        }
    }
}
