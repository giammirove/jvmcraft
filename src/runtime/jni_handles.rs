//! JNI handles (runtime/jniHandles.cpp): what native code has in place of an address of an
//! object, which the collector may change at any time while that code runs. A handle is the
//! address of a place with the reference, which the collector knows. Its low bits say which
//! kind it is.

use std::sync::atomic::{AtomicU64, Ordering};

use super::jvm::{vm, JavaThread};
use super::oopstorage::{OopStorage, StorageId};
use crate::utils::ju4;

/// A jobject, or one of its subtypes: a handle or null.
pub(crate) type JObject = u64;

/// JNIHandles::TypeTag. That of a local handle is 0.
const TAG_MASK: u64 = 3;
const TAG_WEAK_GLOBAL: u64 = 1;
const TAG_GLOBAL: u64 = 2;

/// JNIHandleBlock::block_size_in_oops
const BLOCK_SIZE: usize = 32;

/// The local handles of a thread (its JNIHandleBlocks). A native method and PushLocalFrame
/// each start a new frame of them.
#[derive(Default)]
pub(crate) struct LocalHandles {
    /// Blocks don't move, so that handles stay as they are.
    #[allow(clippy::vec_box)]
    blocks: Vec<Box<[AtomicU64; BLOCK_SIZE]>>,
    /// How many places are in use, over all blocks.
    top: usize,
    /// Of the innermost frame.
    frame: Frame,
    /// Those of PushLocalFrame, of the innermost native method.
    outer: Vec<Frame>,
}

#[derive(Default)]
struct Frame {
    /// Its first place.
    start: usize,
    /// Deleted handles.
    free: Vec<usize>,
}

/// What a native method has to put back at its end.
pub(crate) struct SavedHandles { frame: Frame, outer: Vec<Frame> }

impl LocalHandles {
    fn place(&self, index: usize) -> &AtomicU64 { &self.blocks[index / BLOCK_SIZE][index % BLOCK_SIZE] }

    fn new_frame(&mut self) -> Frame { std::mem::replace(&mut self.frame, Frame { start: self.top, free: vec![] }) }

    pub(crate) fn enter_native(&mut self) -> SavedHandles {
        let frame = self.new_frame();
        SavedHandles { frame, outer: std::mem::take(&mut self.outer) }
    }

    /// Frees all handles since `enter_native`, also those of frames that were not popped.
    pub(crate) fn leave_native(&mut self, saved: SavedHandles) {
        self.top = self.outer.first().map_or(self.frame.start, |f| f.start);
        self.frame = saved.frame;
        self.outer = saved.outer;
    }

    pub(crate) fn push_frame(&mut self) {
        let outer = self.new_frame();
        self.outer.push(outer);
    }

    /// False: there is none to pop.
    pub(crate) fn pop_frame(&mut self) -> bool {
        let Some(outer) = self.outer.pop() else { return false };
        self.top = self.frame.start;
        self.frame = outer;
        true
    }

    /// JNIHandles::make_local
    pub(crate) fn make(&mut self, oop: ju4) -> JObject {
        if oop == 0 { return 0; }
        let index = self.frame.free.pop().unwrap_or_else(|| {
            if self.top == self.blocks.len() * BLOCK_SIZE { self.blocks.push(Box::new([const { AtomicU64::new(0) }; BLOCK_SIZE])); }
            self.top += 1;
            self.top - 1
        });
        let place = self.place(index);
        place.store(oop, Ordering::Relaxed);
        place.as_ptr() as JObject
    }

    fn index_of(&self, handle: JObject) -> Option<usize> {
        let block = self.blocks.iter().position(|b| b.as_ptr_range().contains(&(handle as *const AtomicU64)))?;
        let index = block * BLOCK_SIZE + (handle as usize - self.blocks[block].as_ptr() as usize) / size_of::<AtomicU64>();
        (index < self.top).then_some(index)
    }

    /// JNIHandles::destroy_local
    pub(crate) fn delete(&mut self, handle: JObject) {
        let Some(index) = self.index_of(handle) else { return };
        // Deleted already: it must not be given out twice.
        if self.place(index).swap(0, Ordering::Relaxed) != 0 && index >= self.frame.start { self.frame.free.push(index); }
    }

