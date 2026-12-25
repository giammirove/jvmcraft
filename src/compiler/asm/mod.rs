//! Assemblers, by processor.

pub(crate) mod operations;
#[cfg(target_family = "wasm")]
pub(crate) mod wasm;
#[cfg(target_arch = "x86_64")]
pub(crate) mod x86_64;
