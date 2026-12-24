//! java.lang.ProcessImpl and ProcessHandleImpl (libjava's ProcessImpl_md.c and
//! ProcessHandleImpl_unix.c), on top of `os_process`.

use std::ffi::CString;

use color_eyre::eyre::Result;

use crate::native::native_args::NativeArgs;
use crate::os_process::{self, Command};
use crate::runtime::jvm::{vm, vm_mut, JavaThread};
use crate::runtime::types::Slot;
use crate::utils::ju4;

type Native = fn(&mut JavaThread, &NativeArgs, &str, &str, &str) -> Result<Slot>;

impl JavaThread {
    pub(crate) fn lookup_process(class: &str, name: &str) -> Option<Native> {
        Some(match (class, name) {
            ("java/lang/ProcessImpl", "init") => |_, _, _, _, _| { reset_sigchld(); Ok(Slot::NONE) },
            ("java/lang/ProcessImpl", "forkAndExec") => |jt, args, _, _, _| jt.fork_and_exec(args),
            ("java/lang/ProcessHandleImpl", "initNative") => |_, _, _, _, _| Ok(Slot::NONE),
            // Its initIDs only looks up fields.
            ("java/lang/ProcessHandleImpl$Info", "initIDs") => |_, _, _, _, _| Ok(Slot::NONE),
            ("java/lang/ProcessHandleImpl$Info", "info0") => |jt, args, _, _, _| jt.process_info(args),
            ("java/lang/ProcessHandleImpl", "getCurrentPid0") => |_, _, _, _, _| Ok(Slot::long(std::process::id() as i64)),
            ("java/lang/ProcessHandleImpl", "isAlive0") => |jt, args, _, _, _| Ok(Slot::long(jt.process_start(args.params[0].as_long() as i32))),
            ("java/lang/ProcessHandleImpl", "parent0") => |jt, args, _, _, _| Ok(Slot::long(jt.parent_process(args) as i64)),
            ("java/lang/ProcessHandleImpl", "destroy0") => |jt, args, _, _, _| Ok(Slot::int(jt.destroy_process(args) as i32)),
            ("java/lang/ProcessHandleImpl", "waitForProcessExit0") => |jt, args, _, _, _| {
                let (pid, reap_status) = (args.params[0].as_long() as i32, args.params[1].as_int() != 0);
                let code = jt.blocking_native(true, || os_process::wait_for_exit(pid, reap_status));
                jt.unwind_if_shut_down();
                Ok(Slot::int(code))
            },
            ("java/lang/ProcessHandleImpl", "getProcessPids0") => |jt, args, _, _, _| jt.process_children(args),
            _ => return None,
        })
    }

    /// The strings of a block, each of which ends with 0.
    fn string_block(&mut self, block: ju4, count: i32) -> Result<Vec<CString>> {
        let bytes = vm!(self, heap).get_array_view(block)?.bytes().to_vec();
        Ok(bytes.split(|&b| b == 0).take(count.max(0) as usize).map(|s| CString::new(s).expect("no zeros")).collect())
    }

    /// forkAndExec
    fn fork_and_exec(&mut self, args: &NativeArgs) -> Result<Slot> {
        let object = |i: usize| args.params[i].as_ref();
        let (program, std_fds) = (self.non_null_ref(object(2))?, self.non_null_ref(object(8))?);
        let mut argv = self.string_block(program, 1)?;
        if object(3) != 0 { argv.extend(self.string_block(object(3), args.params[4].as_int())?); }
        let env = if object(5) == 0 { None } else { Some(self.string_block(object(5), args.params[6].as_int())?) };
        let dir = if object(7) == 0 { None } else { self.string_block(object(7), 1)?.pop() };
        let fds = vm!(self, heap).get_array_view(std_fds)?;
        let fds = [fds.get(0)?.as_int(), fds.get(1)?.as_int(), fds.get(2)?.as_int()];
        let command = Command { args: argv, env, dir, fds, redirect_error_stream: args.params[9].as_int() != 0 };

        let std_fds = self.gc_root(std_fds);
        match self.blocking_native(true, || os_process::fork_and_exec(&command)) {
            Ok(child) => {
                let fds = vm!(self, heap).get_array_view(std_fds.get())?;
                for (i, fd) in child.fds.into_iter().enumerate() { fds.set(i, Slot::int(fd))?; }
                Ok(Slot::int(child.pid))
            }
            Err((what, e)) => {
                // throwIOException
                let errno = e.raw_os_error().unwrap_or(0);
                let detail = if errno == 0 { "none".to_string() } else { crate::utils::error_string(errno) };
                Err(self.alloc_exception_msg("java/io/IOException", &format!("{what}, error: {errno} ({detail}) ")).into())
            }
        }
    }