    /// The places with references.
    pub(crate) fn oops_do(&self) -> impl Iterator<Item = *mut ju4> + '_ {
        (0..self.top).map(|i| self.place(i)).filter(|p| p.load(Ordering::Relaxed) != 0).map(AtomicU64::as_ptr)
    }
}

/// JNIHandles::resolve: the object, or 0 for null, a deleted handle, and a weak one whose
/// object is gone.
///
/// SAFETY: a handle that was made here, and wasn't freed.
pub(crate) unsafe fn resolve(handle: JObject) -> ju4 {
    if handle == 0 { return 0; }
    unsafe { (*((handle & !TAG_MASK) as *const AtomicU64)).load(Ordering::Acquire) }
}

/// jobjectRefType
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RefType { Invalid = 0, Local = 1, Global = 2, WeakGlobal = 3 }

impl JavaThread {
    fn global_handles(&self) -> &OopStorage { vm!(self, heap).oop_storage().storage(StorageId::JniGlobal) }
    fn weak_global_handles(&self) -> &OopStorage { vm!(self, heap).oop_storage().weak() }

    /// JNIHandles::make_global
    pub(crate) fn make_global_handle(&self, oop: ju4) -> JObject {
        if oop == 0 { return 0; }
        let storage = self.global_handles();
        storage.address(storage.allocate(oop)) as JObject | TAG_GLOBAL
    }

    /// JNIHandles::make_weak_global
    pub(crate) fn make_weak_global_handle(&self, oop: ju4) -> JObject {
        if oop == 0 { return 0; }
        let storage = self.weak_global_handles();
        storage.address(storage.allocate(oop)) as JObject | TAG_WEAK_GLOBAL
    }

    /// JNIHandles::destroy_global and destroy_weak_global
    pub(crate) fn delete_global_handle(&self, handle: JObject) {
        let place = (handle & !TAG_MASK) as *const ju4;
        match handle & TAG_MASK {
            TAG_GLOBAL => self.global_handles().release(place),
            TAG_WEAK_GLOBAL => self.weak_global_handles().release(place),
            _ => {}
        }
    }

    /// JNIHandles::handle_type
    pub(crate) fn handle_type(&self, handle: JObject) -> RefType {
        let place = (handle & !TAG_MASK) as *const ju4;
        let (found, kind) = match handle & TAG_MASK {
            TAG_GLOBAL => (self.global_handles().is_allocated(place), RefType::Global),
            TAG_WEAK_GLOBAL => (self.weak_global_handles().is_allocated(place), RefType::WeakGlobal),
            _ => (self.jni_handles.index_of(handle).is_some(), RefType::Local),
        };
        if found { kind } else { RefType::Invalid }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_local_handles() {
        let mut handles = LocalHandles::default();
        let first: Vec<JObject> = (1..=100).map(|i| handles.make(i * 8)).collect();
        for (i, &h) in first.iter().enumerate() { assert_eq!(unsafe { resolve(h) }, (i as u64 + 1) * 8); }
        assert_eq!(handles.make(0), 0);

        // A deleted place is used again, by the same frame only.
        handles.delete(first[3]);
        handles.delete(first[3]);
        assert_eq!(unsafe { resolve(first[3]) }, 0);
        handles.push_frame();
        let inner = handles.make(1000);
        assert!(!first.contains(&inner));
        handles.delete(first[5]);
        assert!(handles.pop_frame());
        assert!(handles.index_of(inner).is_none());
        assert_eq!(handles.make(2000), first[3]);
        assert_ne!(handles.make(3000), first[3]);

        // Another native method, which leaves a frame behind.
        let top = handles.top;
        let saved = handles.enter_native();
        assert!(!handles.pop_frame());
        handles.make(8);
        handles.push_frame();
        handles.make(16);
        assert_eq!(handles.oops_do().count(), top - 1 + 2);
        handles.leave_native(saved);
        assert_eq!(handles.top, top);
        assert_eq!(unsafe { resolve(first[0]) }, 8);
    }
}
