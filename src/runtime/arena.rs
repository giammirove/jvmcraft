use super::types::Slot;
use color_eyre::eyre::{eyre, Result};

/// Read the GC diagnostic toggles once at startup.
pub fn init_diagnostics() {
    PUTFIELD_GUARD.store(
        std::env::var("JVMCRAFT_GC_PUTFIELD_GUARD").as_deref() == Ok("1"),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// Diagnostic toggle (JVMCRAFT_GC_PUTFIELD_GUARD=1): the putfield hot arm checks
/// its operand-stack receiver is inside the current arena and panics naming the
/// frame/bci if not (a stale post-GC ref — the reuse survivor). Use with
/// -XX:+ScavengeALot to fault deterministically at the culprit method.
pub static PUTFIELD_GUARD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

// 4M slots = 32MB — enough for 512 frames × ~8K slots each.
// MUST NOT grow after creation: the dispatch loop caches as_mut_ptr().
const DEFAULT_CAPACITY: usize = 4 * 1024 * 1024;
const THREAD_CAPACITY: usize = 64 * 1024; // 512KB for spawned threads (was 4MB; most threads need <1k slots)
/// Behind these, for the frames that a deoptimized one becomes: they always have room.
pub(crate) const UNPACKED_SLOTS: usize = 32 * 1024;

pub struct FrameArena {
    buf: Vec<Slot>,
    ptr: usize,
}

impl FrameArena {
    pub fn new() -> Self {
        Self { buf: Self::zeroed(DEFAULT_CAPACITY + UNPACKED_SLOTS), ptr: 0 }
    }

    pub fn new_thread() -> Self {
        Self { buf: Self::zeroed(THREAD_CAPACITY + UNPACKED_SLOTS), ptr: 0 }
    }

    /// `Slot::NONE`s. Like a thread's stack it takes memory only where it has been used.
    fn zeroed(slots: usize) -> Vec<Slot> {
        const { assert!(Slot::NONE.0 == 0 && size_of::<Slot>() == size_of::<u64>() && align_of::<Slot>() == align_of::<u64>()) };
        // From the allocator as zeros, which aren't written.
        let mut buf = std::mem::ManuallyDrop::new(vec![0u64; slots]);
        // SAFETY: a slot is a u64 (checked above).
        unsafe { Vec::from_raw_parts(buf.as_mut_ptr() as *mut Slot, buf.len(), buf.capacity()) }
    }

    /// The slots of a frame that is called.
    #[inline(always)]
    pub fn alloc(&mut self, n: usize) -> Result<usize> {
        self.alloc_at(self.ptr, n)?;
        Ok(self.ptr - n)
    }

    /// `alloc` from `start`, where the caller of the frame has its arguments.
    #[inline(always)]
    pub fn alloc_at(&mut self, start: usize, n: usize) -> Result<()> {
        if start + n > self.capacity() { return Err(eyre!("StackOverflowError: {} slots", start + n)); }
        self.ptr = start + n;
        Ok(())
    }

    /// The slots of a frame that a deoptimized one becomes.
    #[cfg(jit)]
    pub(crate) fn alloc_unpacked(&mut self, n: usize) -> usize {
        self.ptr += n;
        assert!(self.ptr <= self.buf.len(), "compiled code with more than UNPACKED_SLOTS");
        self.ptr - n
    }

    /// Not if only `UNPACKED_SLOTS` are left.
    #[cfg(jit)]
    #[inline(always)]
    pub(crate) fn has_room(&self) -> bool { self.ptr <= self.capacity() }

    #[inline(always)]
    pub fn dealloc_to(&mut self, ptr: usize) {
        self.ptr = ptr;
    }

    #[inline(always)]
    #[cfg(feature = "migration-asserts")]
    pub fn cursor(&self) -> usize {
        self.ptr
    }

    /// For the frames of calls.
    #[inline(always)]
    pub fn capacity(&self) -> usize {
        self.buf.len() - UNPACKED_SLOTS
    }

    #[inline(always)]
    pub fn buf(&self) -> &[Slot] {
        &self.buf
    }

    #[inline(always)]
    pub fn buf_mut(&mut self) -> &mut [Slot] {
        &mut self.buf
    }

    #[inline(always)]
    pub fn as_mut_ptr(&mut self) -> *mut Slot {
        self.buf.as_mut_ptr()
    }
}

impl std::fmt::Debug for FrameArena {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameArena").field("ptr", &self.ptr).field("cap", &self.buf.len()).finish()
    }
}

// ─── Field Arena (heap object storage) ───────────────────────────────────────
//
// Matches HotSpot's TLAB bump-pointer allocation:
//   HeapWord* obj = top(); set_top(obj + size); return obj;
//
// Object layout in arena (matches oopDesc):
//   slot[0] = klass pointer (like oopDesc._metadata._klass)
//   slot[1] = mark word: hash_code:32 | monitor_count:16 | flags:16
//   slot[2..2+N] = instance fields (N = InstanceKlass::size_helper - header)
//
// Field access (matches obj->int_field(offset)):
//   arena.get_field(obj_ref, field_slot) = buf[obj_ref + HEADER + field_slot]
//
// Reference: openjdk-src/src/hotspot/share/gc/shared/threadLocalAllocBuffer.inline.hpp

/// Chunk size: 256K slots = 2MB per chunk. Like HotSpot's Arena Chunks.
const CHUNK_SLOTS: usize = 256 * 1024;

/// Class, mark word and length of an array, whose first elements can be in the second slot.
pub const OBJ_HEADER_SLOTS: usize = 2;
/// Before an instance's fields: class and mark word.
pub const INSTANCE_HEADER_SLOTS: usize = 1;

/// Maximum number of chunks. Each chunk is 2MB.
///
/// No GC — everything accumulates. With inline Oop headers (3 slots per
/// object/array), Minecraft startup uses more arena than before. 32768
/// chunks = 64GB ceiling. obj_ref is now a 64-bit pointer, no u32 limit.
const MAX_CHUNKS: usize = 32768;

/// Maximum number of distinct large-object ("big") chunks per arena. Each holds
/// exactly ONE object larger than a normal chunk (HotSpot humongous analog). Big
/// objects are rare; a size-keyed free list reuses them across GC cycles, so the
/// count is bounded by the number of distinct big-object sizes live at once. 4096
/// slots of AtomicPtr metadata = a few KB per arena.
/// TLAB minimum size (mirrors HotSpot MinTLABSize = 2KB = 256 slots).
pub const MIN_TLAB_SLOTS: usize = 256;
/// TLAB target refills per thread per GC epoch (HotSpot: 100/(2*TLABWasteTargetPercent)=50).
pub const TLAB_TARGET_REFILLS: usize = 50;
/// Upper bound on a TLAB slab. A slab must not straddle chunks, so the hard
/// ceiling is CHUNK_SLOTS — but sizing it AT a whole chunk was the reuse
/// committed-RSS ratchet: for low thread counts tlab_refill's
/// capacity/(threads*TARGET_REFILLS) clamps UP to this, so each refill consumed
/// a WHOLE 2MB chunk, and a slab that didn't fit a chunk's remaining tail
/// abandoned that tail (dead-filler) and jumped to a fresh chunk → heavy
/// fragmentation → chunk_idx (and committed) climbed to the historical peak
/// (~235 chunks/470MB for ~65MB live). Cap at a fraction of a chunk so many
/// slabs pack per chunk (little tail waste) — 1:1 with HotSpot, whose TLAB is a
/// small fraction of eden (default ~1%), NOT a whole region. CHUNK_SLOTS/16 =
/// 16K slots = 128KB: 16 slabs/chunk, still can't straddle. tlab_refill's
/// adaptive size (by thread count) still applies UNDER this cap.
pub const MAX_TLAB_SLOTS: usize = CHUNK_SLOTS / 16;

/// A thread-local allocation buffer: a private slab of eden that one
/// JavaThread bump-allocates from without locking. `top` is the next free slot,
/// `end` one past the last usable slot. When `top + size > end`, the thread
/// refills (takes alloc_lock once, calls GenHeap::reserve_slab).
///
/// SAFETY: pointers index into eden, so they
/// stay valid for the thread's life. Only the owning thread touches them — no
/// atomics needed on the fast path.
#[derive(Clone, Copy)]
pub struct Tlab {
    pub top: *mut Slot,
    pub end: *mut Slot,
    pub start: *mut Slot,
}

impl Tlab {
    /// An empty TLAB — forces a refill on the first allocation.
    pub const fn empty() -> Self {
        Tlab { top: std::ptr::null_mut(), end: std::ptr::null_mut(), start: std::ptr::null_mut() }
    }
}

// SAFETY: a Tlab's raw pointers point into eden; the Tlab itself
// is owned exclusively by one JavaThread (Send) and never shared (no Sync need).
unsafe impl Send for Tlab {}

/// Shows that its owner holds `Heap::alloc_lock`: only `Heap` makes one, and what allocates
/// without a thread-local buffer takes it as an argument.
#[derive(Debug)]
pub struct AllocToken<'a> {
    // Private field, only constructible via `Heap::alloc_token` (same crate path).
    pub(in crate::runtime) _lock_evidence: std::marker::PhantomData<&'a ()>,
}

