//! Tests that need the internals of the VM. Those that only run Java code are in tests/.

mod float;
mod gc_concurrency;
mod general;
mod init;
mod integer;
mod ints_like_addresses;
mod invoke_stack;
mod jcstress;
mod jfr_klass_config;
mod minecraft;
mod packed_arrays;
mod perf_nativecall;
mod perf_throwcatch;
mod reference;
mod references;
mod slot;
