//! What the VM does when memory runs out (utilities/debug.cpp and vmError.cpp).

use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use super::arguments::{flags, print_to_tty};
use super::jvm::JavaThread;

impl JavaThread {
    /// report_java_out_of_memory: only the first error counts.
    pub(crate) fn report_java_out_of_memory(&mut self, message: &str) {
        static IS_REPORTED: AtomicBool = AtomicBool::new(false);
        if IS_REPORTED.swap(true, Ordering::AcqRel) { return; }
        let flags = flags();
        if !flags.OnOutOfMemoryError.is_empty() {
            self.at_safepoint(|_| run_out_of_memory_commands(message, &flags.OnOutOfMemoryError.join("\n")));
        }
        if flags.ExitOnOutOfMemoryError {
            print_to_tty(&format!("Terminating due to java.lang.OutOfMemoryError: {message}\n"));
            // SAFETY: it ends the process, without shutdown hooks.
            unsafe { libc::_exit(3) }
        }
    }
}

/// VM_ReportJavaOutOfMemory::doit
fn run_out_of_memory_commands(message: &str, commands: &str) {
    print_to_tty(&format!("#\n# java.lang.OutOfMemoryError: {message}\n# -XX:OnOutOfMemoryError=\"{commands}\"\n"));
    // next_OnError_command
    for command in commands.split([';', '\n']).map(|command| command.trim_start_matches(' ')).filter(|command| !command.is_empty()) {
        let command = expand_process_id(command);
        let shell = if cfg!(target_os = "linux") { "/bin/sh -c " } else { "" };
        print_to_tty(&format!("#   Executing {shell}\"{command}\"...\n"));
        if let Err(e) = Command::new("/bin/sh").args(["-c", &command]).status() { print_to_tty(&format!("os::fork_and_exec failed: {e}\n")); }
    }
}

/// Arguments::copy_expand_pid: %p is the process, and %% a %.
fn expand_process_id(text: &str) -> String {
    let mut parts = text.split("%%");
    let expand = |part: &str| part.replace("%p", &std::process::id().to_string());
    let first = parts.next().map(expand).unwrap_or_default();
    parts.fold(first, |text, part| text + "%" + &expand(part))
}

#[cfg(test)]
mod tests {
    #[test]
    fn expands_the_process_id() {
        assert_eq!(super::expand_process_id("a%%p %p%"), format!("a%p {}%", std::process::id()));
    }
}
