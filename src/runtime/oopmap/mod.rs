//! GenerateOopMap — precise interpreter oop maps (1:1 with HotSpot
//! `src/hotspot/share/oops/generateOopMap.cpp` + `interpreter/oopMapCache.cpp`).
//!
//! Computes, for each bytecode index that can be a safepoint, the EXACT set of
//! local-variable and operand-stack slots that hold object references. This is
//! the prerequisite for a moving (copying) GC. Built
//! in stages — this module currently provides the foundational `CellTypeState`
//! lattice (Stage 1, step 1).

// Under construction (Stage 1 of COPYING_GC_PLAN): the abstract interpreter that
// consumes CellTypeState lands in later steps, so its building blocks read as
// dead code until then. Scoped allow, removed once the interpreter is wired.
#![allow(dead_code, unused_imports)]

pub mod basicblock;
pub mod bytecodes;
pub mod cache;
pub mod cell;
pub mod cp_adapter;
pub mod interp;
pub mod verify;

pub use cell::CellTypeState;
