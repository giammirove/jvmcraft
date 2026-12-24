//! Where the calls of a compiled method went on after exceptions (HotSpot's
//! ExceptionCache).

use crate::class_loader::class_file::ClassFile;
use std::sync::atomic::{AtomicPtr, Ordering};

/// A list that only grows. Reading it takes no lock.
#[derive(Default)]
pub(crate) struct ExceptionCache(AtomicPtr<Entry>);

struct Entry {
    class: *const ClassFile,
    /// The return address of the call that threw an object of the class.
    pc: usize,
    continuation: usize,
    next: *mut Entry,
}

impl ExceptionCache {
    fn find(mut entry: *const Entry, class: *const ClassFile, pc: usize) -> Option<usize> {
        // SAFETY: entries are complete before they are in the list, and stay as long as it.
        while let Some(e) = unsafe { entry.as_ref() } {
            if e.pc == pc && e.class == class { return Some(e.continuation); }
            entry = e.next;
        }
        None
    }

    /// nmethod::handler_for_exception_and_pc
    pub(crate) fn get(&self, class: *const ClassFile, pc: usize) -> Option<usize> {
        Self::find(self.0.load(Ordering::Acquire), class, pc)
    }

    /// nmethod::add_handler_for_exception_and_pc
    pub(crate) fn add(&self, class: *const ClassFile, pc: usize, continuation: usize) {
        let mut entry = Box::new(Entry { class, pc, continuation, next: std::ptr::null_mut() });
        let mut head = self.0.load(Ordering::Acquire);
        // Another thread may add the same one.
        while Self::find(head, class, pc).is_none() {
            entry.next = head;
            let new = Box::into_raw(entry);
            match self.0.compare_exchange(head, new, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return,
                // SAFETY: made above, and not in the list.
                Err(now) => (entry, head) = (unsafe { Box::from_raw(new) }, now),
            }
        }
    }
}

impl Drop for ExceptionCache {
    fn drop(&mut self) {
        let mut entry = *self.0.get_mut();
        while !entry.is_null() {
            // SAFETY: made by `add`, and nothing else uses the list any more.
            entry = unsafe { Box::from_raw(entry) }.next;
        }
    }
}
