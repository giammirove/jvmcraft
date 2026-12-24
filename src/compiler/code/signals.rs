//! Faults of compiled code that are part of its work (os/posix/signals_posix.cpp and
//! PosixSignals::pd_hotspot_signal_handler).

use super::cache::CodeCache;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::OnceLock;

/// What the VMs in this process have of a kind. The handler can't wait for a lock.
struct Places<T>([AtomicPtr<T>; 256]);

impl<T> Places<T> {
    const fn new() -> Self { Places([const { AtomicPtr::new(std::ptr::null_mut()) }; 256]) }
    fn add(&self, item: *const T) -> std::io::Result<()> {
        let is_free = |place: &&AtomicPtr<T>| place.compare_exchange(std::ptr::null_mut(), item.cast_mut(), Ordering::AcqRel, Ordering::Relaxed).is_ok();
        self.0.iter().find(is_free).map(|_| ()).ok_or_else(|| std::io::Error::other("too many VMs in one process"))
    }
    fn remove(&self, item: *const T) {
        for place in &self.0 { let _ = place.compare_exchange(item.cast_mut(), std::ptr::null_mut(), Ordering::AcqRel, Ordering::Relaxed); }
    }
    fn iter(&self) -> impl Iterator<Item = *mut T> + '_ { self.0.iter().map(|place| place.load(Ordering::Acquire)).filter(|p| !p.is_null()) }
}

static CACHES: Places<CodeCache> = Places::new();
/// The polling pages. Compiled code reads the first word.
static POLLING_PAGES: Places<u8> = Places::new();
/// What handled the signal before.
static PREVIOUS: OnceLock<libc::sigaction> = OnceLock::new();

/// Faults in the code of `cache` are looked up there, until `remove`.
pub(crate) fn add(cache: &CodeCache) -> std::io::Result<()> {
    install()?;
    CACHES.add(cache)
}
/// No thread runs its code any more.
pub(super) fn remove(cache: &CodeCache) { CACHES.remove(cache) }

pub(crate) fn add_polling_page(page: *const u8) -> std::io::Result<()> { POLLING_PAGES.add(page) }
pub(crate) fn remove_polling_page(page: *const u8) { POLLING_PAGES.remove(page) }

/// PosixSignals::install_sigaction_signal_handler, once for the process.
fn install() -> std::io::Result<()> {
    static RESULT: OnceLock<i32> = OnceLock::new();
    let error = *RESULT.get_or_init(|| {
        // SAFETY: zeros are a valid sigaction; the handler has the signature that SA_SIGINFO asks for.
        // The previous one is known before the handler can need it.
        unsafe {
            let mut previous: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(libc::SIGSEGV, std::ptr::null(), &mut previous) != 0 { return std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EINVAL); }
            let _ = PREVIOUS.set(previous);
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handle as usize;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);
            if libc::sigaction(libc::SIGSEGV, &action, std::ptr::null_mut()) != 0 { return std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EINVAL); }
        }
        0
    });
    if error == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(error)) }
}

/// Goes on where the code expects it to if it has found null, or a safepoint is wanted. Every other fault is an error, and
/// left to the handler from before.
unsafe extern "C" fn handle(signal: i32, info: *mut libc::siginfo_t, context: *mut libc::c_void) {
    // SAFETY: the kernel calls it with these. A cache stays there while its code runs; `find`
    // takes no lock.
    unsafe {
        let pc = &mut (*context.cast::<libc::ucontext_t>()).uc_mcontext.gregs[libc::REG_RIP as usize];
        // Sent by the kernel, and not with kill.
        let is_fault = (*info).si_code > 0;
        let address = (*info).si_addr();
        if is_fault && ((address as usize) < super::NULL_PAGE || POLLING_PAGES.iter().any(|page| page.cast() == address)) {
            let mut caches = CACHES.iter().map(|cache| &*cache);
            let target = caches.find_map(|cache| cache.find(*pc as usize)).and_then(|nmethod| nmethod.continuation_for_fault(*pc as usize));
            if let Some(target) = target { *pc = target as i64; return; }
        }
        leave_to_previous(signal, info, context);
    }
}

/// PosixSignals::chained_handler
unsafe fn leave_to_previous(signal: i32, info: *mut libc::siginfo_t, context: *mut libc::c_void) {
    let previous = PREVIOUS.get().expect("set before the handler");
    // SAFETY: called with what the kernel has given, as that handler expects it.
    unsafe {
        match previous.sa_sigaction {
            // The instruction faults again, and the process ends as without a handler.
            libc::SIG_DFL | libc::SIG_IGN => {
                let mut default: libc::sigaction = std::mem::zeroed();
                default.sa_sigaction = libc::SIG_DFL;
                libc::sigaction(signal, &default, std::ptr::null_mut());
            }
            handler if previous.sa_flags & libc::SA_SIGINFO != 0 => std::mem::transmute::<usize, unsafe extern "C" fn(i32, *mut libc::siginfo_t, *mut libc::c_void)>(handler)(signal, info, context),
            handler => std::mem::transmute::<usize, unsafe extern "C" fn(i32)>(handler)(signal),
        }
    }
}
