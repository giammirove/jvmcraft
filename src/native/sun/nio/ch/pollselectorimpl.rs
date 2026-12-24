//! PollSelectorImpl.c

use color_eyre::eyre::Result;

use super::IOS_INTERRUPTED;
use crate::native::native_args::NativeArgs;
use crate::runtime::jvm::JavaThread;
use crate::runtime::types::Slot;
use crate::utils::errno;

impl JavaThread {
    /// `poll(JII)I`
    pub(crate) fn nat_poll_selector_impl_poll(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        let (files, count, timeout) = (args.params[0].as_long() as *mut libc::pollfd, args.params[1].as_int(), args.params[2].as_int());
        // SAFETY: an array of the selector, which waits for this.
        match self.blocking_native(true, || unsafe { libc::poll(files, count as libc::nfds_t, timeout) }) {
            -1 if errno() == libc::EINTR => Ok(Slot::int(IOS_INTERRUPTED)),
            -1 => Err(self.io_exception(errno(), "poll failed")),
            ready => Ok(Slot::int(ready)),
        }
    }
}
