//! Parallel Huffman decoding, written as the GPU will run it.
//!
//! Huffman codes have no visible boundaries, but a decoder started at a wrong
//! bit usually falls into step with the correct one after a few codes. So:
//!
//! 1. Cut the data into fixed-size subsequences and decode each from a guess.
//! 2. Pass each end state to the next subsequence and redo those whose start
//!    changed, until nothing changes. Every start is then correct.
//! 3. A prefix sum of blocks completed gives each subsequence its output slot.
//! 4. Decode once more, writing coefficients, then sum the DC differences.
//!
//! Each `for` over subsequences below is one GPU dispatch.

use super::{Error, Header, HuffTable};

/// Coefficients of one block, in zigzag order.
pub type Block = [i16; 64];

/// Compressed data with byte stuffing removed, split at restart markers.
pub struct Scan {
    pub(super) bytes: Vec<u8>,
    pub(super) segments: Vec<Segment>,
}

pub(super) struct Segment {
    pub start_bit: u32,
    pub end_bit: u32,
    pub first_block: u32,
    pub blocks: u32,
}

/// Which tables each block of an MCU uses.
struct BlockTables<'a> {
    component: usize,
    dc: &'a HuffTable,
    ac: &'a HuffTable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct State {
    bit: u32,
    /// Block index within the MCU.
    block: u8,
    /// Next coefficient within the block.
    coef: u8,
}

struct Symbol {
    next: State,
    /// Coefficient position and value, if one was coded.
    value: Option<(u8, i16)>,
    block_done: bool,
    valid: bool,
}

impl Scan {
    pub fn new(header: &Header, file: &[u8]) -> Result<Self, Error> {
        let data = file
            .get(header.scan_start..)
            .ok_or(Error::Malformed("no image data"))?;
        // Bit positions are u32 and may run a little past the end.
        if data.len() > (u32::MAX / 8) as usize - 64 {
            return Err(Error::Unsupported("too large"));
        }
        let (mcus_x, mcus_y) = header.mcus();
        let mcus = mcus_x * mcus_y;
        let per_mcu = header.blocks_per_mcu();
        let interval = match header.restart_interval {
            0 => mcus,
            n => n,
        };

        let mut bytes = Vec::with_capacity(data.len());
        let mut segments = Vec::new();
        let mut start = 0;
        let mut first_mcu = 0;
        let mut i = 0;
        loop {
            // Eight bytes at once while none of them is special.
            while let Some(some) = data[i..].first_chunk::<8>() {
                let word = u64::from_ne_bytes(*some);
                const ONES: u64 = u64::MAX / 0xFF;
                if (!word).wrapping_sub(ONES) & word & (ONES << 7) != 0 {
                    break;
                }
                bytes.extend_from_slice(some);
                i += 8;
            }
            // Running out of data counts as the end; missing blocks are caught later.
            let marker = match data.get(i..) {
                Some([0xFF, 0x00, ..]) => {
                    bytes.push(0xFF);
                    i += 2;
                    continue;
                }
                Some([0xFF, 0xFF, ..]) => {
                    i += 1;
                    continue;
                }
                Some([0xFF, marker, ..]) => *marker,
                Some([byte, ..]) => {
                    bytes.push(*byte);
                    i += 1;
                    continue;
                }
                _ => 0xD9,
            };
            let count = interval.min(mcus - first_mcu);
            segments.push(Segment {
                start_bit: start as u32 * 8,
                end_bit: bytes.len() as u32 * 8,
                first_block: first_mcu * per_mcu,
                blocks: count * per_mcu,
            });
            first_mcu += count;
            start = bytes.len();
            if first_mcu == mcus {
                break;
            }
            let expected = 0xD0 + (segments.len() - 1) as u8 % 8;
            if marker != expected {
                return Err(Error::Malformed("image data ends early"));
            }
            i += 2;
        }
        // A block takes at least two bits. Checking here stops a tiny file from
        // claiming huge dimensions and forcing a huge allocation.
        if segments
            .iter()
            .any(|s| s.blocks > (s.end_bit - s.start_bit) / 2)
        {
            return Err(Error::Malformed("too little image data"));
        }
        Ok(Self { bytes, segments })
    }

