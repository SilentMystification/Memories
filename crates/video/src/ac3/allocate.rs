//! How many bits each value of a block has, section 7.2 of the standard. All of it is in whole
//! numbers, and has to be exactly as written there.

use super::tables::*;

/// What is the same for all channels of a block.
#[derive(Clone, Copy, Default)]
pub(super) struct Shape {
    pub rate: usize,
    pub slow_decay: i32,
    pub fast_decay: i32,
    pub slow_gain: i32,
    pub knee: i32,
    pub floor: i32,
}

/// A change of the mask that the encoder asks for: bands left out, bands changed, by how much.
pub(super) type Delta = [u8; 3];

/// Of one channel.
pub(super) struct Ask<'a> {
    pub exponents: &'a [u8; 256],
    pub start: usize,
    pub end: usize,
    pub fast_gain: i32,
    pub snr_offset: i32,
    /// Only used for the coupling channel.
    pub leak: [i32; 2],
    pub deltas: &'a [Delta],
}

fn log_add(a: i32, b: i32) -> i32 {
    let address = ((a - b).unsigned_abs() >> 1).min(255) as usize;
    a.max(b) + i32::from(LATAB[address])
}

fn low_comp(a: i32, now: i32, next: i32, band: usize) -> i32 {
    match band {
        0..7 if now + 256 == next => 384,
        7..20 if now + 256 == next => 320,
        0..20 if now > next => (a - 64).max(0),
        0..20 => a,
        _ => (a - 128).max(0),
    }
}

/// `None` if `ask` makes no sense.
// Bands are numbers of the standard, used for several tables.
#[allow(clippy::needless_range_loop)]
pub(super) fn allocate(shape: &Shape, ask: &Ask, out: &mut [u8; 256]) -> Option<()> {
    let &Ask { start, end, .. } = ask;
    if start >= end || end > 253 {
        return None;
    }
    let mut psd = [0i32; 256];
    for bin in start..end {
        psd[bin] = 3072 - (i32::from(ask.exponents[bin]) << 7);
    }
    let first = usize::from(MASKTAB[start]);
    let last = usize::from(MASKTAB[end - 1]) + 1;
    let ends = |band: usize| (usize::from(BNDTAB[band]) + usize::from(BNDSZ[band])).min(end);
    let mut sum = [0i32; 50];
    let mut bin = start;
    for band in first..last {
        sum[band] = psd[bin];
        bin += 1;
        while bin < ends(band) {
            sum[band] = log_add(sum[band], psd[bin]);
            bin += 1;
        }
    }

    let mut excite = [0i32; 50];
    let [mut fast, mut slow] = ask.leak;
    let mut begin = first;
    let mut low = 0;
    if first == 0 {
        // The band above the last of a LFE channel is not looked at.
        let lfe_end = |band: usize| last == 7 && band == 6;
        for band in 0..2 {
            low = low_comp(low, sum[band], sum[band + 1], band);
            excite[band] = sum[band] - ask.fast_gain - low;
        }
        begin = 7;
        for band in 2..7.min(last) {
            if !lfe_end(band) {
                low = low_comp(low, sum[band], sum[band + 1], band);
            }
            fast = sum[band] - ask.fast_gain;
            slow = sum[band] - shape.slow_gain;
            excite[band] = fast - low;
            if !lfe_end(band) && sum[band] <= sum[band + 1] {
                begin = band + 1;
                break;
            }
        }
        for band in begin..last.min(22) {
            if !lfe_end(band) {
                low = low_comp(low, sum[band], sum[band + 1], band);
            }
            fast = (fast - shape.fast_decay).max(sum[band] - ask.fast_gain);
            slow = (slow - shape.slow_decay).max(sum[band] - shape.slow_gain);
            excite[band] = (fast - low).max(slow);
        }
        begin = 22;
    }
    for band in begin..last {
        fast = (fast - shape.fast_decay).max(sum[band] - ask.fast_gain);
        slow = (slow - shape.slow_decay).max(sum[band] - shape.slow_gain);
        excite[band] = fast.max(slow);
    }

    let mut mask = [0i32; 50];
    for band in first..last {
        if sum[band] < shape.knee {
            excite[band] += (shape.knee - sum[band]) >> 2;
        }
        mask[band] = excite[band].max(i32::from(HTH[shape.rate][band]));
    }
    let mut band = 0;
    for &[offset, length, change] in ask.deltas {
        band += usize::from(offset);
        let change = i32::from(change);
        let by = if change >= 4 { change - 3 } else { change - 4 } << 7;
        for _ in 0..length {
            *mask.get_mut(band)? += by;
            band += 1;
        }
    }

    let mut bin = start;
    for band in first..last {
        let level = ((mask[band] - ask.snr_offset - shape.floor).max(0) & 0x1FE0) + shape.floor;
        while bin < ends(band) {
            out[bin] = BAPTAB[((psd[bin] - level) >> 5).clamp(0, 63) as usize];
            bin += 1;
        }
    }
    Some(())
}
