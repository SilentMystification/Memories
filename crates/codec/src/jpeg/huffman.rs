use super::Error;

/// Canonical Huffman table without the usual 64K lookup, so that many files'
/// tables fit in one GPU buffer.
#[derive(Clone, Debug)]
pub struct HuffTable {
    /// For each length 1..=16: one past the last code, left-aligned to 16 bits.
    limit: [u32; 16],
    /// Added to a code of that length to get its index in `values`.
    offset: [i32; 16],
    values: Vec<u8>,
}

impl HuffTable {
    pub fn new(counts: &[u8; 16], values: &[u8]) -> Result<Self, Error> {
        let total: usize = counts.iter().map(|&c| c as usize).sum();
        if total > 256 || total != values.len() {
            return Err(Error::Malformed("Huffman table size"));
        }
        let mut limit = [0; 16];
        let mut offset = [0; 16];
        let (mut code, mut index) = (0u32, 0u32);
        for i in 0..16 {
            offset[i] = index as i32 - code as i32;
            code += counts[i] as u32;
            index += counts[i] as u32;
            if code > 1 << (i + 1) {
                return Err(Error::Malformed("Huffman code overflow"));
            }
            limit[i] = code << (15 - i);
            code <<= 1;
        }
        Ok(Self {
            limit,
            offset,
            values: values.to_vec(),
        })
    }

    /// Decodes the code at the top of `bits16`. Returns its length and value.
    pub fn lookup(&self, bits16: u32) -> Option<(u32, u8)> {
        let i = self.limit.iter().position(|&limit| bits16 < limit)?;
        let index = (bits16 >> (15 - i)) as i32 + self.offset[i];
        Some((i as u32 + 1, *self.values.get(index as usize)?))
    }

    /// Appends the 96-word layout that entropy.wgsl reads.
    pub(super) fn pack(&self, out: &mut Vec<u32>) {
        out.extend(self.limit);
        out.extend(self.offset.map(|offset| offset as u32));
        let mut values = [0; 256];
        values[..self.values.len()].copy_from_slice(&self.values);
        let words = values.as_chunks::<4>().0.iter();
        out.extend(words.map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_canonical_codes() {
        // Codes: 00 -> 5, 01 -> 6, 100 -> 7
        let mut counts = [0; 16];
        counts[1] = 2;
        counts[2] = 1;
        let table = HuffTable::new(&counts, &[5, 6, 7]).unwrap();
        assert_eq!(table.lookup(0b0011 << 12), Some((2, 5)));
        assert_eq!(table.lookup(0b0111 << 12), Some((2, 6)));
        assert_eq!(table.lookup(0b1001 << 12), Some((3, 7)));
        assert_eq!(table.lookup(0b1010 << 12), None);
    }

    #[test]
    fn rejects_impossible_tables() {
        let mut counts = [0; 16];
        counts[0] = 3;
        assert!(HuffTable::new(&counts, &[1, 2, 3]).is_err());
        assert!(HuffTable::new(&counts, &[1]).is_err());
    }
}
