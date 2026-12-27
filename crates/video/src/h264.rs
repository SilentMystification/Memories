//! The little that is needed of H.264: how large the pictures are, and what AVCHD cameras
//! write beside them.

/// Reads single bits, the highest of a byte first.
pub struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    pub fn flag(&mut self) -> Option<bool> {
        Some(self.bit()? == 1)
    }

    pub fn skip(&mut self, count: usize) -> Option<()> {
        self.at = self.at.checked_add(count)?;
        (self.at <= self.data.len() * 8).then_some(())
    }

    pub fn bit(&mut self) -> Option<u32> {
        let byte = self.data.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit.into())
    }

    pub fn bits(&mut self, count: u32) -> Option<u32> {
        (0..count).try_fold(0, |n, _| Some(n << 1 | self.bit()?))
    }

    /// Exponential Golomb code.
    pub fn number(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some(((1u64 << zeros) - 1) as u32 + self.bits(zeros)?)
    }

    /// One that is not larger than this in a file that is not damaged.
    pub fn small(&mut self, most: u32) -> Option<u32> {
        self.number().filter(|number| *number <= most)
    }

    pub fn signed(&mut self) -> Option<i32> {
        let number = self.number()? as i64;
        let half = (number + 1) / 2;
        i32::try_from(if number % 2 == 0 { -half } else { half }).ok()
    }
}

/// The parts of a stream, each without the bytes that only keep it apart from the next.
pub fn units(stream: &[u8]) -> impl Iterator<Item = Vec<u8>> + '_ {
    let mut starts = (0..stream.len().saturating_sub(3))
        .filter(|&i| stream[i..i + 3] == [0, 0, 1])
        .map(|i| i + 3)
        .peekable();
    std::iter::from_fn(move || {
        let start = starts.next()?;
        let end = starts.peek().map_or(stream.len(), |next| next - 3);
        // Longer ones are pictures.
        let unit = &stream[start..end.min(start + 4096)];
        let mut out = Vec::with_capacity(unit.len());
        for &byte in unit {
            let guard = byte == 3 && out.ends_with(&[0, 0]);
            if !guard {
                out.push(byte);
            }
        }
        Some(out)
    })
}

/// Width and height from a sequence parameter set, without its first byte.
pub fn size(set: &[u8]) -> Option<[u32; 2]> {
    let mut bits = Bits::new(set);
    let profile = bits.bits(8)?;
    bits.bits(16)?;
    bits.number()?;
    let mut chroma = 1;
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile) {
        chroma = bits.number()?;
        if chroma == 3 {
            bits.bit()?;
        }
        bits.number()?;
        bits.number()?;
        bits.bit()?;
        if bits.bit()? == 1 {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if bits.bit()? == 1 {
                    scaling(&mut bits, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    bits.number()?;
    match bits.number()? {
        0 => drop(bits.number()?),
        1 => {
            bits.bit()?;
            bits.signed()?;
            bits.signed()?;
            for _ in 0..bits.number()?.min(256) {
                bits.signed()?;
            }
        }
        _ => {}
    }
    bits.number()?;
    bits.bit()?;
    let across = bits.number()?.checked_add(1)?.checked_mul(16)?;
    let down = bits.number()?.checked_add(1)?.checked_mul(16)?;
    // Two fields, one for every other line.
    let whole = bits.bit()?;
    if whole == 0 {
        bits.bit()?;
    }
    let down = down.checked_mul(2 - whole)?;
    bits.bit()?;
    let (mut across, mut down) = (across, down);
    if bits.bit()? == 1 {
        let mut cut = || bits.number();
        let [left, right, top, bottom] = [cut()?, cut()?, cut()?, cut()?];
        let unit_x = if chroma == 1 || chroma == 2 { 2 } else { 1 };
        let unit_y = (if chroma == 1 { 2 } else { 1 }) * (2 - whole);
        across = across.checked_sub(left.checked_add(right)?.checked_mul(unit_x)?)?;
        down = down.checked_sub(top.checked_add(bottom)?.checked_mul(unit_y)?)?;
    }
    let [x, y] = pixel_shape(&mut bits).unwrap_or([1, 1]);
    let across = across as u64 * x as u64 / y as u64;
    Some([u32::try_from(across).ok()?, down])
}

/// How wide and high a pixel is shown. Not all cameras have square ones.
fn pixel_shape(bits: &mut Bits) -> Option<[u32; 2]> {
    const KNOWN: [[u32; 2]; 17] = [
        [1, 1],
        [1, 1],
        [12, 11],
        [10, 11],
        [16, 11],
        [40, 33],
        [24, 11],
        [20, 11],
        [32, 11],
        [80, 33],
        [18, 11],
        [15, 11],
        [64, 33],
        [160, 99],
        [4, 3],
        [3, 2],
        [2, 1],
    ];
    if bits.bit()? == 0 || bits.bit()? == 0 {
        return None;
    }
    match bits.bits(8)? {
        255 => Some([bits.bits(16)?, bits.bits(16)?]).filter(|[x, y]| *x > 0 && *y > 0),
        kind => KNOWN.get(kind as usize).copied(),
    }
}

fn scaling(bits: &mut Bits, count: u32) -> Option<()> {
    let (mut last, mut next) = (8i64, 8i64);
    for _ in 0..count {
        if next != 0 {
            next = (last + bits.signed()? as i64).rem_euclid(256);
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

/// What AVCHD cameras note: numbered fields of four bytes each. Without its first byte.
pub fn camera_notes(unit: &[u8]) -> Option<&[u8]> {
    let from = crate::source::find(unit, b"MDPM")? + 4;
    let count = *unit.get(from)? as usize;
    let notes = &unit[from + 1..];
    Some(&notes[..notes.len().min(count * 5)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_of_real_streams() {
        // From a camera with 1920x1080 in fields.
        let set = [
            0x64, 0x00, 0x2A, 0xAD, 0x88, 0x11, 0x21, 0x48, 0x20, 0x44, 0x48, 0x43, 0x15, 0x1E,
            0x4C, 0x2A, 0x4C, 0x9D, 0x6A, 0x52, 0x20, 0x92, 0x34, 0x9D, 0x24, 0x73, 0x32, 0x13,
            0x94, 0x84, 0x26, 0x52, 0x8E, 0xFE, 0x21, 0x7B, 0x25, 0x5D, 0x7A, 0xEB, 0x55, 0x31,
            0xA4, 0xD7, 0x5E, 0xBE, 0xBF, 0x5F, 0xD7, 0xEB, 0xEB, 0xFD, 0x7F, 0x4C, 0x07, 0x80,
            0x22, 0x7E, 0x5C, 0x04, 0x40,
        ];
        assert_eq!(size(&set), Some([1920, 1080]));
        for end in 0..set.len() {
            size(&set[..end]);
        }
        // 640x480 without the extras.
        let set = [0x42, 0xE0, 0x1E, 0x95, 0xA0, 0x28, 0x0F, 0x6C];
        assert_eq!(size(&set), Some([640, 480]));
    }

    #[test]
    fn guard_bytes_are_left_out() {
        let stream = [9, 0, 0, 1, 7, 0, 0, 3, 1, 0, 0, 1, 8];
        let units: Vec<_> = units(&stream).collect();
        assert_eq!(units, [vec![7, 0, 0, 1], vec![8]]);
    }
}
