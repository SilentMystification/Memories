/// Reads bits from the top of each byte down. Past the end all bits are zero.
pub(super) struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// Up to 24 bits.
    pub fn get(&mut self, count: usize) -> u32 {
        let mut out = 0;
        for _ in 0..count {
            let byte = self.data.get(self.at / 8).copied().unwrap_or(0);
            out = out << 1 | u32::from(byte >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        out
    }

    pub fn flag(&mut self) -> bool {
        self.get(1) == 1
    }

    pub fn skip(&mut self, count: usize) {
        self.at += count;
    }

    /// More was read than there is.
    pub fn over(&self) -> bool {
        self.at > self.data.len() * 8
    }
}
