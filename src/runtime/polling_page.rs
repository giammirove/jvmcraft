//! The page that polls of compiled code read (SafepointMechanism::default_initialize).

use crate::compiler::code::signals;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

const SIZE: usize = 4096;

/// It can't be read while a safepoint is wanted: the fault takes the thread there.
pub struct PollingPage {
    address: *mut u8,
    state: Mutex<State>,
}
struct State { is_protected: bool, stays_protected: bool }

// SAFETY: only the protection of the page changes, under the lock.
unsafe impl Send for PollingPage {}
unsafe impl Sync for PollingPage {}

impl PollingPage {
    pub(super) fn new() -> std::io::Result<Self> {
        // SAFETY: a new anonymous mapping.
        let address = unsafe { libc::mmap(std::ptr::null_mut(), SIZE, libc::PROT_READ, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) };
        if address == libc::MAP_FAILED { return Err(std::io::Error::last_os_error()); }
        let page = PollingPage { address: address.cast(), state: Mutex::new(State { is_protected: false, stays_protected: false }) };
        signals::add_polling_page(page.address)?;
        Ok(page)
    }
    pub(crate) fn address(&self) -> usize { self.address as usize }

    /// After `word` has become zero, or isn't any more. Whoever comes last sees how it is.
    #[cold]
    pub(super) fn update(&self, word: &AtomicU32) {
        let mut state = self.state.lock();
        let protect = state.stays_protected || word.load(Ordering::SeqCst) != 0;
        self.protect(&mut state, protect);
    }
    /// Each poll goes to the VM from now on (-XX:+ScavengeCompiledALot).
    pub(crate) fn stay_protected(&self) {
        let mut state = self.state.lock();
        state.stays_protected = true;
        self.protect(&mut state, true);
    }
    fn protect(&self, state: &mut State, protect: bool) {
        if std::mem::replace(&mut state.is_protected, protect) == protect { return; }
        // SAFETY: the page is ours.
        let result = unsafe { libc::mprotect(self.address.cast(), SIZE, if protect { libc::PROT_NONE } else { libc::PROT_READ }) };
        assert!(result == 0, "can't protect the polling page: {}", std::io::Error::last_os_error());
    }
}

impl Drop for PollingPage {
    fn drop(&mut self) {
        signals::remove_polling_page(self.address);
        // SAFETY: the mapping made by `new`. No thread polls any more.
        unsafe { libc::munmap(self.address.cast(), SIZE); }
    }
}
