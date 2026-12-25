//! Sets of small integers.

use std::ops::{Deref, DerefMut, Index, IndexMut};

/// The members of a set, wherever they are.
#[derive(Debug, PartialEq, Eq)]
#[repr(transparent)]
pub(crate) struct Bits([u64]);

impl Bits {
    // SAFETY of both: it is a slice, with another name.
    fn of(words: &[u64]) -> &Self { unsafe { &*(words as *const [u64] as *const Bits) } }
    fn of_mut(words: &mut [u64]) -> &mut Self { unsafe { &mut *(words as *mut [u64] as *mut Bits) } }

    /// A set of its own with the same members.
    pub(crate) fn to_set(&self) -> BitSet { BitSet(self.0.to_vec()) }
    pub(crate) fn insert(&mut self, i: usize) { self.0[i / 64] |= 1 << (i % 64); }
    pub(crate) fn remove(&mut self, i: usize) { self.0[i / 64] &= !(1 << (i % 64)); }
    pub(crate) fn contains(&self, i: usize) -> bool { self.0[i / 64] >> (i % 64) & 1 != 0 }
    pub(crate) fn is_empty(&self) -> bool { self.0.iter().all(|&w| w == 0) }
    pub(crate) fn clear(&mut self) { self.0.fill(0); }
    /// The members of `other` instead of its own.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) fn assign(&mut self, other: &Bits) { self.0.copy_from_slice(&other.0); }
    /// Whether that added anything.
    pub(crate) fn union(&mut self, other: &Bits) -> bool {
        let mut added = 0;
        for (a, &b) in self.0.iter_mut().zip(&other.0) {
            added |= b & !*a;
            *a |= b;
        }
        added != 0
    }
    /// Whether that removed anything.
    pub(crate) fn intersect(&mut self, other: &Bits) -> bool {
        let mut removed = 0;
        for (a, &b) in self.0.iter_mut().zip(&other.0) {
            removed |= *a & !b;
            *a &= b;
        }
        removed != 0
    }
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) fn subtract(&mut self, other: &Bits) {
        for (a, &b) in self.0.iter_mut().zip(&other.0) { *a &= !b; }
    }
    pub(crate) fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().enumerate().flat_map(|(i, &w)| {
            std::iter::successors(Some(w), |&w| Some(w & w.wrapping_sub(1))).take_while(|&w| w != 0).map(move |w| i * 64 + w.trailing_zeros() as usize)
        })
    }
}

/// One set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BitSet(Vec<u64>);

impl BitSet {
    pub(crate) fn new(size: usize) -> Self { BitSet(vec![0; size.div_ceil(64)]) }
}
impl Deref for BitSet {
    type Target = Bits;
    fn deref(&self) -> &Bits { Bits::of(&self.0) }
}
impl DerefMut for BitSet {
    fn deref_mut(&mut self) -> &mut Bits { Bits::of_mut(&mut self.0) }
}

/// Many sets of the same size, in one piece of memory.
pub(crate) struct BitSets { words: Vec<u64>, /** Words of each. */ width: usize }

impl BitSets {
    pub(crate) fn new(count: usize, size: usize) -> Self {
        let width = size.div_ceil(64);
        BitSets { words: vec![0; count * width], width }
    }
}
impl Index<usize> for BitSets {
    type Output = Bits;
    fn index(&self, i: usize) -> &Bits { Bits::of(&self.words[i * self.width..(i + 1) * self.width]) }
}
impl IndexMut<usize> for BitSets {
    fn index_mut(&mut self, i: usize) -> &mut Bits { Bits::of_mut(&mut self.words[i * self.width..(i + 1) * self.width]) }
}
