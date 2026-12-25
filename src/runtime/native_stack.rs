//! How much of a thread's stack Java may use (stackOverflow.cpp). Interpreted frames aren't on it, but
//! in memory of the thread that is as large (`FrameStack`, `FrameArena`).

use super::arguments::flags;

/// os::Posix::_java_thread_min_stack_allowed
const MIN_SIZE: usize = 136 << 10;
/// What the frames of this VM take beyond those of HotSpot.
const VM_RESERVE: usize = 1 << 20;

/// os::Posix::get_initial_stack_size: for the interpreted frames of a thread. `requested`: Thread.holder.stackSize, or 0.
pub(crate) fn java_size(requested: usize) -> usize {
    const SYSTEM_DEFAULT: usize = 8 << 20;
    match (requested, (flags().ThreadStackSize as usize) << 10) {
        (0, 0) => SYSTEM_DEFAULT,
        (0, size) => size.max(MIN_SIZE),
        // More isn't allowed for -Xss either.
        (size, _) => size.clamp(MIN_SIZE, 1 << 30),
    }
}

/// The size of the stack itself.
pub(crate) fn native_size(requested: usize) -> usize { java_size(0).max(requested).saturating_add(VM_RESERVE) }

/// StackOverflow: of the thread that runs now.
#[derive(Default)]
pub(crate) struct NativeStack {
    /// Nothing is called with the stack pointer below this. 0: not known yet.
    pub(crate) limit: usize,
    /// On-stack replacement doesn't start below this.
    #[cfg(jit)]
    pub(crate) osr_limit: usize,
    /// The pthread that these are for.
    #[cfg(target_os = "linux")]
    owner: libc::pthread_t,
}

impl NativeStack {
    #[inline(always)]
    pub(crate) fn has_room(&self) -> bool {
        let here = 0u8;
        &raw const here as usize > self.limit
    }

    /// Whether code for on-stack replacement can start. Unlike in HotSpot it runs above the
    /// frame that it replaces, and that again above it once the code is deoptimized. A loop
    /// that does so many times must leave the program enough of the stack.
    #[cfg(jit)]
    pub(crate) fn has_room_for_osr(&self) -> bool {
        let here = 0u8;
        &raw const here as usize > self.osr_limit
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn enter(&mut self) {}

    /// Know the stack of the thread that runs now.
    #[cfg(target_os = "linux")]
    #[inline(always)]
    pub(crate) fn enter(&mut self) {
        // SAFETY: no preconditions.
        let owner = unsafe { libc::pthread_self() };
        if self.owner != owner { self.record_base_and_size(owner); }
    }

    /// JavaThread::record_stack_base_and_size
    #[cfg(target_os = "linux")]
    #[cold]
    fn record_base_and_size(&mut self, owner: libc::pthread_t) {
        // Room for VM code that compiled code calls: HotSpot's guard zones. The frames of this VM need
        // more than StackShadowPages.
        let shadow_zone = (176 << 10) + ((flags().StackShadowPages as usize) << 12);
        let (mut base, mut size) = (std::ptr::null_mut(), 0);
        // SAFETY: the attributes of the thread itself.
        let bottom = unsafe {
            let mut attributes = std::mem::zeroed();
            assert_eq!(libc::pthread_getattr_np(owner, &mut attributes), 0, "the stack of a thread is unknown");
            libc::pthread_attr_getstack(&attributes, &mut base, &mut size);
            libc::pthread_attr_destroy(&mut attributes);
            base as usize
        };
        self.limit = bottom + shadow_zone;
        #[cfg(jit)]
        { self.osr_limit = bottom + (size / 2).max(shadow_zone); }
        self.owner = owner;
    }
}
