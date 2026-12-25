//! jdk.internal.misc.Signal (jvm_posix.cpp)

use color_eyre::eyre::Result;

use crate::native::native_args::NativeArgs;
use crate::runtime::arguments::flags;
use crate::runtime::jvm::JavaThread;
use crate::runtime::signals::{install, is_ignored, user_handler, NAMES, USER_HANDLER};
use crate::runtime::types::Slot;

/// Of shutdown hooks
const SHUTDOWN_SIGNALS: [i32; 3] = [libc::SIGHUP, libc::SIGINT, libc::SIGTERM];

impl JavaThread {
    /// `findSignal0(Ljava/lang/String;)I` (os::get_signal_number)
    pub(crate) fn nat_signal_find_signal0(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        let name = self.java_string_value(args.params[0].as_ref())?;
        Ok(Slot::int(NAMES.iter().find(|(known, _)| *known == name).map_or(-1, |(_, signal)| *signal)))
    }

    /// `handle0(IJ)J` (JVM_RegisterSignal)
    pub(crate) fn nat_signal_handle0(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        let (signal, handler) = (args.params[0].as_int(), args.params[1].as_long());
        // The VM uses them.
        if matches!(signal, libc::SIGFPE | libc::SIGILL | libc::SIGSEGV | libc::SIGQUIT) { return Ok(Slot::long(-1)); }
        if SHUTDOWN_SIGNALS.contains(&signal) {
            if flags().ReduceSignalUsage { return Ok(Slot::long(-1)); }
            if is_ignored(signal) { return Ok(Slot::long(1)); }
        }
        let handler = if handler == USER_HANDLER { user_handler as *const () as usize } else { handler as usize };
        Ok(Slot::long(install(signal, handler)))
    }

    /// `raise0(I)V` (JVM_RaiseSignal)
    pub(crate) fn nat_signal_raise0(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        let signal = args.params[0].as_int();
        let is_shutdown = SHUTDOWN_SIGNALS.contains(&signal);
        let has_no_handler = if flags().ReduceSignalUsage { is_shutdown || signal == libc::SIGQUIT } else { is_shutdown && is_ignored(signal) };
        // SAFETY: the signal goes to its handler.
        if !has_no_handler { unsafe { libc::raise(signal); } }
        Ok(Slot::NONE)
    }
}
