//! The signals that Java handles, and the thread that calls its handlers (signals_posix.cpp, and
//! signal_thread_entry in os.cpp). SIGQUIT doesn't print the threads yet.

use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

#[cfg(not(target_family = "wasm"))]
mod dispatcher;
#[cfg(not(target_family = "wasm"))]
pub(crate) use dispatcher::start_dispatcher;

const SIGNALS: usize = 65;
/// What Java has for the handler of the VM.
pub(crate) const USER_HANDLER: i64 = 2;

/// g_signal_info, for the names that are numbers here
pub(crate) const NAMES: &[(&str, i32)] = &[
    ("ABRT", libc::SIGABRT), ("ALRM", libc::SIGALRM), ("BUS", libc::SIGBUS), ("CHLD", libc::SIGCHLD), ("CONT", libc::SIGCONT),
    ("FPE", libc::SIGFPE), ("HUP", libc::SIGHUP), ("ILL", libc::SIGILL), ("INT", libc::SIGINT), ("IO", libc::SIGIO), ("IOT", libc::SIGIOT),
    ("KILL", libc::SIGKILL), ("PIPE", libc::SIGPIPE), ("PROF", libc::SIGPROF), ("QUIT", libc::SIGQUIT), ("SEGV", libc::SIGSEGV),
    ("STOP", libc::SIGSTOP), ("SYS", libc::SIGSYS), ("TERM", libc::SIGTERM), ("TRAP", libc::SIGTRAP), ("TSTP", libc::SIGTSTP),
    ("TTIN", libc::SIGTTIN), ("TTOU", libc::SIGTTOU), ("URG", libc::SIGURG), ("USR1", libc::SIGUSR1), ("USR2", libc::SIGUSR2),
    ("VTALRM", libc::SIGVTALRM), ("WINCH", libc::SIGWINCH), ("XCPU", libc::SIGXCPU), ("XFSZ", libc::SIGXFSZ),
    #[cfg(target_os = "linux")] ("CLD", libc::SIGCHLD),
    #[cfg(target_os = "linux")] ("POLL", libc::SIGPOLL),
    #[cfg(target_os = "linux")] ("PWR", libc::SIGPWR),
    #[cfg(target_os = "linux")] ("STKFLT", libc::SIGSTKFLT),
];

/// pending_signals
static PENDING: [AtomicU32; SIGNALS] = [const { AtomicU32::new(0) }; SIGNALS];
/// sig_semaphore: a byte in this pipe wakes the thread.
static WAKE: [AtomicI32; 2] = [const { AtomicI32::new(-1) }; 2];

/// UserHandler and os::signal_notify. Only calls what a signal handler may.
pub(crate) extern "C" fn user_handler(signal: i32, _: *mut libc::siginfo_t, _: *mut libc::c_void) {
    let Some(pending) = PENDING.get(signal as usize) else { return };
    pending.fetch_add(1, Ordering::AcqRel);
    let errno = crate::utils::errno();
    // SAFETY: a byte of a constant. If the pipe is full, the thread is going to look anyway.
    unsafe { libc::write(WAKE[1].load(Ordering::Acquire), [0u8].as_ptr().cast(), 1); }
    crate::utils::set_errno(errno);
}

fn current_action(signal: i32) -> Option<libc::sigaction> {
    // SAFETY: zeros are a valid sigaction, which the call fills.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        (libc::sigaction(signal, std::ptr::null(), &mut action) == 0).then_some(action)
    }
}

/// PosixSignals::is_sig_ignored
pub(crate) fn is_ignored(signal: i32) -> bool { current_action(signal).is_some_and(|action| action.sa_sigaction == libc::SIG_IGN) }

/// PosixSignals::install_generic_signal_handler
pub(crate) fn install(signal: i32, handler: usize) -> i64 {
    // SAFETY: zeros are a valid sigaction, and the handler is SIG_DFL, SIG_IGN or takes these arguments.
    let previous = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        let mut previous: libc::sigaction = std::mem::zeroed();
        libc::sigfillset(&mut action.sa_mask);
        // Faults in the handler have to reach the VM's own.
        for error in [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL, libc::SIGFPE, libc::SIGTRAP] { libc::sigdelset(&mut action.sa_mask, error); }
        action.sa_flags = libc::SA_RESTART;
        if handler != libc::SIG_DFL && handler != libc::SIG_IGN { action.sa_flags |= libc::SA_SIGINFO; }
        action.sa_sigaction = handler;
        if libc::sigaction(signal, &action, &mut previous) != 0 { return -1; }
        previous.sa_sigaction
    };
    if previous == user_handler as *const () as usize { USER_HANDLER } else { previous as i64 }
}
