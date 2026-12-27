//! Our own decoder for Dolby Digital (AC-3), the sound of AVCHD cameras, because many copies of
//! Windows 11 have none. It follows the standard ATSC A/52, and gives two channels: more are
//! mixed down, and the one for low sounds only is left out, as the standard says.

mod allocate;
mod bits;
mod tables;
mod transform;

use allocate::{allocate, Ask, Delta, Shape};
use bits::Bits;
use tables::*;

/// Samples of each channel in one frame.
pub const SAMPLES: usize = 6 * 256;
/// No frame is longer, in bytes.
pub const LONGEST: usize = 3840;
/// Of full range, the one for coupling and the one for low sounds.
const CHANNELS: usize = 7;
const COUPLING: usize = 5;
const LOW: usize = 6;

/// How a frame begins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Head {
    /// Samples in a second.
    pub rate: u32,
    /// In bytes, all of it.
    pub size: usize,
}

/// `None` if no frame begins here.
pub fn head(data: &[u8]) -> Option<Head> {
    let &[0x0B, 0x77, _, _, code, version, ..] = data else {
        return None;
    };
    let (rate, size) = (usize::from(code >> 6), usize::from(code & 0x3F));
    // Higher versions are other formats.
    if version >> 3 > 8 {
        return None;
    }
    let words = usize::from(*WORDS.get(size / 2)?.get(rate)?);
    // At 44.1 kHz frames of odd codes are one word longer.
    let words = words + usize::from(rate == 1) * (size % 2);
    Some(Head {
        rate: [48_000, 44_100, 32_000][rate],
        size: 2 * words,
    })
}

/// The checksum at the end of a frame fits.
fn whole(frame: &[u8]) -> bool {
    let sum = frame[2..].iter().fold(0u16, |sum, byte| {
        (0..8).fold(sum ^ u16::from(*byte) << 8, |sum, _| {
            sum << 1 ^ if sum >> 15 == 1 { 0x8005 } else { 0 }
        })
    });
    sum == 0
}

/// What a frame says about itself before its blocks.
struct About {
    /// Which channels there are, `acmod`.
    mode: u32,
    /// Full range, without the low one.
    count: usize,
    low: bool,
    /// How loud the middle and the back ones are in two channels.
    middle: f32,
    back: f32,
}

fn about(bits: &mut Bits) -> About {
    // The sync word, a checksum, the codes of rate and size, version and kind.
    bits.skip(16 + 16 + 8 + 5 + 3);
    let mode = bits.get(3);
    let mut middle = std::f32::consts::FRAC_1_SQRT_2;
    let mut back = middle;
    if mode & 1 == 1 && mode != 1 {
        middle = [0.707, 0.595, 0.5, 0.595][bits.get(2) as usize];
    }
    if mode & 4 != 0 {
        back = [0.707, 0.5, 0.0, 0.5][bits.get(2) as usize];
    }
    if mode == 2 {
        bits.skip(2);
    }
    let low = bits.flag();
    // Twice if both channels are programs of their own.
    for _ in 0..if mode == 0 { 2 } else { 1 } {
        bits.skip(5);
        for length in [8, 8, 7] {
            if bits.flag() {
                bits.skip(length);
            }
        }
    }
    bits.skip(2);
    for _ in 0..2 {
        if bits.flag() {
            bits.skip(14);
        }
    }
    if bits.flag() {
        let more = bits.get(6) as usize;
        bits.skip(8 * (more + 1));
    }
    About {
        mode,
        count: [2, 1, 2, 3, 3, 4, 4, 5][mode as usize],
        low,
        middle,
        back,
    }
}

#[derive(Clone)]
struct Channel {
    exponents: [u8; 256],
    allocated: [u8; 256],
    start: usize,
    end: usize,
    fine_offset: i32,
    fast_gain: i32,
    deltas: Vec<Delta>,
    /// Exponents have come in this frame.
    set: bool,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            exponents: [0; 256],
            allocated: [0; 256],
            start: 0,
            end: 0,
            fine_offset: 0,
            fast_gain: 0,
            deltas: Vec::new(),
            set: false,
        }
    }
}

