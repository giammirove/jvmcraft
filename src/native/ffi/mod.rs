//! Calls of the native methods of JNI.

#[cfg_attr(target_family = "wasm", path = "wasm.rs")]
#[cfg_attr(not(target_family = "wasm"), path = "libffi.rs")]
mod imp;

pub(crate) use imp::call_jni;
