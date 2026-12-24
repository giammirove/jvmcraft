
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use std::ptr;

/// Thread-safe Option<T> using AtomicPtr. Like HotSpot's resolved CP entries:
/// transition from null → pointer once, never back. Reads/writes are atomic.
pub struct AtomicOption<T> {
    ptr: AtomicPtr<T>,
}

impl<T: std::fmt::Debug> std::fmt::Debug for AtomicOption<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.get() {
            Some(v) => write!(f, "Some({:?})", v),
            None => write!(f, "None"),
        }
    }
}

impl<T: Clone> Clone for AtomicOption<T> {
    fn clone(&self) -> Self {
        match self.get() {
            Some(v) => AtomicOption::some(v.clone()),
            None => AtomicOption::none(),
        }
    }
}

impl<T> AtomicOption<T> {
    pub const fn none() -> Self {
        AtomicOption { ptr: AtomicPtr::new(ptr::null_mut()) }
    }

    pub fn some(value: T) -> Self {
        AtomicOption { ptr: AtomicPtr::new(Box::into_raw(Box::new(value))) }
    }

    /// Where the pointer to the value is, for compiled code.
    #[cfg(jit)]
    pub(crate) fn as_ptr(&self) -> *const *mut T { self.ptr.as_ptr() }

    /// Read the value. Returns None if not set, Some(&T) if set.
    /// The returned reference is valid for the lifetime of the AtomicOption.
    #[inline(always)]
    pub fn get(&self) -> Option<&T> {
        let p = self.ptr.load(Ordering::Acquire);
        if p.is_null() { None } else { Some(unsafe { &*p }) }
    }

    /// Set the value. If already set, the new value is dropped (first write wins).
    /// This matches HotSpot's CAS-based resolution: first resolver wins. Whether it was this one.
    pub fn set(&self, value: T) -> bool {
        let new_ptr = Box::into_raw(Box::new(value));
        let old = self.ptr.compare_exchange(
            ptr::null_mut(), new_ptr, Ordering::Release, Ordering::Relaxed
        );
        if old.is_err() {
            // Already set — drop the new value
            unsafe { drop(Box::from_raw(new_ptr)); }
        }
        old.is_ok()
    }

    /// Check if value is set.
    #[inline(always)]
    pub fn is_some(&self) -> bool {
        !self.ptr.load(Ordering::Acquire).is_null()
    }

    #[inline(always)]
    pub fn is_none(&self) -> bool {
        self.ptr.load(Ordering::Acquire).is_null()
    }
}

impl<T> Drop for AtomicOption<T> {
    fn drop(&mut self) {
        let p = *self.ptr.get_mut();
        if !p.is_null() {
            unsafe { drop(Box::from_raw(p)); }
        }
    }
}

// SAFETY: AtomicPtr provides the synchronization. The Box'd data
// is only written once (via CAS) and read-only thereafter.
unsafe impl<T: Send> Send for AtomicOption<T> {}
unsafe impl<T: Send + Sync> Sync for AtomicOption<T> {}

/// # Safety
/// All bytes 0 is a valid value.
pub unsafe trait ZeroIsUnset {}
unsafe impl<T> ZeroIsUnset for AtomicOption<T> {}
unsafe impl<T> ZeroIsUnset for AtomicPtr<T> {}

/// A cell for each index of a class's constant pool. As HotSpot's ConstantPoolCache it is not
/// allocated with the class, but when the first of its entries is resolved.
pub struct ResolutionTable<T: ZeroIsUnset> {
    cells: AtomicPtr<T>,
    /// Of `cells`, stored after them: 0 until they are there, so that `get` has one check.
    allocated: AtomicUsize,
    len: usize,
}

impl<T: ZeroIsUnset> ResolutionTable<T> {
    pub const fn new(len: usize) -> Self { ResolutionTable { cells: AtomicPtr::new(ptr::null_mut()), allocated: AtomicUsize::new(0), len } }

    pub fn len(&self) -> usize { self.len }

    /// None: out of bounds, or nothing is resolved in the whole table.
    #[inline(always)]
    pub fn get(&self, index: usize) -> Option<&T> {
        // SAFETY: there are so many cells, which stay as long as the table.
        (index < self.allocated.load(Ordering::Acquire)).then(|| unsafe { &*self.cells.load(Ordering::Relaxed).add(index) })
    }

