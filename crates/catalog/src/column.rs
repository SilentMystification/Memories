//! A long list that is cheap to copy, because copies share all blocks that did not change.

use std::ops::{Index, IndexMut};
use std::sync::Arc;

const BITS: u32 = 16;
/// Values in each block but the last. Changing one value copies one block.
const BLOCK: usize = 1 << BITS;

/// Like a `Vec`, for values of all photos.
#[derive(Clone)]
pub struct Column<T> {
    /// None is empty.
    blocks: Vec<Arc<Vec<T>>>,
}

impl<T: Copy> Column<T> {
    pub fn len(&self) -> usize {
        let last = self.blocks.last();
        last.map_or(0, |last| (self.blocks.len() - 1) * BLOCK + last.len())
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<&T> {
        self.blocks.get(index >> BITS)?.get(index & (BLOCK - 1))
    }

    pub fn last(&self) -> Option<&T> {
        self.blocks.last()?.last()
    }

    pub fn iter(&self) -> Iter<'_, T> {
        Iter {
            block: Default::default(),
            rest: self.blocks.iter(),
            left: self.len(),
        }
    }

    pub fn to_vec(&self) -> Vec<T> {
        let mut out = Vec::with_capacity(self.len());
        self.blocks
            .iter()
            .for_each(|block| out.extend_from_slice(block));
        out
    }

    pub fn push(&mut self, value: T) {
        match self.blocks.last_mut().filter(|last| last.len() < BLOCK) {
            Some(last) => Arc::make_mut(last).push(value),
            None => self.blocks.push(Arc::new(vec![value])),
        }
    }

    /// Changes a value, if it is another one. Others share the block as long as nothing
    /// in it changes.
    pub fn set(&mut self, index: usize, value: T)
    where
        T: PartialEq,
    {
        if self[index] != value {
            self[index] = value;
        }
    }

    pub fn retain(&mut self, mut keep: impl FnMut(usize) -> bool) {
        let kept = self.iter().copied().enumerate();
        *self = kept.filter(|(i, _)| keep(*i)).map(|(_, v)| v).collect();
    }
}

impl<T: Copy + Ord> Column<T> {
    /// Like that of a slice. The column has to be sorted.
    pub fn binary_search(&self, value: &T) -> Result<usize, usize> {
        let after = self.blocks.partition_point(|block| block[0] <= *value);
        let Some(at) = after.checked_sub(1) else {
            return Err(0);
        };
        let start = at << BITS;
        let found = self.blocks[at].binary_search(value);
        found.map(|i| start + i).map_err(|i| start + i)
    }
}

impl<T> Default for Column<T> {
    fn default() -> Self {
        Self { blocks: Vec::new() }
    }
}

impl<T: Copy> Index<usize> for Column<T> {
    type Output = T;
    #[inline]
    fn index(&self, index: usize) -> &T {
        &self.blocks[index >> BITS][index & (BLOCK - 1)]
    }
}

impl<T: Copy> IndexMut<usize> for Column<T> {
    fn index_mut(&mut self, index: usize) -> &mut T {
        &mut Arc::make_mut(&mut self.blocks[index >> BITS])[index & (BLOCK - 1)]
    }
}

impl<T: Copy> From<Vec<T>> for Column<T> {
    fn from(values: Vec<T>) -> Self {
        values.into_iter().collect()
    }
}

impl<T: Copy> FromIterator<T> for Column<T> {
    fn from_iter<I: IntoIterator<Item = T>>(values: I) -> Self {
        let mut values = values.into_iter();
        let mut out = Self::default();
        loop {
            let mut block: Vec<T> = Vec::new();
            block.extend(values.by_ref().take(BLOCK));
            if block.is_empty() {
                return out;
            }
            block.shrink_to_fit();
            out.blocks.push(Arc::new(block));
        }
    }
}

impl<T: Copy + PartialEq> PartialEq for Column<T> {
    fn eq(&self, other: &Self) -> bool {
        let same = |(a, b): (&Arc<Vec<T>>, &Arc<Vec<T>>)| Arc::ptr_eq(a, b) || a == b;
        self.blocks.len() == other.blocks.len() && self.blocks.iter().zip(&other.blocks).all(same)
    }
}

impl<T: Copy + Eq> Eq for Column<T> {}

impl<T: Copy + PartialEq> PartialEq<Vec<T>> for Column<T> {
    fn eq(&self, other: &Vec<T>) -> bool {
        self.iter().eq(other)
    }
}

impl<T: Copy + PartialEq, const N: usize> PartialEq<[T; N]> for Column<T> {
    fn eq(&self, other: &[T; N]) -> bool {
        self.iter().eq(other)
    }
}

impl<T: Copy + std::fmt::Debug> std::fmt::Debug for Column<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

/// All values in their order.
#[derive(Clone)]
pub struct Iter<'a, T> {
    block: std::slice::Iter<'a, T>,
    rest: std::slice::Iter<'a, Arc<Vec<T>>>,
    left: usize,
}

impl<'a, T> Iterator for Iter<'a, T> {
    type Item = &'a T;

    #[inline]
    fn next(&mut self) -> Option<&'a T> {
        loop {
            if let Some(value) = self.block.next() {
                self.left -= 1;
                return Some(value);
            }
            self.block = self.rest.next()?.iter();
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

impl<T> ExactSizeIterator for Iter<'_, T> {}

impl<'a, T: Copy> IntoIterator for &'a Column<T> {
    type Item = &'a T;
    type IntoIter = Iter<'a, T>;
    fn into_iter(self) -> Iter<'a, T> {
        self.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_like_a_vec() {
        for count in [0, 1, BLOCK - 1, BLOCK, BLOCK + 1, 3 * BLOCK + 5] {
            let list: Vec<u64> = (0..count as u64).map(|i| i * 2).collect();
            let column: Column<u64> = list.iter().copied().collect();
            let mut pushed = Column::default();
            list.iter().for_each(|v| pushed.push(*v));
            assert!(pushed == column && column.to_vec() == list);
            assert_eq!((column.len(), column.is_empty()), (count, count == 0));
            assert!(column.iter().eq(&list) && column.iter().len() == count);
            assert_eq!((column.last(), column.get(count)), (list.last(), None));
            for value in [0, 1, 7, count as u64, 2 * count as u64, u64::MAX] {
                assert_eq!(column.binary_search(&value), list.binary_search(&value));
            }
            let (mut some, mut left) = (column.clone(), list.clone());
            some.retain(|i| i % 3 == 0);
            left.retain(|v| v % 6 == 0);
            assert_eq!(some.to_vec(), left);
        }
    }

    #[test]
    fn copies_share_what_did_not_change() {
        let old: Column<u32> = (0..3 * BLOCK as u32).collect();
        let mut new = old.clone();
        new.set(BLOCK + 3, 9);
        new.set(5, 5);
        new.push(1);
        let shared = |i: usize| Arc::ptr_eq(&old.blocks[i], &new.blocks[i]);
        assert_eq!([0, 1, 2].map(shared), [true, false, true]);
        assert_eq!((old[BLOCK + 3], new[BLOCK + 3]), (BLOCK as u32 + 3, 9));
        assert_ne!(old, new);
    }
}
