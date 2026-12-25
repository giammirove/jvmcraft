//! What compiled code needs while it runs.

pub(crate) mod adapters;
#[cfg(target_arch = "x86_64")]
pub(crate) mod call_linking;
pub(crate) mod deoptimization;
pub(crate) mod dispatch;
pub(crate) mod exceptions;
#[cfg(target_arch = "x86_64")]
pub(crate) mod fmod;
pub(crate) mod frames;
#[cfg(target_arch = "x86_64")]
pub(crate) mod macro_assembler;
#[cfg(target_family = "wasm")]
pub(crate) mod scalar_sort;
#[cfg(target_arch = "x86_64")]
pub(crate) mod simd_sort;
#[cfg_attr(target_arch = "x86_64", path = "stubs_x86_64.rs")]
#[cfg_attr(target_family = "wasm", path = "stubs_wasm.rs")]
pub(crate) mod stubs;
pub(crate) mod vm_calls;

use super::ci::Ci;
use super::code::cache::CodeCache;
use super::Bailout;

/// What a compiler has to know about the VM.
pub(crate) struct Environment {
    pub(crate) vm: Ci,
    /// Allocate in the TLAB without a call (HotSpot's UseFastNewInstance and
    /// others). Off for -XX:+ScavengeCompiledALot, so that every allocation can collect.
    pub(crate) fast_allocation: bool,
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    stubs: stubs::Stubs,
}

impl Environment {
    pub(crate) fn new(cache: &CodeCache, vm: Ci, fast_allocation: bool) -> Result<Self, Bailout> {
        Ok(Environment { stubs: stubs::Stubs::new(cache)?, vm, fast_allocation })
    }
}