    /// Size of the compressed data.
    pub fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    pub fn block_count(&self) -> usize {
        self.segments.iter().map(|s| s.blocks as usize).sum()
    }

    /// 16 bits starting at `bit`. Past the end the stream reads as ones.
    fn peek16(&self, bit: u32) -> u32 {
        let i = (bit / 8) as usize;
        let byte = |i: usize| self.bytes.get(i).copied().unwrap_or(0xFF) as u32;
        let word = byte(i) << 16 | byte(i + 1) << 8 | byte(i + 2);
        word >> (8 - bit % 8) & 0xFFFF
    }

    fn step(&self, tables: &[BlockTables], state: State) -> Symbol {
        let table = &tables[state.block as usize];
        let is_dc = state.coef == 0;
        let huff = if is_dc { table.dc } else { table.ac };
        let decoded =
            huff.lookup(self.peek16(state.bit))
                .filter(|&(_, s)| if is_dc { s <= 11 } else { s & 15 <= 10 });
        let Some((length, symbol)) = decoded else {
            // Expected while out of step: skip a bit and carry on.
            return Symbol {
                next: State {
                    bit: state.bit + 1,
                    ..state
                },
                value: None,
                block_done: false,
                valid: false,
            };
        };
        let (run, size) = (symbol >> 4, (symbol & 15) as u32);
        let after_code = state.bit + length;
        let position = state.coef + if is_dc { 0 } else { run };
        let end_of_block = !is_dc && size == 0 && run != 15;
        let overflow = !end_of_block && position > 63;

        let value = (size > 0 && !overflow).then(|| {
            let raw = (self.peek16(after_code) >> (16 - size)) as i32;
            let negative = raw < 1 << (size - 1);
            let value = if negative { raw - (1 << size) + 1 } else { raw };
            (position, value as i16)
        });
        let block_done = end_of_block || position >= 63;
        let (block, coef) = if block_done {
            ((state.block + 1) % tables.len() as u8, 0)
        } else {
            (state.block, position + 1)
        };
        Symbol {
            next: State {
                bit: after_code + size,
                block,
                coef,
            },
            value,
            block_done,
            valid: !overflow && (!end_of_block || run == 0),
        }
    }

    /// Runs to `end_bit`. Returns the end state and the blocks completed.
    fn skim(&self, tables: &[BlockTables], mut state: State, end_bit: u32) -> (State, u32) {
        let mut blocks = 0;
        while state.bit < end_bit {
            let symbol = self.step(tables, state);
            blocks += symbol.block_done as u32;
            state = symbol.next;
        }
        (state, blocks)
    }
}

pub struct Decoded {
    pub blocks: Vec<Block>,
    /// Passes needed until every subsequence agreed. Drives GPU cost.
    pub sync_passes: u32,
    /// Most bits left over at the end of a segment.
    pub unused_bits: u32,
}

/// Decodes all coefficients using subsequences of `subsequence_bits`.
/// `u32::MAX` gives ordinary sequential decoding.
pub fn decode(header: &Header, scan: &Scan, subsequence_bits: u32) -> Result<Decoded, Error> {
    assert!(
        subsequence_bits >= 32,
        "subsequences must outlast one symbol"
    );
    let mut tables = Vec::new();
    for (component, c) in header.components.iter().enumerate() {
        for _ in 0..c.h * c.v {
            tables.push(BlockTables {
                component,
                dc: header.dc[c.dc as usize]
                    .as_ref()
                    .ok_or(Error::Malformed("missing table"))?,
                ac: header.ac[c.ac as usize]
                    .as_ref()
                    .ok_or(Error::Malformed("missing table"))?,
            });
        }
    }

    let mut blocks = vec![[0; 64]; scan.block_count()];
    let mut sync_passes = 0;
    let mut unused_bits = 0;
    for segment in &scan.segments {
        let output = &mut blocks[segment.first_block as usize..][..segment.blocks as usize];
        let (passes, unused) = decode_segment(scan, &tables, segment, subsequence_bits, output)?;
        unused_bits = unused_bits.max(unused);
        sync_passes = sync_passes.max(passes);

        let mut dc = [0i16; 4];
        for (i, block) in output.iter_mut().enumerate() {
            let sum = &mut dc[tables[i % tables.len()].component];
            *sum = sum.wrapping_add(block[0]);
            block[0] = *sum;
        }
    }
    Ok(Decoded {
        blocks,
        sync_passes,
        unused_bits,
    })
}

