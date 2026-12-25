//! Console_md.c

use color_eyre::eyre::Result;

use crate::native::native_args::NativeFn;
use crate::runtime::jvm::JavaThread;
use crate::runtime::types::Slot;

impl JavaThread {
    pub(crate) fn lookup_java_io_console(name: &str) -> Option<NativeFn> {
        (name == "istty").then_some(|_, _, _, _, _| -> Result<Slot> {
            // SAFETY: isatty takes any number.
            Ok(Slot::int([libc::STDIN_FILENO, libc::STDOUT_FILENO].into_iter().all(|fd| unsafe { libc::isatty(fd) } != 0) as i32))
        })
    }
}