/// What the blocks of one frame hand on to the next one.
#[derive(Default)]
struct Kept {
    channels: [Channel; CHANNELS],
    shape: Shape,
    offset: i32,
    leak: [i32; 2],
    coupled: bool,
    in_coupling: [bool; 5],
    phases: bool,
    /// Of the parts of 12 values: it belongs to the band of the one before.
    joined: [bool; 18],
    parts: usize,
    coordinates: [[f32; 18]; 5],
    turned: [bool; 18],
    mirrored: [bool; 4],
    mirrors: usize,
    gain: [f32; 2],
}

/// Mantissas that come three or two in one code.
#[derive(Default)]
struct Groups {
    three: Vec<f32>,
    five: Vec<f32>,
    eleven: Vec<f32>,
}

/// One of `levels` levels around zero.
fn level(code: u32, levels: u32) -> Option<f32> {
    let around = 2.0 * code as f32 - (levels - 1) as f32;
    (code < levels).then_some(around / levels as f32)
}

impl Groups {
    fn next(&mut self, bits: &mut Bits, kind: u8) -> Option<f32> {
        let (list, width, levels, count) = match kind {
            1 => (&mut self.three, 5, 3, 3),
            2 => (&mut self.five, 7, 5, 3),
            4 => (&mut self.eleven, 7, 11, 2),
            3 => return level(bits.get(3), 7),
            5 => return level(bits.get(4), 15),
            _ => {
                let width = [5, 6, 7, 8, 9, 10, 11, 12, 14, 16][usize::from(kind - 6)];
                // A fraction with a sign.
                let value = (bits.get(width) << (32 - width)) as i32;
                return Some(value as f32 / 2_147_483_648.0);
            }
        };
        if let Some(value) = list.pop() {
            return Some(value);
        }
        let mut code = bits.get(width);
        // The last comes out first.
        for _ in 0..count {
            list.push(level(code % levels, levels)?);
            code /= levels;
        }
        if code != 0 {
            return None;
        }
        list.pop()
    }
}

/// Exponents, given as steps from one to the next, three in a code of 7 bits.
fn exponents(
    bits: &mut Bits,
    groups: usize,
    repeat: usize,
    mut last: i32,
    out: &mut [u8],
) -> Option<()> {
    let mut out = out.iter_mut();
    for _ in 0..groups {
        let code = bits.get(7) as i32;
        for step in [code / 25, code / 5 % 5, code % 5] {
            last += step - 2;
            if code >= 125 || !(0..=24).contains(&last) {
                return None;
            }
            for _ in 0..repeat {
                if let Some(out) = out.next() {
                    *out = last as u8;
                }
            }
        }
    }
    Some(())
}