    /// isAlive0: the start time, or -1 if there is no such process.
    fn process_start(&mut self, pid: i32) -> i64 { self.blocking_native(false, || os_process::times(pid)).map_or(-1, |t| t.start) }

    /// parent0
    fn parent_process(&mut self, args: &NativeArgs) -> i32 {
        let (pid, start) = (args.params[0].as_long() as i32, args.params[1].as_long());
        // SAFETY: getppid has no conditions.
        if pid == std::process::id() as i32 { return unsafe { libc::getppid() }; }
        match self.blocking_native(false, || os_process::times(pid)) {
            Some(t) if t.start == start || t.start == 0 || start == 0 => t.parent,
            _ => -1,
        }
    }

    /// destroy0: not another process that has got the same pid.
    fn destroy_process(&mut self, args: &NativeArgs) -> bool {
        let (pid, expected) = (args.params[0].as_long() as i32, args.params[1].as_long());
        let signal = if args.params[2].as_int() != 0 { libc::SIGKILL } else { libc::SIGTERM };
        let start = self.process_start(pid);
        // SAFETY: the process that the program wants to end.
        (start == expected || start == 0 || expected == 0) && unsafe { libc::kill(pid, signal) } == 0
    }

    /// getProcessPids0: all processes, or the children of one, as far as they fit. Returns how
    /// many there are.
    fn process_children(&mut self, args: &NativeArgs) -> Result<Slot> {
        let parent = args.params[0].as_long() as i32;
        let arrays = [args.params[1].as_ref(), args.params[2].as_ref(), args.params[3].as_ref()];
        let len = vm!(self, heap).get_array_view(self.non_null_ref(arrays[0])?)?.len();
        for &array in &arrays[1..] {
            if array != 0 && vm!(self, heap).get_array_view(array)?.len() != len {
                return Err(self.alloc_exception_msg("java/lang/IllegalArgumentException", "array sizes not equal").into());
            }
        }
        let arrays = arrays.map(|a| self.gc_root(a));
        let found = self.blocking_native(false, || os_process::pids().map(|pids| pids.into_iter()
            .filter_map(|pid| os_process::times(pid).map(|t| (pid, t)))
            .filter(|(_, t)| parent == 0 || t.parent == parent).collect::<Vec<_>>()));
        let Ok(found) = found else { return Err(self.alloc_exception_msg("java/lang/RuntimeException", "Unable to open /proc").into()) };
        for (i, (pid, times)) in found.iter().take(len).enumerate() {
            for (array, value) in arrays.iter().zip([*pid as i64, times.parent as i64, times.start]) {
                if array.get() != 0 { vm!(self, heap).get_array_view(array.get())?.set(i, Slot::long(value))?; }
            }
        }
        Ok(Slot::int(found.len() as i32))
    }

    /// info0
    fn process_info(&mut self, args: &NativeArgs) -> Result<Slot> {
        let pid = args.params[0].as_long() as i32;
        let info = self.gc_root(args.recv().as_ref());
        let (times, user, line) = self.blocking_native(false, || (os_process::times(pid), os_process::user_name(pid), os_process::command_line(pid)));
        let heap = vm!(self, heap);
        let object = heap.get_obj_view(info.get())?;
        if let Some(times) = times {
            object.put_field("totalTime", Slot::long(times.total))?;
            object.put_field("startTime", Slot::long(times.start))?;
        }
        let mut string = |bytes: &[u8]| -> Result<Slot> {
            Ok(Slot::obj_ref(heap.new_string(vm_mut!(self, class_loader), &String::from_utf8_lossy(bytes).encode_utf16().collect::<Vec<_>>())?))
        };
        if let Some(user) = user { object.put_field("user", string(&user)?)?; }
        if let Some(command) = line.command { object.put_field("command", string(&command)?)?; }
        if let Some(line) = line.command_line { object.put_field("commandLine", string(&line)?)?; }
        if let Some(arguments) = line.arguments {
            let strings = arguments.iter().map(|a| string(a)).collect::<Result<Vec<_>>>()?;
            let len = strings.len();
            let array = heap.alloc_array("java/lang/String", strings, len)?;
            object.put_field("arguments", Slot::obj_ref(array))?;
        }
        Ok(Slot::NONE)
    }
}

/// setSIGCHLDHandler: children are only waited for if SIGCHLD isn't ignored, which this
/// process may have inherited.
fn reset_sigchld() {
    // SAFETY: the default action, for a signal that nobody here handles.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = libc::SIG_DFL;
        action.sa_flags = libc::SA_NOCLDSTOP | libc::SA_RESTART;
        libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut());
    }
}
