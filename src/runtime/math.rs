//! The functions of java.lang.Math that HotSpot has intrinsics for (SharedRuntime::dsin
//! and so on), for the interpreter and for compiled code, which must agree.

pub(crate) extern "C" fn sin(x: f64) -> f64 { x.sin() }
pub(crate) extern "C" fn cos(x: f64) -> f64 { x.cos() }
pub(crate) extern "C" fn tan(x: f64) -> f64 { x.tan() }
pub(crate) extern "C" fn exp(x: f64) -> f64 { x.exp() }
pub(crate) extern "C" fn log(x: f64) -> f64 { x.ln() }
pub(crate) extern "C" fn log10(x: f64) -> f64 { x.log10() }
#[cfg(jit)]
pub(crate) extern "C" fn fma(x: f64, y: f64, z: f64) -> f64 { x.mul_add(y, z) }
#[cfg(jit)]
pub(crate) extern "C" fn fmaf(x: f32, y: f32, z: f32) -> f32 { x.mul_add(y, z) }
/// Unlike in C, 1 to the power of NaN, and 1 or -1 to an infinite power, are NaN.
pub(crate) extern "C" fn pow(x: f64, y: f64) -> f64 {
    if y.is_nan() || (x.abs() == 1.0 && y.is_infinite()) { f64::NAN } else { x.powf(y) }
}