impl Kept {
    /// Reads one block. `false` or `None` if it makes no sense.
    fn block(
        &mut self,
        bits: &mut Bits,
        about: &About,
        first: bool,
        noise: &mut u32,
        values: &mut [[f32; 256]; CHANNELS],
    ) -> Option<[bool; 5]> {
        let count = about.count;
        let mut short = [false; 5];
        let mut dither = [false; 5];
        for flag in &mut short[..count] {
            *flag = bits.flag();
        }
        for flag in &mut dither[..count] {
            *flag = bits.flag();
        }
        for gain in self
            .gain
            .iter_mut()
            .take(if about.mode == 0 { 2 } else { 1 })
        {
            if bits.flag() {
                let code = bits.get(8) as i32;
                // Three bits of powers of two with a sign, then a fraction.
                let power = (code >> 5) - ((code >> 7) << 3);
                *gain = (32 + (code & 31)) as f32 / 32.0 * (power as f32).exp2();
            } else if first {
                *gain = 1.0;
            }
        }

        // Coupling: high frequencies of several channels are sent as one.
        if bits.flag() {
            self.coupled = bits.flag();
            self.in_coupling = [false; 5];
            self.phases = false;
            if self.coupled {
                for flag in &mut self.in_coupling[..count] {
                    *flag = bits.flag();
                }
                if about.mode == 2 {
                    self.phases = bits.flag();
                }
                let (begin, end) = (bits.get(4) as usize, bits.get(4) as usize + 3);
                if end <= begin {
                    return None;
                }
                self.parts = end - begin;
                self.joined = [false; 18];
                for part in 1..self.parts {
                    self.joined[part] = bits.flag();
                }
                let channel = &mut self.channels[COUPLING];
                channel.start = 37 + 12 * begin;
                channel.end = 37 + 12 * end;
                channel.set = false;
            }
        } else if first {
            return None;
        }
        if self.coupled {
            let bands = 1 + (1..self.parts).filter(|&p| !self.joined[p]).count();
            let mut new = [false; 5];
            for (channel, new) in new.iter_mut().enumerate().take(count) {
                if !self.in_coupling[channel] {
                    continue;
                }
                *new = bits.flag();
                if *new {
                    let master = bits.get(2);
                    let mut of_band = [0.0; 18];
                    for value in &mut of_band[..bands] {
                        let (power, fraction) = (bits.get(4), bits.get(4) as f32);
                        let fraction = if power == 15 {
                            fraction / 16.0
                        } else {
                            (fraction + 16.0) / 32.0
                        };
                        *value = fraction * (-((power + 3 * master) as f32)).exp2();
                    }
                    let mut band = 0;
                    for part in 0..self.parts {
                        band += usize::from(part > 0 && !self.joined[part]);
                        self.coordinates[channel][part] = of_band[band];
                    }
                }
            }
            if self.phases && (new[0] || new[1]) {
                let mut of_band = [false; 18];
                for flag in &mut of_band[..bands] {
                    *flag = bits.flag();
                }
                let mut band = 0;
                for part in 0..self.parts {
                    band += usize::from(part > 0 && !self.joined[part]);
                    self.turned[part] = of_band[band];
                }
            }
        }

        // Two channels sent as their sum and difference.
        if about.mode == 2 {
            if bits.flag() {
                let start = self.channels[COUPLING].start;
                self.mirrors = match start {
                    _ if !self.coupled || start > 61 => 4,
                    37 => 2,
                    _ => 3,
                };
                self.mirrored = [false; 4];
                for flag in &mut self.mirrored[..self.mirrors] {
                    *flag = bits.flag();
                }
            } else if first {
                return None;
            }
        }

        // Which exponents come, and in what steps.
        let mut strategy = [0; CHANNELS];
        if self.coupled {
            strategy[COUPLING] = bits.get(2);
        }
        for strategy in &mut strategy[..count] {
            *strategy = bits.get(2);
        }
        if about.low {
            strategy[LOW] = bits.get(1);
        }
        // The own values of a coupled channel end where coupling begins.
        let coupled_end = self.channels[COUPLING].start;
        for (i, channel) in self.channels[..count].iter_mut().enumerate() {
            if self.coupled && self.in_coupling[i] {
                (channel.start, channel.end) = (0, coupled_end);
            } else if strategy[i] != 0 {
                let code = bits.get(6) as usize;
                if code > 60 {
                    return None;
                }
                (channel.start, channel.end) = (0, 73 + 3 * code);
            }
        }
        if self.coupled && strategy[COUPLING] != 0 {
            let channel = &mut self.channels[COUPLING];
            let repeat = 1 << (strategy[COUPLING] - 1);
            let last = 2 * bits.get(4) as i32;
            let (start, end) = (channel.start, channel.end);
            let groups = (end - start) / (3 * repeat);
            exponents(
                bits,
                groups,
                repeat,
                last,
                &mut channel.exponents[start..end],
            )?;
            channel.set = true;
        }
        for i in 0..count {
            if strategy[i] != 0 {
                let channel = &mut self.channels[i];
                let repeat = 1usize << (strategy[i] - 1);
                channel.exponents[0] = bits.get(4) as u8;
                let groups = (channel.end + 3 * repeat - 4) / (3 * repeat);
                let last = i32::from(channel.exponents[0]);
                let end = channel.end;
                exponents(bits, groups, repeat, last, &mut channel.exponents[1..end])?;
                channel.set = true;
                bits.skip(2);
            }
        }
        if strategy[LOW] != 0 {
            let channel = &mut self.channels[LOW];
            (channel.start, channel.end) = (0, 7);
            channel.exponents[0] = bits.get(4) as u8;
            let last = i32::from(channel.exponents[0]);
            exponents(bits, 2, 1, last, &mut channel.exponents[1..7])?;
            channel.set = true;
        }

        let used = (0..CHANNELS)
            .filter(|&i| i < count || (i == COUPLING && self.coupled) || (i == LOW && about.low));
        if used.clone().any(|i| !self.channels[i].set) {
            return None;
        }

        // What the number of bits for each value follows from.
        if bits.flag() {
            self.shape.slow_decay = SLOWDEC[bits.get(2) as usize];
            self.shape.fast_decay = FASTDEC[bits.get(2) as usize];
            self.shape.slow_gain = SLOWGAIN[bits.get(2) as usize];
            self.shape.knee = DBPBTAB[bits.get(2) as usize];
            self.shape.floor = FLOORTAB[bits.get(3) as usize];
        } else if first {
            return None;
        }
        if bits.flag() {
            self.offset = bits.get(6) as i32;
            for i in [COUPLING, 0, 1, 2, 3, 4, LOW] {
                if used.clone().any(|used| used == i) {
                    self.channels[i].fine_offset = bits.get(4) as i32;
                    self.channels[i].fast_gain = FASTGAIN[bits.get(3) as usize];
                }
            }
        } else if first {
            return None;
        }
        if self.coupled && bits.flag() {
            self.leak = [0; 2].map(|_| (bits.get(3) as i32) << 8 | 768);
        }
        if bits.flag() {
            let mut how = [0; CHANNELS];
            if self.coupled {
                how[COUPLING] = bits.get(2);
            }
            for how in &mut how[..count] {
                *how = bits.get(2);
            }
            for i in [COUPLING, 0, 1, 2, 3, 4] {
                if how[i] == 1 {
                    let segments = bits.get(3) + 1;
                    self.channels[i].deltas = (0..segments)
                        .map(|_| [5, 4, 3].map(|width| bits.get(width) as u8))
                        .collect();
                } else if how[i] == 2 {
                    self.channels[i].deltas.clear();
                }
            }
        }
        if bits.flag() {
            let bytes = bits.get(9) as usize;
            bits.skip(8 * bytes);
        }

        // All offsets zero means that no value gets a bit.
        let silent = self.offset == 0 && used.clone().all(|i| self.channels[i].fine_offset == 0);
        for i in used {
            let channel = &mut self.channels[i];
            if silent {
                channel.allocated = [0; 256];
                continue;
            }
            let ask = Ask {
                exponents: &channel.exponents,
                start: channel.start,
                end: channel.end,
                fast_gain: channel.fast_gain,
                snr_offset: (((self.offset - 15) << 4) + channel.fine_offset) << 2,
                leak: self.leak,
                deltas: &channel.deltas,
            };
            allocate(&self.shape, &ask, &mut channel.allocated)?;
        }

        *values = [[0.0; 256]; CHANNELS];
        let mut groups = Groups::default();
        let mut random = || {
            // Noise where no bits are, so that it does not sound hollow.
            *noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (*noise >> 16) as i16 as f32 / 32768.0 * std::f32::consts::FRAC_1_SQRT_2
        };
        let scale = |exponent: u8| (-f32::from(exponent)).exp2();
        let mut coupling_read = false;
        for i in (0..count).chain(about.low.then_some(LOW)) {
            let channel = &self.channels[i];
            for bin in channel.start..channel.end {
                let value = match channel.allocated[bin] {
                    0 if i < count && dither[i] => random(),
                    0 => 0.0,
                    kind => groups.next(bits, kind)?,
                };
                values[i][bin] = value * scale(channel.exponents[bin]);
            }
            if i < count && self.coupled && self.in_coupling[i] && !coupling_read {
                coupling_read = true;
                let channel = &self.channels[COUPLING];
                for bin in channel.start..channel.end {
                    values[COUPLING][bin] = match channel.allocated[bin] {
                        // Dithered for each channel on its own, below.
                        0 => f32::NAN,
                        kind => groups.next(bits, kind)? * scale(channel.exponents[bin]),
                    };
                }
            }
        }
        if self.coupled {
            let coupling = &self.channels[COUPLING];
            for i in (0..count).filter(|&i| self.in_coupling[i]) {
                for bin in coupling.start..coupling.end {
                    let part = (bin - coupling.start) / 12;
                    let mut value = values[COUPLING][bin];
                    if value.is_nan() {
                        value = if dither[i] {
                            random() * scale(coupling.exponents[bin])
                        } else {
                            0.0
                        };
                    }
                    if i == 1 && self.phases && self.turned[part] {
                        value = -value;
                    }
                    values[i][bin] = value * self.coordinates[i][part] * 8.0;
                }
            }
        }
        if about.mode == 2 {
            let end_of = |i: usize| match self.coupled && self.in_coupling[i] {
                true => self.channels[COUPLING].end,
                false => self.channels[i].end,
            };
            let end = end_of(0).min(end_of(1));
            let edges = [13, 25, 37, 61, 253];
            for band in (0..self.mirrors).filter(|&band| self.mirrored[band]) {
                // With coupling, the last band ends where that begins.
                let mut high = edges[band + 1];
                if self.coupled {
                    high = high.min(self.channels[COUPLING].start);
                }
                for bin in edges[band]..high.min(end) {
                    let (sum, difference) = (values[0][bin], values[1][bin]);
                    (values[0][bin], values[1][bin]) = (sum + difference, sum - difference);
                }
            }
        }
        (!bits.over()).then_some(short)
    }
}

