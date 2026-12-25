//! What both compilers need to make WebAssembly. What a frame looks like is in `runtime::stubs`.

pub(crate) mod blocks;
pub(crate) mod liveness;
pub(crate) mod macro_assembler;