    /// # Safety
    /// Something is resolved in the table, and the index is in bounds.
    #[inline(always)]
    pub unsafe fn get_unchecked(&self, index: usize) -> &T {
        debug_assert!(self.get(index).is_some());
        unsafe { &*self.cells.load(Ordering::Acquire).add(index) }
    }

    /// To set it: allocates the table if nothing is resolved yet. Readers use `get`.
    pub fn cell(&self, index: usize) -> &T {
        assert!(index < self.len);
        let mut cells = self.cells.load(Ordering::Acquire);
        if cells.is_null() { cells = self.link(); }
        // SAFETY: in bounds.
        unsafe { &*cells.add(index) }
    }

    /// The cells, if there are any yet.
    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        let cells = self.cells.load(Ordering::Acquire);
        // SAFETY: as in `get`.
        if cells.is_null() { [].iter() } else { unsafe { std::slice::from_raw_parts(cells, self.len) }.iter() }
    }

    fn layout(len: usize) -> std::alloc::Layout { std::alloc::Layout::array::<T>(len).expect("65535 cells at most") }

    fn allocate(len: usize) -> *mut T {
        let layout = Self::layout(len);
        assert!(layout.size() != 0);
        // SAFETY: not empty, and zeroed cells are valid.
        let cells = unsafe { std::alloc::alloc_zeroed(layout) } as *mut T;
        if cells.is_null() { std::alloc::handle_alloc_error(layout) }
        cells
    }

    #[cold]
    #[inline(never)]
    fn link(&self) -> *mut T {
        let cells = Self::allocate(self.len);
        match self.cells.compare_exchange(ptr::null_mut(), cells, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => {
                self.allocated.store(self.len, Ordering::Release);
                cells
            }
            Err(others) => {
                // SAFETY: allocated above, and nobody has seen it.
                unsafe { std::alloc::dealloc(cells as *mut u8, Self::layout(self.len)) };
                others
            }
        }
    }

    /// For entries appended to the constant pool.
    pub fn grow(&mut self, len: usize) {
        if len <= self.len { return; }
        let old = *self.cells.get_mut();
        if !old.is_null() {
            let cells = Self::allocate(len);
            // SAFETY: the old cells move to the new, longer allocation.
            unsafe {
                ptr::copy_nonoverlapping(old, cells, self.len);
                std::alloc::dealloc(old as *mut u8, Self::layout(self.len));
            }
            *self.cells.get_mut() = cells;
            *self.allocated.get_mut() = len;
        }
        self.len = len;
    }
}

impl<T: ZeroIsUnset> Default for ResolutionTable<T> {
    fn default() -> Self { Self::new(0) }
}

impl<T: ZeroIsUnset + Clone> Clone for ResolutionTable<T> {
    fn clone(&self) -> Self {
        let copy = Self::new(self.len);
        if self.iter().len() != 0 {
            let cells = copy.link();
            // SAFETY: as many cells; the zeroed ones need no drop.
            for (i, cell) in self.iter().enumerate() { unsafe { cells.add(i).write(cell.clone()) }; }
        }
        copy
    }
}

impl<T: ZeroIsUnset + std::fmt::Debug> std::fmt::Debug for ResolutionTable<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.debug_list().entries(self.iter()).finish() }
}

impl<T: ZeroIsUnset> Drop for ResolutionTable<T> {
    fn drop(&mut self) {
        let cells = *self.cells.get_mut();
        if !cells.is_null() {
            // SAFETY: allocated by `allocate` with this length.
            unsafe {
                ptr::drop_in_place(ptr::slice_from_raw_parts_mut(cells, self.len));
                std::alloc::dealloc(cells as *mut u8, Self::layout(self.len));
            }
        }
    }
}

// SAFETY: it owns the cells, and only `&mut self` replaces them.
unsafe impl<T: ZeroIsUnset + Send> Send for ResolutionTable<T> {}
unsafe impl<T: ZeroIsUnset + Sync> Sync for ResolutionTable<T> {}
