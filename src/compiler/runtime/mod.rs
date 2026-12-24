//! What compiled code needs while it runs.

pub(crate) mod adapters;
pub(crate) mod call_linking;
pub(crate) mod deoptimization;
pub(crate) mod dispatch;
pub(crate) mod exceptions;
pub(crate) mod fmod;
pub(crate) mod frames;
pub(crate) mod macro_assembler;
pub(crate) mod simd_sort;
pub(crate) mod vm_calls;

use super::ci::Ci;
use super::code::cache::CodeCache;
use super::Bailout;
use vm_calls::VmCall;

/// What a compiler has to know about the VM.
pub(crate) struct Environment {
    pub(crate) vm: Ci,
    /// Allocate in the TLAB without a call (HotSpot's UseFastNewInstance and
    /// others). Off for -XX:+ScavengeCompiledALot, so that every allocation can collect.
    pub(crate) fast_allocation: bool,
    stubs: [usize; VmCall::ALL.len()],
}

impl Environment {
    pub(crate) fn new(cache: &CodeCache, vm: Ci, fast_allocation: bool) -> Result<Self, Bailout> {
        let mut stubs = [0; VmCall::ALL.len()];
        for call in VmCall::ALL { stubs[call as usize] = cache.add(&vm_calls::gen_stub(call))? as usize; }
        Ok(Environment { vm, fast_allocation, stubs })
    }
    /// The address of the stub for a call.
    pub(crate) fn stub(&self, call: VmCall) -> usize { self.stubs[call as usize] }
}
