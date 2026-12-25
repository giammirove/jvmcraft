//! What `simd_sort` is for x86-64: the two parts of DualPivotQuicksort that take the time, without
//! branches that depend on the elements, as no CPU can predict them.

use crate::runtime::types::ElemType;
use std::cmp::Ordering;

/// DualPivotQuicksort has moved NaN and -0.0 out of the way before.
trait Element: Copy + PartialOrd { fn order(&self, other: &Self) -> Ordering; }
impl Element for i32 { fn order(&self, other: &Self) -> Ordering { self.cmp(other) } }
impl Element for i64 { fn order(&self, other: &Self) -> Ordering { self.cmp(other) } }
impl Element for f32 { fn order(&self, other: &Self) -> Ordering { self.total_cmp(other) } }
impl Element for f64 { fn order(&self, other: &Self) -> Ordering { self.total_cmp(other) } }

/// Of the address of the elements, the first index and that behind the last one.
pub(crate) fn array_sort(elem: ElemType) -> Option<usize> {
    Some(match elem {
        ElemType::Int => sort::<i32> as usize,
        ElemType::Long => sort::<i64> as usize,
        ElemType::Float => sort::<f32> as usize,
        ElemType::Double => sort::<f64> as usize,
        _ => return None,
    })
}
/// The same, and then the address of two ints for the result, and the indices of the pivots.
pub(crate) fn array_partition(elem: ElemType) -> Option<usize> {
    Some(match elem {
        ElemType::Int => partition::<i32> as usize,
        ElemType::Long => partition::<i64> as usize,
        ElemType::Float => partition::<f32> as usize,
        ElemType::Double => partition::<f64> as usize,
        _ => return None,
    })
}

/// # Safety
/// The range is in the array.
unsafe fn elements<'a, T>(array: *mut T, low: i32, high: i32) -> &'a mut [T] {
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts_mut(array.add(low as usize), (high - low) as usize) }
}

extern "C" fn sort<T: Element>(array: *mut T, low: i32, high: i32) {
    // SAFETY: DualPivotQuicksort gives a range of the array.
    unsafe { elements(array, low, high) }.sort_unstable_by(T::order);
}

/// partitionDualPivot, or with the same pivot twice partitionSinglePivot.
extern "C" fn partition<T: Element>(array: *mut T, low: i32, high: i32, result: *mut [i32; 2], pivot1: i32, pivot2: i32) {
    // SAFETY: DualPivotQuicksort gives a range of the array.
    let all = unsafe { elements(array, low, high) };
    let (index1, index2, last) = ((pivot1 - low) as usize, (pivot2 - low) as usize, all.len() - 1);
    let (pivot1, pivot2) = (all[index1], all[index2]);
    let (lower, upper);
    if index1 == index2 {
        lower = move_to_front(all, |x| x < pivot1);
        upper = lower + move_to_front(&mut all[lower..], |x| x <= pivot1);
    } else {
        // The pivots wait at both ends.
        all.swap(index1, 0);
        all.swap(index2, last);
        lower = move_to_front(&mut all[1..last], |x| x < pivot1);
        upper = 1 + lower + move_to_front(&mut all[1 + lower..last], |x| x <= pivot2);
        all.swap(0, lower);
        all.swap(last, upper);
    }
    // SAFETY: the array of two ints that was made for it.
    unsafe { *result = [low + lower as i32, low + upper as i32]; }
}

/// Lomuto's partition without branches. Gives how many elements are in front.
fn move_to_front<T: Copy>(all: &mut [T], is_in_front: impl Fn(T) -> bool) -> usize {
    let mut count = 0;
    for i in 0..all.len() {
        // SAFETY: `count` is never more than `i`.
        unsafe {
            let x = *all.get_unchecked(i);
            *all.get_unchecked_mut(i) = *all.get_unchecked(count);
            *all.get_unchecked_mut(count) = x;
            count += is_in_front(x) as usize;
        }
    }
    count
}