/// How much of each channel goes into the left and the right one.
fn mix(about: &About) -> [[f32; 2]; 5] {
    let (middle, back) = (about.middle, about.back);
    let half = back * std::f32::consts::FRAC_1_SQRT_2;
    let (left, right) = ([1.0, 0.0], [0.0, 1.0]);
    let (center, l, r) = ([middle; 2], [back, 0.0], [0.0, back]);
    let none = [0.0; 2];
    let mut mix = match about.mode {
        0 | 2 => [left, right, none, none, none],
        1 => [[1.0; 2], none, none, none, none],
        3 => [left, center, right, none, none],
        4 => [left, right, [half; 2], none, none],
        5 => [left, center, right, [half; 2], none],
        6 => [left, right, l, r, none],
        _ => [left, center, right, l, r],
    };
    // Never louder than full.
    let most = mix.iter().map(|m| m[0]).sum::<f32>().max(1.0);
    mix.iter_mut().flatten().for_each(|m| *m /= most);
    mix
}

/// Turns one frame after the other into sound.
pub struct Decoder {
    /// What the last block left of each channel for the next one.
    rest: [[f32; 256]; 5],
    noise: u32,
}

impl Default for Decoder {
    fn default() -> Self {
        Self {
            rest: [[0.0; 256]; 5],
            noise: 1,
        }
    }
}

