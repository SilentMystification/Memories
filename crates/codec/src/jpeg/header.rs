use super::{Error, HuffTable};

/// Larger images go to the CPU decoder.
const MAX_PIXELS: u64 = 256 << 20;

#[derive(Clone, Copy, Debug)]
pub struct Component {
    id: u8,
    /// Blocks per MCU, horizontally and vertically.
    pub h: u8,
    pub v: u8,
    pub quant: u8,
    pub dc: u8,
    pub ac: u8,
}

/// Everything before the compressed data of a single-scan baseline JPEG.
#[derive(Clone, Debug)]
pub struct Header {
    pub width: u32,
    pub height: u32,
    pub components: Vec<Component>,
    /// Quantization tables in zigzag order.
    pub quant: [Option<[u16; 64]>; 4],
    pub dc: [Option<HuffTable>; 4],
    pub ac: [Option<HuffTable>; 4],
    /// MCUs between restart markers. Zero means none.
    pub restart_interval: u32,
    /// Offset of the compressed data in the file.
    pub scan_start: usize,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        if n > self.0.len() {
            return Err(Error::Malformed("truncated header"));
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, Error> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
}

impl Header {
    pub fn parse(file: &[u8]) -> Result<Self, Error> {
        let mut r = Reader(file);
        if r.take(2)? != [0xFF, 0xD8] {
            return Err(Error::Malformed("not a JPEG"));
        }
        let mut header = Self {
            width: 0,
            height: 0,
            components: Vec::new(),
            quant: [None; 4],
            dc: [const { None }; 4],
            ac: [const { None }; 4],
            restart_interval: 0,
            scan_start: 0,
        };
        let mut adobe_rgb = false;
        loop {
            if r.u8()? != 0xFF {
                return Err(Error::Malformed("expected a marker"));
            }
            let mut marker = r.u8()?;
            while marker == 0xFF {
                marker = r.u8()?;
            }
            if marker == 0xD9 {
                return Err(Error::Malformed("no image data"));
            }
            let length = r.u16()? as usize;
            let body = r.take(
                length
                    .checked_sub(2)
                    .ok_or(Error::Malformed("segment length"))?,
            )?;
            let mut body = Reader(body);
            match marker {
                0xC0 => header.frame(&mut body)?,
                0xC4 => header.huffman(&mut body)?,
                0xC1..=0xCF => return Err(Error::Unsupported("not baseline")),
                0xDB => header.quantization(&mut body)?,
                0xDD => header.restart_interval = body.u16()?.into(),
                0xEE => {
                    adobe_rgb =
                        body.0.len() >= 12 && body.0.starts_with(b"Adobe") && body.0[11] == 0;
                }
                0xDA => {
                    header.scan(&mut body)?;
                    // Without an Adobe marker, some encoders name components R, G, B.
                    let rgb = adobe_rgb || header.components.iter().map(|c| c.id).eq(*b"RGB");
                    if rgb && header.components.len() == 3 {
                        return Err(Error::Unsupported("RGB color"));
                    }
                    header.scan_start = file.len() - r.0.len();
                    return Ok(header);
                }
                _ => {}
            }
        }
    }

    fn frame(&mut self, r: &mut Reader) -> Result<(), Error> {
        if !self.components.is_empty() {
            return Err(Error::Malformed("two frames"));
        }
        if r.u8()? != 8 {
            return Err(Error::Unsupported("not 8-bit"));
        }
        self.height = r.u16()?.into();
        self.width = r.u16()?.into();
        if self.width == 0 || self.height == 0 {
            return Err(Error::Unsupported("size not in header"));
        }
        if self.width as u64 * self.height as u64 > MAX_PIXELS {
            return Err(Error::Unsupported("too large"));
        }
        let count = r.u8()?;
        if count != 1 && count != 3 {
            return Err(Error::Unsupported("component count"));
        }
        for _ in 0..count {
            let (id, sampling, quant) = (r.u8()?, r.u8()?, r.u8()?);
            let (mut h, mut v) = (sampling >> 4, sampling & 15);
            if !(1..=4).contains(&h) || !(1..=4).contains(&v) || quant > 3 {
                return Err(Error::Malformed("component"));
            }
            if count == 1 {
                // A lone component is stored one block at a time.
                (h, v) = (1, 1);
            }
            self.components.push(Component {
                id,
                h,
                v,
                quant,
                dc: 0,
                ac: 0,
            });
        }
        if self.blocks_per_mcu() > 10 {
            return Err(Error::Malformed("too many blocks per MCU"));
        }
        Ok(())
    }

    fn huffman(&mut self, r: &mut Reader) -> Result<(), Error> {
        while !r.0.is_empty() {
            let kind = r.u8()?;
            let counts: &[u8; 16] = r.take(16)?.try_into().unwrap();
            let values = r.take(counts.iter().map(|&c| c as usize).sum())?;
            let table = HuffTable::new(counts, values)?;
            let slot = (kind & 15) as usize;
            match (kind >> 4, slot) {
                (0, 0..=3) => self.dc[slot] = Some(table),
                (1, 0..=3) => self.ac[slot] = Some(table),
                _ => return Err(Error::Malformed("Huffman table slot")),
            }
        }
        Ok(())
    }

    fn quantization(&mut self, r: &mut Reader) -> Result<(), Error> {
        while !r.0.is_empty() {
            let kind = r.u8()?;
            if kind & 15 > 3 || kind >> 4 > 1 {
                return Err(Error::Malformed("quantization table slot"));
            }
            let mut table = [0; 64];
            for value in &mut table {
                *value = if kind >> 4 == 0 {
                    r.u8()?.into()
                } else {
                    r.u16()?
                };
            }
            self.quant[(kind & 15) as usize] = Some(table);
        }
        Ok(())
    }

    fn scan(&mut self, r: &mut Reader) -> Result<(), Error> {
        if self.components.is_empty() {
            return Err(Error::Malformed("scan before frame"));
        }
        if r.u8()? as usize != self.components.len() {
            return Err(Error::Unsupported("multiple scans"));
        }
        for c in &mut self.components {
            if r.u8()? != c.id {
                return Err(Error::Unsupported("component order"));
            }
            let tables = r.u8()?;
            (c.dc, c.ac) = (tables >> 4, tables & 15);
            let present = c.dc < 4
                && c.ac < 4
                && self.dc[c.dc as usize].is_some()
                && self.ac[c.ac as usize].is_some()
                && self.quant[c.quant as usize].is_some();
            if !present {
                return Err(Error::Malformed("missing table"));
            }
        }
        if r.take(3)? != [0, 63, 0] {
            return Err(Error::Malformed("scan parameters"));
        }
        Ok(())
    }

    pub fn blocks_per_mcu(&self) -> u32 {
        self.components
            .iter()
            .map(|c| c.h as u32 * c.v as u32)
            .sum()
    }

    /// Largest number of blocks per MCU of any component, in each direction.
    pub fn max_sampling(&self) -> (u32, u32) {
        let h = self.components.iter().map(|c| c.h).max().unwrap_or(1);
        let v = self.components.iter().map(|c| c.v).max().unwrap_or(1);
        (h.into(), v.into())
    }

    /// Image size in MCUs.
    pub fn mcus(&self) -> (u32, u32) {
        let (h, v) = self.max_sampling();
        (self.width.div_ceil(8 * h), self.height.div_ceil(8 * v))
    }
}
