//! Sorting with vectors: the library of the JDK that HotSpot takes for it, too
//! (StubRoutines::_array_sort and _array_partition of stubGenerator_x86_64.cpp).

use crate::runtime::arguments::java_home;
use crate::runtime::types::ElemType;
use std::arch::is_x86_feature_detected;
use std::arch::x86_64::__cpuid;
use std::ffi::{CStr, CString};
use std::sync::OnceLock;

struct Functions { sort: usize, partition: usize }

/// Matcher::supports_simd_sort
fn is_supported(elem: ElemType) -> bool {
    match elem {
        ElemType::Int | ElemType::Float => is_x86_feature_detected!("avx2"),
        ElemType::Long | ElemType::Double => is_x86_feature_detected!("avx512dq"),
        _ => false,
    }
}
fn functions() -> Option<&'static Functions> {
    static FUNCTIONS: OnceLock<Option<Functions>> = OnceLock::new();
    FUNCTIONS.get_or_init(|| {
        // SAFETY: every x86-64 CPU has it.
        let vendor = unsafe { __cpuid(0) };
        // VM_Version::is_intel: "GenuineIntel"
        if (vendor.ebx, vendor.edx, vendor.ecx) != (0x756e_6547, 0x4965_6e69, 0x6c65_746e) { return None; }
        let path = CString::new(format!("{}/lib/libsimdsort.so", java_home())).ok()?;
        // SAFETY: a library of the JDK. It stays.
        let library = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_LAZY) };
        if library.is_null() { return None; }
        // SAFETY: the library is loaded.
        let find = |name: &CStr| Some(unsafe { libc::dlsym(library, name.as_ptr()) } as usize).filter(|&f| f != 0);
        Some(if is_x86_feature_detected!("avx512dq") { Functions { sort: find(c"avx512_sort")?, partition: find(c"avx512_partition")? } }
            else { Functions { sort: find(c"avx2_sort")?, partition: find(c"avx2_partition")? } })
    }).as_ref()
}

/// Of an address, a BasicType, and the first index and that behind the last one. If there is one for
/// such elements.
pub(crate) fn array_sort(elem: ElemType) -> Option<usize> { functions().filter(|_| is_supported(elem)).map(|f| f.sort) }
/// The same, and then the address of two ints for the result, and the indices of the pivots.
pub(crate) fn array_partition(elem: ElemType) -> Option<usize> { functions().filter(|_| is_supported(elem)).map(|f| f.partition) }
