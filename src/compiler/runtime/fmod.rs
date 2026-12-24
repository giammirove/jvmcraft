//! The remainder of floating-point numbers (stubGenerator_x86_64_fmod.cpp).

use std::arch::is_x86_feature_detected;

/// SharedRuntime::drem, by what the CPU has.
pub(crate) fn drem() -> usize { if is_x86_feature_detected!("fma") { drem_fma as usize } else { drem_library as usize } }
/// SharedRuntime::frem: the remainder of two floats is one, too.
pub(crate) fn frem() -> usize { if is_x86_feature_detected!("fma") { frem_fma as usize } else { frem_library as usize } }

extern "C" fn drem_library(x: f64, y: f64) -> f64 { x % y }
extern "C" fn frem_library(x: f32, y: f32) -> f32 { x % y }
#[target_feature(enable = "fma")]
unsafe extern "C" fn drem_fma(x: f64, y: f64) -> f64 { unsafe { fmod(x, y) } }
#[target_feature(enable = "fma")]
unsafe extern "C" fn frem_fma(x: f32, y: f32) -> f32 { unsafe { fmod(x as f64, y as f64) as f32 } }

/// The AVX2 version.
/// SAFETY: the CPU has FMA.
#[inline]
#[target_feature(enable = "fma")]
unsafe fn fmod(x: f64, y: f64) -> f64 {
    const TWO_TO_260: f64 = f64::from_bits(0x5030_0000_0000_0000);
    let (mut a, b) = (x.abs(), y.abs());
    if a < b { return x + 0f64.copysign(x); }
    // Also for NaN, infinity and 0. The result has no rounding, so any way to it gives the same.
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // >= is false for NaN
    if !(a < b * TWO_TO_260) { return x % y; }
    loop {
        let q = a / b;
        // One less in the last place if it has been rounded up.
        let is_above = (-b).mul_add(q, a).to_bits() as i64 >> 63;
        let q = f64::from_bits(q.to_bits().wrapping_add(is_above as u64)).trunc();
        a = (-b).mul_add(q, a);
        if a < b { return a.copysign(x); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remainders_are_exact() {
        if !is_x86_feature_detected!("fma") { return; }
        let same = |x: f64, y: f64| {
            // SAFETY: there is FMA.
            let (ours, known) = (unsafe { drem_fma(x, y) }, x % y);
            assert!(ours.to_bits() == known.to_bits() || ours.is_nan() && known.is_nan(), "{x:e} % {y:e} is {known:e}, not {ours:e}");
            let (x, y) = (x as f32, y as f32);
            // SAFETY: as above.
            let (ours, known) = (unsafe { frem_fma(x, y) }, x % y);
            assert!(ours.to_bits() == known.to_bits() || ours.is_nan() && known.is_nan(), "{x:e} % {y:e} is {known:e}, not {ours:e}, for floats");
        };
        let special = [0.0, 1.0, 3.0, 0.1, 285.0, 1e300, 1e-300, 5e-324, 2.2250738585072014e-308, f64::MAX, f64::INFINITY, f64::NAN, 4503599627370497.0];
        for x in special { for y in special { for (x, y) in [(x, y), (-x, y), (x, -y), (-x, -y)] { same(x, y); } } }
        // xorshift64
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || { state ^= state << 13; state ^= state >> 7; state ^= state << 17; state };
        for _ in 0..2_000_000 {
            let (x, y) = (next(), next());
            same(f64::from_bits(x), f64::from_bits(y));
            // Of similar size, and multiples.
            let near = f64::from_bits(y & 0x800f_ffff_ffff_ffff | (900 + x % 200) << 52);
            same(f64::from_bits(x & 0x800f_ffff_ffff_ffff | (1000 + y % 80) << 52), near);
            same(near * (x % 1000) as f64, near);
        }
    }
}
