//! The garbage collector: HotSpot Serial's generational heap
//! (`generations`), its young collection (`scavenge`) and a full collection
//! that compacts the whole live heap in the old generation (`compact`). Both
//! leave the referents of References to `references`.

pub mod forward;
pub mod compact;
pub mod generations;
pub mod scavenge;
pub mod references;
