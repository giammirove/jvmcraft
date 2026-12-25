//! The class space (HotSpot memory/metaspace, CompressedClassSpace): the classes lie below 4 GB,
//! so that an object names its class by 32 bits, which are the address itself.

use super::class_file::ClassFile;
use crate::runtime::arguments::flags;
use crate::runtime::heap::OutOfMemory;
use crate::os_memory::{self, Access};
use color_eyre::eyre::Result;
use std::alloc::Layout;
use std::ops::{Deref, DerefMut};
use std::sync::{Mutex, OnceLock};

/// The size without -XX:CompressedClassSpaceSize
pub(crate) const DEFAULT_SIZE: usize = if cfg!(target_family = "wasm") { 128 << 20 } else { 1 << 30 };
/// The most that the option can be: 4 GB, or any size with addresses of 32 bits.
pub(crate) const MAX_FLAG: usize = if usize::BITS == 32 { usize::MAX } else { (1u64 << 32) as usize };
/// Metaspace::reserve_alignment, of which the size is a multiple.
pub(crate) const RESERVE_ALIGNMENT: usize = 16 << 20;
/// As much as there is room for below 4 GB (CompressedKlassPointers::max_klass_range_size).
pub(crate) const MAX_SIZE: usize = 3 << 30;
/// Where to look for room: heaps are above (compressed_oops::reserve_heap).
const LOWEST: usize = 1 << 28;
const HIGHEST: usize = u32::MAX as usize;
const STEP: usize = 1 << 28;

/// All VMs of the process have one.
struct ClassSpace {
    /// By classes, here
    used: usize,
    /// By what they have elsewhere
    metadata: usize,
    size: usize,
    top: usize,
    end: usize,
    free: Vec<usize>,
}

impl ClassSpace {
    fn reserve() -> Self {
        let size = flags().CompressedClassSpaceSize;
        // As in HotSpot, first where machine code has it as an immediate of 31 bits.
        for base in (LOWEST..HIGHEST - size).step_by(STEP) {
            let Some(at) = os_memory::reserve(base, size, Access::ReadWrite) else { continue };
            if at <= HIGHEST - size { return ClassSpace { used: 0, metadata: 0, size, top: at, end: at + size, free: vec![] }; }
            // SAFETY: just reserved.
            unsafe { os_memory::release(at, size); }
        }
        panic!("Could not allocate compressed class space: {size} bytes");
    }

    /// Metaspace::allocate, of a class and what it has elsewhere
    fn allocate(&mut self, layout: Layout, metadata: usize) -> Result<usize, OutOfMemory> {
        if flags().MaxMetaspaceSize.is_some_and(|max| self.used + self.metadata + layout.size() + metadata > max) {
            return Err(OutOfMemory::Metaspace);
        }
        let at = self.place(layout).ok_or(OutOfMemory::ClassSpace)?;
        self.metadata += metadata;
        Ok(at)
    }

    fn place(&mut self, layout: Layout) -> Option<usize> {
        if let Some(at) = self.free.pop() {
            self.used += layout.size();
            return Some(at);
        }
        let at = self.top.next_multiple_of(layout.align());
        if at + layout.size() > self.end { return None; }
        self.top = at + layout.size();
        self.used += layout.size();
        Some(at)
    }
}

fn class_space() -> &'static Mutex<ClassSpace> {
    static SPACE: OnceLock<Mutex<ClassSpace>> = OnceLock::new();
    SPACE.get_or_init(|| Mutex::new(ClassSpace::reserve()))
}

/// How many bytes classes have here, and how many they can have.
pub(crate) fn usage() -> (usize, usize) {
    let space = class_space().lock().unwrap();
    (space.used, space.size)
}

/// MetaspaceUtils::used_bytes: with what they have elsewhere
pub(crate) fn metaspace_used() -> usize {
    let space = class_space().lock().unwrap();
    space.used + space.metadata
}

/// Metaspace::global_initialize
pub(crate) fn initialize() { class_space(); }

/// A class in the class space, as a Box has it elsewhere. It never moves.
pub struct ClassBox {
    class: *mut ClassFile,
    /// What it counts for elsewhere
    metadata: usize,
}

impl ClassBox {
    pub fn new(class: ClassFile) -> Result<Self> {
        let metadata = class.metadata_size();
        let at = class_space().lock().unwrap().allocate(Layout::new::<ClassFile>(), metadata)? as *mut ClassFile;
        // SAFETY: room for one, which nobody else has.
        unsafe { at.write(class); }
        crate::runtime::memory_service::track_metaspace();
        Ok(ClassBox { class: at, metadata })
    }
}

impl Deref for ClassBox {
    type Target = ClassFile;
    // SAFETY: it lives as long as its owner.
    fn deref(&self) -> &ClassFile { unsafe { &*self.class } }
}

impl DerefMut for ClassBox {
    // SAFETY: see above.
    fn deref_mut(&mut self) -> &mut ClassFile { unsafe { &mut *self.class } }
}

impl std::fmt::Debug for ClassBox {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { (**self).fmt(f) }
}

impl Drop for ClassBox {
    fn drop(&mut self) {
        // SAFETY: the owner is gone. All that is in the space has the same size.
        unsafe { self.class.drop_in_place(); }
        let mut space = class_space().lock().unwrap();
        space.free.push(self.class as usize);
        space.used -= size_of::<ClassFile>();
        space.metadata -= self.metadata;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classes_are_below_4_gb() {
        let class = || ClassBox::new(ClassFile::create_array("[I".to_string()).unwrap()).unwrap();
        let (a, b) = (class(), class());
        assert!(a.class != b.class && (a.class as usize) < HIGHEST && (b.class as usize) < HIGHEST);
        assert_eq!(a.get_name(), "[I");
    }
}
