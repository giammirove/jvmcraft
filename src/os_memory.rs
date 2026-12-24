//! Ranges of addresses that get memory as they are used (HotSpot's os::reserve_memory and
//! os::commit_memory). WebAssembly has no pages to protect: there a range is new memory of the
//! module, which the browser only backs when it is touched.

/// What may be done with a range from the start.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Access { None, ReadWrite }

#[cfg(not(target_family = "wasm"))]
mod os {
    use super::Access;

    const FLAGS: i32 = libc::MAP_ANON | libc::MAP_PRIVATE | libc::MAP_NORESERVE;

    fn protection(access: Access) -> i32 { if access == Access::None { libc::PROT_NONE } else { libc::PROT_READ | libc::PROT_WRITE } }

    /// Zeros. `at` is a hint (0: anywhere), so nothing that is there is replaced.
    pub(crate) fn reserve(at: usize, len: usize, access: Access) -> Option<usize> {
        // SAFETY: a new mapping.
        let p = unsafe { libc::mmap(at as *mut libc::c_void, len, protection(access), FLAGS, -1, 0) };
        (p != libc::MAP_FAILED).then_some(p as usize)
    }

    /// SAFETY: a range from `reserve`, which nobody uses any more.
    pub(crate) unsafe fn release(at: usize, len: usize) { unsafe { libc::munmap(at as *mut libc::c_void, len); } }

    /// SAFETY: in a range from `reserve`.
    pub(crate) unsafe fn commit(at: usize, len: usize) -> bool {
        unsafe { libc::mprotect(at as *mut libc::c_void, len, protection(Access::ReadWrite)) == 0 }
    }

    /// Gives the memory back; the addresses stay reserved.
    ///
    /// SAFETY: in a range from `reserve`, and nobody uses its contents any more.
    pub(crate) unsafe fn uncommit(at: usize, len: usize) -> bool {
        unsafe { libc::mmap(at as *mut libc::c_void, len, libc::PROT_NONE, FLAGS | libc::MAP_FIXED, -1, 0) != libc::MAP_FAILED }
    }
}

#[cfg(target_family = "wasm")]
mod os {
    use super::Access;
    use std::sync::Mutex;

    const PAGE: usize = 4096;

    /// Ranges that were released, by length: a module can't give memory back.
    static FREE: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

    pub(crate) fn reserve(_at: usize, len: usize, _access: Access) -> Option<usize> {
        let mut free = FREE.lock().unwrap();
        if let Some(i) = free.iter().position(|&(_, l)| l == len) {
            let (at, _) = free.swap_remove(i);
            // SAFETY: nobody else has it.
            unsafe { std::ptr::write_bytes(at as *mut u8, 0, len); }
            return Some(at);
        }
        // SAFETY: new memory, which is zero.
        let p = unsafe { libc::sbrk((len + PAGE) as libc::intptr_t) } as usize;
        (p != usize::MAX).then(|| p.next_multiple_of(PAGE))
    }

    /// SAFETY: a range from `reserve`, which nobody uses any more.
    pub(crate) unsafe fn release(at: usize, len: usize) { FREE.lock().unwrap().push((at, len)); }

    /// SAFETY: in a range from `reserve`.
    pub(crate) unsafe fn commit(_at: usize, _len: usize) -> bool { true }

    /// SAFETY: in a range from `reserve`, and nobody uses its contents any more.
    pub(crate) unsafe fn uncommit(at: usize, len: usize) -> bool {
        unsafe { std::ptr::write_bytes(at as *mut u8, 0, len); }
        true
    }
}

pub(crate) use os::*;
