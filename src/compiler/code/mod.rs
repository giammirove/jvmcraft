//! Compiled code and what the VM knows about it (HotSpot's share/code).

#[cfg_attr(target_family = "wasm", path = "cache_wasm.rs")]
pub(crate) mod cache;
pub(crate) mod debug_info;
mod exception_cache;
#[cfg(target_arch = "x86_64")]
pub(crate) mod signals;
pub(crate) mod nmethod;

/// The bytes from address 0 on that nothing is ever mapped at, so that an access of null faults
/// (MacroAssembler::needs_explicit_null_check).
pub(crate) const NULL_PAGE: usize = 4096;