impl Decoder {
    /// The [`SAMPLES`] pairs of left and right of a frame, added to `out`. A damaged frame gives
    /// silence from where the damage is.
    pub fn decode(&mut self, frame: &[u8], out: &mut Vec<[i16; 2]>) {
        let start = out.len();
        if let Some(head) = head(frame) {
            if let Some(frame) = frame.get(..head.size).filter(|frame| whole(frame)) {
                self.blocks(frame, usize::from(frame[4] >> 6), out);
            }
        }
        if out.len() < start + SAMPLES {
            self.rest = [[0.0; 256]; 5];
        }
        out.resize(start + SAMPLES, [0; 2]);
    }

    fn blocks(&mut self, frame: &[u8], rate: usize, out: &mut Vec<[i16; 2]>) -> Option<()> {
        let mut bits = Bits::new(frame);
        let about = about(&mut bits);
        let mix = mix(&about);
        let mut kept = Kept {
            shape: Shape {
                rate,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut values = [[0.0; 256]; CHANNELS];
        for block in 0..6 {
            let short = kept.block(&mut bits, &about, block == 0, &mut self.noise, &mut values)?;
            let mut both = [[0.0f32; 2]; 256];
            for i in 0..about.count {
                // Each of two programs has its own loudness.
                let gain = kept.gain[usize::from(about.mode == 0 && i == 1)];
                values[i].iter_mut().for_each(|value| *value *= gain);
                let mut samples = [0.0; 256];
                transform::transform(&values[i], short[i], &mut self.rest[i], &mut samples);
                for (both, sample) in both.iter_mut().zip(samples) {
                    both[0] += mix[i][0] * sample;
                    both[1] += mix[i][1] * sample;
                }
            }
            out.extend(both.map(|pair| pair.map(|s| (s * 32768.0).round() as i16)));
        }
        Some(())
    }
}
