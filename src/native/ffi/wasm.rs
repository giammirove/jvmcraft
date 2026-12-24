//! In WebAssembly a call must name the types of the function. JavaScript finds them out
//! (`jvmcraft_call` in web/library.js).

use color_eyre::eyre::Result;
use std::ffi::c_void;

unsafe extern "C" {
    /// Calls `function` with `count` arguments: `types` has their descriptors' first characters, and
    /// at last that of the result. References have 64 bits.
    fn jvmcraft_call(function: *const c_void, types: *const u8, args: *const u64, count: usize, result: *mut u64);
}

/// Calls the function of a native method. The types are the first characters of descriptors,
/// and a small result has only its own bits.
///
/// SAFETY: `function` has that signature.
pub(crate) unsafe fn call_jni(function: *const c_void, arg_types: &[u8], args: &[u64], return_type: u8) -> Result<u64> {
    let mut types = arg_types.to_vec();
    types.push(return_type);
    let mut result = 0u64;
    unsafe { jvmcraft_call(function, types.as_ptr(), args.as_ptr(), args.len(), &mut result); }
    Ok(result)
}