/// Looks for damage that decoders pass over: invalid codes, and image data that
/// holds more or less than the image. After a changed byte the codes often fall
/// into step again, but rarely with the right number of blocks.
///
/// Damage that changes neither stays unnoticed.
pub fn check(header: &Header, scan: &Scan) -> Result<(), Error> {
    let decoded = decode(header, scan, u32::MAX)?;
    // Rounding can exceed the range of 8-bit samples a little, not twice.
    let count = header.blocks_per_mcu() as usize;
    let quantizers = header.components.iter().flat_map(|c| {
        let table = header.quant[c.quant as usize].as_ref();
        let first = table.map_or(1, |table| table[0] as i32);
        std::iter::repeat_n(first, (c.h * c.v) as usize)
    });
    let quantizers: Vec<i32> = quantizers.collect();
    let brightness = |(i, block): (usize, &Block)| block[0] as i32 * quantizers[i % count];
    let mut blocks = decoded.blocks.iter().enumerate().map(brightness);
    if blocks.any(|value| value.abs() > 2 * 1024) {
        return Err(Error::Malformed("impossible brightness"));
    }
    match decoded.unused_bits {
        // Up to the next byte, and a stray byte of some encoders.
        0..16 => Ok(()),
        _ => Err(Error::Malformed("too much image data")),
    }
}

fn decode_segment(
    scan: &Scan,
    tables: &[BlockTables],
    segment: &Segment,
    subsequence_bits: u32,
    output: &mut [Block],
) -> Result<(u32, u32), Error> {
    let length = segment.end_bit - segment.start_bit;
    let count = length.div_ceil(subsequence_bits) as usize;
    let start_of = |i: usize| segment.start_bit + i as u32 * subsequence_bits;
    let end_of = |i: usize| {
        let offset = (i as u64 + 1) * subsequence_bits as u64;
        segment.start_bit + offset.min(length as u64) as u32
    };

    let mut starts: Vec<State> = (0..count)
        .map(|i| State {
            bit: start_of(i),
            block: 0,
            coef: 0,
        })
        .collect();
    let mut results: Vec<(State, u32)> = (0..count)
        .map(|i| scan.skim(tables, starts[i], end_of(i)))
        .collect();

    // At least one more subsequence becomes final each pass, so this ends.
    let mut passes = 1;
    loop {
        let previous: Vec<State> = results.iter().map(|r| r.0).collect();
        let mut changed = false;
        for i in 1..count {
            if starts[i] != previous[i - 1] {
                starts[i] = previous[i - 1];
                results[i] = scan.skim(tables, starts[i], end_of(i));
                changed = true;
            }
        }
        if !changed {
            break;
        }
        passes += 1;
    }

    let mut first_block = 0;
    let mut last_bit = segment.start_bit;
    for i in 0..count {
        let mut state = starts[i];
        let mut block = first_block;
        while state.bit < end_of(i) && block < output.len() {
            let symbol = scan.step(tables, state);
            if !symbol.valid || symbol.next.bit > segment.end_bit {
                return Err(Error::Malformed("bad code in image data"));
            }
            if let Some((position, value)) = symbol.value {
                output[block][position as usize] = value;
            }
            block += symbol.block_done as usize;
            state = symbol.next;
            last_bit = state.bit;
        }
        first_block += results[i].1 as usize;
    }
    if first_block < output.len() {
        return Err(Error::Malformed("missing blocks"));
    }
    Ok((passes, segment.end_bit.saturating_sub(last_bit)))
}
