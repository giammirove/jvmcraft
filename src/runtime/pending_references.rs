//! The References that a collection has found something to do for
//! (Universe::_reference_pending_list): whoever takes them, usually the ReferenceHandler,
//! waits here until there are some.

use parking_lot::{Condvar, Mutex};

pub(crate) struct PendingReferences {
    /// The VmGlobal slot of the first one. The others follow through `Reference.discovered`.
    slot: u32,
    /// Whether there is one, for those that wait without access to the heap (HotSpot has
    /// Heap_lock for this).
    is_pending: Mutex<bool>,
    changed: Condvar,
}

impl PendingReferences {
    pub(crate) fn new(slot: u32) -> Self { PendingReferences { slot, is_pending: Mutex::new(false), changed: Condvar::new() } }
    pub(crate) fn slot(&self) -> u32 { self.slot }

    pub(crate) fn set_pending(&self, is_pending: bool) {
        *self.is_pending.lock() = is_pending;
        if is_pending { self.changed.notify_all(); }
    }

    /// JVM_WaitForReferencePendingList. It also ends once the VM goes away.
    pub(crate) fn wait(&self, is_shutdown: impl Fn() -> bool) {
        let mut is_pending = self.is_pending.lock();
        while !*is_pending && !is_shutdown() { self.changed.wait(&mut is_pending); }
    }

    /// `is_shutdown` holds now.
    pub(crate) fn wake_all(&self) {
        let _is_pending = self.is_pending.lock();
        self.changed.notify_all();
    }
}