/// How many bytes of memory the heap has from the system now.
pub(crate) static COMMITTED_TO_OS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub fn committed_to_os() -> usize {
    COMMITTED_TO_OS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Account for heap memory committed (positive) or returned to the OS.
pub(crate) fn commit_accounting(bytes: isize) {
    COMMITTED_TO_OS.fetch_add(bytes as usize, std::sync::atomic::Ordering::Relaxed);
}

/// Page size (bytes) for commit granularity, queried once from the OS.
/// macOS/arm64 = 16K, x86 = 4K, Linux = 4K. All our chunk sizes are multiples
/// of any of these (CHUNK_SLOTS*8 = 2MB), so chunk-granular commit is already
/// page-aligned; this is used to round the reservation base offset for commit.
pub(crate) fn page_bytes() -> usize {
    // `sysconf(_SC_PAGESIZE)` is cheap; not on a hot path (only per chunk-commit).
    let p = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if p <= 0 { 4096 } else { p as usize }
}

/// Address space (in slots) for one space that may have to hold the whole heap:
/// eden or the old generation. The heap's use never exceeds the
/// maximum by more than what is allocated without a check (bootstrap, and one
/// TLAB per thread).
fn reservation_slots() -> usize {
    const MIN_BYTES: usize = 256 << 20;
    const SLACK_BYTES: usize = 64 << 20;
    let bytes = super::gc::gc_threshold().max(MIN_BYTES) + SLACK_BYTES;
    let chunk = CHUNK_SLOTS * std::mem::size_of::<Slot>();
    (bytes.div_ceil(chunk) * CHUNK_SLOTS).min(MAX_CHUNKS.saturating_mul(CHUNK_SLOTS))
}

/// `reservation_slots` in bytes: the address space reserved for eden and for the
/// old generation.
pub(crate) fn reservation_bytes() -> usize { reservation_slots() * std::mem::size_of::<Slot>() }

#[cfg(test)]
mod tests {
    use super::*;

    // ─── FrameArena tests ────────────────────────────────────────────────────

    #[test]
    fn test_arena_alloc_returns_sequential() {
        let mut arena = FrameArena::new();
        let a = arena.alloc(10).unwrap();
        let b = arena.alloc(5).unwrap();
        let c = arena.alloc(3).unwrap();
        assert_eq!(a, 0);
        assert_eq!(b, 10);
        assert_eq!(c, 15);
    }

    #[test]
    fn test_arena_dealloc_reuses_space() {
        let mut arena = FrameArena::new();
        let a = arena.alloc(10).unwrap();
        let _ = arena.alloc(5).unwrap();
        arena.dealloc_to(a + 10);
        let c = arena.alloc(3).unwrap();
        assert_eq!(c, 10);
    }

    #[test]
    fn test_arena_buf_write_read() {
        let mut arena = FrameArena::new();
        let start = arena.alloc(3).unwrap();
        arena.buf_mut()[start] = Slot::int(42);
        arena.buf_mut()[start + 1] = Slot::long(100);
        arena.buf_mut()[start + 2] = Slot::obj_ref(7);
        assert_eq!(arena.buf()[start], Slot::int(42));
        assert_eq!(arena.buf()[start + 1], Slot::long(100));
        assert_eq!(arena.buf()[start + 2], Slot::obj_ref(7));
    }

    #[test]
    fn test_arena_full() {
        let mut arena = FrameArena::new_thread();
        let all = arena.capacity();
        assert_eq!(arena.alloc(all - 1).unwrap(), 0);
        assert!(arena.alloc(2).unwrap_err().to_string().starts_with("StackOverflowError"));
        assert_eq!(arena.alloc(1).unwrap(), all - 1);
    }

    #[test]
    fn test_arena_dealloc_to_zero() {
        let mut arena = FrameArena::new();
        arena.alloc(100).unwrap();
        arena.dealloc_to(0);
        let a = arena.alloc(5).unwrap();
        assert_eq!(a, 0);
    }
}
