//! The thread "Signal Dispatcher", which runs the handlers of Java

use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::{NAMES, PENDING, WAKE};
use crate::runtime::arguments::flags;
use crate::runtime::jvm::{vm, JavaThread, RegisteredThread};
use crate::runtime::sync::VmState;
use crate::runtime::types::Slot;

impl JavaThread {
    /// The call of Signal.dispatch in signal_thread_entry
    fn dispatch_signal(&mut self, signal: i32) {
        let result = self.call_and_resolve_method("jdk/internal/misc/Signal", "dispatch", "(I)V", &[Slot::int(signal)]);
        let thrown = match result { Err(e) => Some(self.report_to_exception(&e).0), Ok(_) => self.pending_exception.take() };
        if let Some(thrown) = thrown {
            let class = vm!(self, heap).get_obj_view(thrown).map_or(String::new(), |e| e.get_classname().replace('/', "."));
            let name = NAMES.iter().find(|(_, known)| *known == signal).map_or("UNKNOWN".to_owned(), |(name, _)| format!("SIG{name}"));
            crate::runtime::arguments::warning(&format!("Exception {class} occurred dispatching signal {name} to handler- the VM may need to be forcibly terminated"));
        }
    }
}

/// os::initialize_jdk_signal_support
pub(crate) fn start_dispatcher(vm: &Arc<VmState>) -> std::io::Result<()> {
    if flags().ReduceSignalUsage { return Ok(()); }
    let mut ends = [0; 2];
    // SAFETY: room for two descriptors.
    if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 { return Err(std::io::Error::last_os_error()); }
    for (place, end) in WAKE.iter().zip(ends) {
        // SAFETY: a descriptor of our own. Programs that Java starts don't get it, and a handler may not wait.
        unsafe { libc::fcntl(end, libc::F_SETFD, libc::FD_CLOEXEC); }
        place.store(end, Ordering::Release);
    }
    // SAFETY: as above.
    unsafe { libc::fcntl(ends[1], libc::F_SETFL, libc::O_NONBLOCK); }
    let vm = vm.clone();
    let started = Arc::new(std::sync::Barrier::new(2));
    let is_started = started.clone();
    std::thread::Builder::new().name("Signal Dispatcher".into()).stack_size(crate::runtime::native_stack::native_size(0)).spawn(move || {
        let thread = RegisteredThread::attach_system(&vm, "Signal Dispatcher");
        is_started.wait();
        if let Some(mut thread) = thread { run_dispatcher(&mut thread, ends[0]); }
    })?;
    started.wait();
    Ok(())
}

/// signal_thread_entry
fn run_dispatcher(thread: &mut JavaThread, wake: i32) {
    loop {
        for (signal, pending) in PENDING.iter().enumerate() {
            while pending.load(Ordering::Acquire) > 0 {
                pending.fetch_sub(1, Ordering::AcqRel);
                thread.transition_from_native();
                thread.dispatch_signal(signal as i32);
                thread.transition_to_native(false);
            }
        }
        let mut byte = 0u8;
        // SAFETY: room for a byte. A signal can interrupt it.
        if unsafe { libc::read(wake, (&raw mut byte).cast(), 1) } == 0 { return; }
    }
}
