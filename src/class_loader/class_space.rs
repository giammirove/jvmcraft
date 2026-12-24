//! The class space (HotSpot memory/metaspace, CompressedClassSpace): the classes lie below 4 GB,
//! so that an object names its class by 32 bits, which are the address itself.

use super::class_file::ClassFile;
use color_eyre::eyre::{eyre, Result};
use std::alloc::Layout;
use std::ops::{Deref, DerefMut};
use std::sync::{Mutex, OnceLock};

/// -XX:CompressedClassSpaceSize
const SIZE: usize = 1 << 30;
/// Where to look for room: heaps are above (compressed_oops::reserve_heap).
const LOWEST: usize = 1 << 28;
const HIGHEST: usize = 1 << 32;
const STEP: usize = 1 << 28;

/// All VMs of the process have one.
struct ClassSpace { top: usize, end: usize, free: Vec<usize> }

impl ClassSpace {
    fn reserve() -> Self {
        // As in HotSpot, first where machine code has it as an immediate of 31 bits.
        for base in (LOWEST..HIGHEST - SIZE).step_by(STEP) {
            // SAFETY: the address is a hint, so nothing that is there is replaced.
            let at = unsafe {
                libc::mmap(base as *mut libc::c_void, SIZE, libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_ANON | libc::MAP_PRIVATE | libc::MAP_NORESERVE, -1, 0)
            };
            if at == libc::MAP_FAILED { continue; }
            if at as usize + SIZE <= HIGHEST { return ClassSpace { top: at as usize, end: at as usize + SIZE, free: vec![] }; }
            // SAFETY: just mapped.
            unsafe { libc::munmap(at, SIZE); }
        }
        panic!("Could not allocate compressed class space: {} bytes", SIZE);
    }

    fn allocate(&mut self, layout: Layout) -> Option<usize> {
        if let Some(at) = self.free.pop() { return Some(at); }
        let at = self.top.next_multiple_of(layout.align());
        if at + layout.size() > self.end { return None; }
        self.top = at + layout.size();
        Some(at)
    }
}

fn class_space() -> &'static Mutex<ClassSpace> {
    static SPACE: OnceLock<Mutex<ClassSpace>> = OnceLock::new();
    SPACE.get_or_init(|| Mutex::new(ClassSpace::reserve()))
}

/// A class in the class space, as a Box has it elsewhere. It never moves.
pub struct ClassBox(*mut ClassFile);

impl ClassBox {
    pub fn new(class: ClassFile) -> Result<Self> {
        let at = class_space().lock().unwrap().allocate(Layout::new::<ClassFile>())
            .ok_or_else(|| eyre!("java.lang.OutOfMemoryError: Compressed class space"))? as *mut ClassFile;
        // SAFETY: room for one, which nobody else has.
        unsafe { at.write(class); }
        Ok(ClassBox(at))
    }
}

impl Deref for ClassBox {
    type Target = ClassFile;
    // SAFETY: it lives as long as its owner.
    fn deref(&self) -> &ClassFile { unsafe { &*self.0 } }
}

impl DerefMut for ClassBox {
    // SAFETY: see above.
    fn deref_mut(&mut self) -> &mut ClassFile { unsafe { &mut *self.0 } }
}

impl std::fmt::Debug for ClassBox {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { (**self).fmt(f) }
}

impl Drop for ClassBox {
    fn drop(&mut self) {
        // SAFETY: the owner is gone. All that is in the space has the same size.
        unsafe { self.0.drop_in_place(); }
        class_space().lock().unwrap().free.push(self.0 as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classes_are_below_4_gb() {
        let class = || ClassBox::new(ClassFile::create_array("[I".to_string()).unwrap()).unwrap();
        let (a, b) = (class(), class());
        assert!(a.0 != b.0 && (a.0 as usize) < HIGHEST && (b.0 as usize) < HIGHEST);
        assert_eq!(a.get_name(), "[I");
    }
}
