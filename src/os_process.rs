//! Processes of the operating system, for java.lang.Process and ProcessHandle: libjava's
//! childproc.c, ProcessImpl_md.c and ProcessHandleImpl_*.c without the Java part. All of it
//! runs in native code (`JavaThread::blocking_native`).

use std::ffi::{CStr, CString};
use std::io::{Error, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::ptr::null_mut;

/// What forkAndExec gets. A descriptor of -1 asks for a pipe.
pub(crate) struct Command {
    /// The program first.
    pub(crate) args: Vec<CString>,
    /// None: that of this process.
    pub(crate) env: Option<Vec<CString>>,
    pub(crate) dir: Option<CString>,
    pub(crate) fds: [i32; 3],
    pub(crate) redirect_error_stream: bool,
}

pub(crate) struct Child {
    pub(crate) pid: i32,
    /// Our ends of the pipes; -1 for a stream that isn't one.
    pub(crate) fds: [i32; 3],
}

const FAIL_FILENO: i32 = libc::STDERR_FILENO + 1;

fn pipe() -> Result<(OwnedFd, OwnedFd), Error> {
    let mut fds = [0; 2];
    // SAFETY: room for two descriptors, which belong to nobody else.
    unsafe {
        if libc::pipe(fds.as_mut_ptr()) < 0 { return Err(Error::last_os_error()); }
        Ok((OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])))
    }
}

/// forkAndExec. The error comes with what failed.
pub(crate) fn fork_and_exec(command: &Command) -> Result<Child, (&'static str, Error)> {
    let bad = |e| ("Bad file descriptor", e);
    // Of each stream, the child's end and ours.
    let mut pipes: [Option<(OwnedFd, OwnedFd)>; 3] = [None, None, None];
    for (i, p) in pipes.iter_mut().enumerate() {
        if command.fds[i] != -1 { continue; }
        let (read, write) = pipe().map_err(bad)?;
        *p = Some(if i == 0 { (read, write) } else { (write, read) });
    }
    let (fail_read, fail_write) = pipe().map_err(bad)?;

    // All that the child needs is made before: it may not allocate.
    let pointers = |strings: &[CString]| strings.iter().map(|s| s.as_ptr()).chain([std::ptr::null()]).collect::<Vec<_>>();
    let argv = pointers(&command.args);
    let envp = command.env.as_ref().map(|e| pointers(e));
    // execve_as_traditional_shell_script
    let candidates = match &envp { Some(_) => candidates(&command.args[0]), None => vec![] };
    let scripts: Vec<Vec<_>> = candidates.iter()
        .map(|file| [c"/bin/sh".as_ptr(), file.as_ptr()].into_iter().chain(argv[1..].iter().copied()).collect()).collect();
    let mut ours = vec![fail_read.as_raw_fd()];
    ours.extend(pipes.iter().flatten().map(|(_, ours)| ours.as_raw_fd()));
    let theirs: [i32; 3] = std::array::from_fn(|i| pipes[i].as_ref().map_or(command.fds[i], |(theirs, _)| theirs.as_raw_fd()));
    // SAFETY: sysconf has no conditions.
    let max_fds = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) } as i32;

    // SAFETY: the child only makes system calls, with what was prepared, and never returns.
    let pid = unsafe { libc::fork() };
    if pid == 0 {
        // childProcess
        unsafe {
            for fd in ours { libc::close(fd); }
            let ok = move_descriptor(theirs[0], libc::STDIN_FILENO)
                && move_descriptor(theirs[1], libc::STDOUT_FILENO)
                && if command.redirect_error_stream {
                    if command.fds[2] == -1 { libc::close(theirs[2]); }
                    dup2(libc::STDOUT_FILENO, libc::STDERR_FILENO)
                } else { move_descriptor(theirs[2], libc::STDERR_FILENO) }
                && move_descriptor(fail_write.as_raw_fd(), FAIL_FILENO);
            if ok {
                close_descriptors(max_fds);
                if command.dir.as_ref().is_none_or(|d| libc::chdir(d.as_ptr()) == 0) {
                    libc::fcntl(FAIL_FILENO, libc::F_SETFD, libc::FD_CLOEXEC);
                    match &envp {
                        None => { libc::execvp(argv[0], argv.as_ptr()); }
                        Some(envp) => execvpe(&candidates, &scripts, &argv, envp),
                    }
                }
            }
            // WhyCantJohnnyExec: the parent throws.
            let errno = crate::utils::errno();
            libc::write(if ok { FAIL_FILENO } else { fail_write.as_raw_fd() }, (&raw const errno).cast(), size_of::<i32>());
            libc::_exit(-1)
        }
    }
    if pid < 0 { return Err(("fork failed", Error::last_os_error())); }
    drop(fail_write);

    // The pipe is closed by a successful exec.
    let mut errno = vec![];
    match std::fs::File::from(fail_read).read_to_end(&mut errno) {
        Ok(0) => {}
        Ok(n) if n == size_of::<i32>() => {
            // SAFETY: our own child.
            unsafe { libc::waitpid(pid, null_mut(), 0); }
            return Err(("Exec failed", Error::from_raw_os_error(i32::from_ne_bytes(errno.try_into().expect("four bytes")))));
        }
        Ok(_) => return Err(("Read failed", Error::from_raw_os_error(0))),
        Err(e) => return Err(("Read failed", e)),
    }
    Ok(Child { pid, fds: pipes.map(|p| p.map_or(-1, |(_, ours)| std::os::fd::IntoRawFd::into_raw_fd(ours))) })
}

unsafe fn dup2(from: i32, to: i32) -> bool {
    loop {
        if unsafe { libc::dup2(from, to) } >= 0 { return true; }
        if crate::utils::errno() != libc::EINTR { return false; }
    }
}

/// moveDescriptor
unsafe fn move_descriptor(from: i32, to: i32) -> bool {
    from == to || unsafe { dup2(from, to) && libc::close(from) == 0 }
}

/// closeDescriptors: all after FAIL_FILENO.
unsafe fn close_descriptors(max_fds: i32) {
    #[cfg(target_os = "linux")]
    if unsafe { libc::syscall(libc::SYS_close_range, FAIL_FILENO + 1, u32::MAX, 0) } == 0 { return; }
    for fd in FAIL_FILENO + 1..max_fds { unsafe { libc::close(fd); } }
}

/// The files that JDK_execvpe tries: with this process's PATH, not that of the child.
fn candidates(file: &CStr) -> Vec<CString> {
    if file.is_empty() || file.to_bytes().contains(&b'/') { return vec![file.to_owned()]; }
    // effectivePath
    let path = std::env::var_os("PATH").map_or(b":/bin:/usr/bin".to_vec(), std::os::unix::ffi::OsStringExt::into_vec);
    path.split(|&c| c == b':').map(|dir| {
        let mut full = if dir.is_empty() { b".".to_vec() } else { dir.to_vec() };
        if full.last() != Some(&b'/') { full.push(b'/'); }
        full.extend(file.to_bytes());
        CString::new(full).expect("no zeros in between")
    }).collect()
}

/// JDK_execvpe with an environment. Returns with errno if none of the files can be executed.
unsafe fn execvpe(candidates: &[CString], scripts: &[Vec<*const libc::c_char>], argv: &[*const libc::c_char], envp: &[*const libc::c_char]) {
    let mut sticky = 0;
    for (file, script) in candidates.iter().zip(scripts) {
        unsafe {
            libc::execve(file.as_ptr(), argv.as_ptr(), envp.as_ptr());
            // execve_with_shell_fallback
            if crate::utils::errno() == libc::ENOEXEC { libc::execve(script[0], script.as_ptr(), envp.as_ptr()); }
        }
        match crate::utils::errno() {
            libc::EACCES => sticky = libc::EACCES,
            libc::ENOENT | libc::ENOTDIR | libc::ELOOP | libc::ESTALE | libc::ENODEV | libc::ETIMEDOUT | libc::ENAMETOOLONG => {}
            _ => return,
        }
    }
    if sticky != 0 { crate::utils::set_errno(sticky); }
}

/// waitForProcessExit0
pub(crate) fn wait_for_exit(pid: i32, reap_status: bool) -> i32 {
    const NOT_A_CHILD: i32 = -2;
    let mut status = 0;
    // SAFETY: a siginfo_t of zeros is valid.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    loop {
        let result = unsafe {
            if reap_status { libc::waitpid(pid, &mut status, 0) }
            else { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT) }
        };
        if result >= 0 { break; }
        match crate::utils::errno() { libc::ECHILD => return NOT_A_CHILD, libc::EINTR => {} _ => return -1 }
    }
    if !reap_status {
        #[cfg(not(target_family = "wasm"))]
        let status = unsafe { info.si_status() };
        // There are no children.
        #[cfg(target_family = "wasm")]
        let status = -1;
        return if matches!(info.si_code, libc::CLD_KILLED | libc::CLD_DUMPED) { 0x80 + status } else { status };
    }
    if libc::WIFEXITED(status) { libc::WEXITSTATUS(status) }
    else if libc::WIFSIGNALED(status) { 0x80 + libc::WTERMSIG(status) }
    else { status }
}

/// os_getParentPidAndTimings
pub(crate) struct Times {
    pub(crate) parent: i32,
    /// In nanoseconds.
    pub(crate) total: i64,
    /// In milliseconds since the epoch.
    pub(crate) start: i64,
}

/// What ProcessHandle.Info tells of a process, as far as it is known.
#[derive(Default)]
pub(crate) struct CommandLine {
    pub(crate) command: Option<Vec<u8>>,
    pub(crate) arguments: Option<Vec<Vec<u8>>>,
    pub(crate) command_line: Option<Vec<u8>>,
}

#[cfg(target_os = "linux")]
mod os {
    use super::{CommandLine, Times};
    use std::os::unix::ffi::OsStringExt;

    /// None if there is no such process.
    pub(crate) fn times(pid: i32) -> Option<Times> {
        let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
        // pid (command) state ppid ...: the command can be anything.
        let end = stat.iter().rposition(|&c| c == b')')?;
        let fields = String::from_utf8_lossy(&stat[end + 1..]).into_owned();
        let fields: Vec<&str> = fields.split_whitespace().collect();
        let field = |number: usize| fields.get(number - 3).and_then(|f| f.parse::<i64>().ok());
        let (Some(parent), Some(user), Some(system), Some(start)) = (field(4), field(14), field(15), field(22)) else {
            return Some(Times { parent: 0, total: 0, start: 0 });
        };
        // SAFETY: sysconf has no conditions.
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        Some(Times { parent: parent as i32, total: (user + system) * (1_000_000_000 / ticks), start: boot_time() + start * 1000 / ticks })
    }

    /// getBoottime, in milliseconds
    fn boot_time() -> i64 {
        static TIME: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
        *TIME.get_or_init(|| {
            let Ok(stat) = std::fs::read_to_string("/proc/stat") else { return -1 };
            stat.lines().find_map(|l| l.strip_prefix("btime ")?.trim().parse::<i64>().ok()).unwrap_or(0) * 1000
        })
    }

    pub(crate) fn pids() -> std::io::Result<Vec<i32>> {
        Ok(std::fs::read_dir("/proc")?.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).filter(|&pid| pid > 0).collect())
    }

    pub(crate) fn owner(pid: i32) -> Option<u32> {
        std::fs::metadata(format!("/proc/{pid}")).ok().map(|m| std::os::unix::fs::MetadataExt::uid(&m))
    }

    /// os_getCmdlineAndUserInfo
    pub(crate) fn command_line(pid: i32) -> CommandLine {
        let Ok(mut line) = std::fs::read(format!("/proc/{pid}/cmdline")) else { return CommandLine::default() };
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        line.truncate(page);
        let command = std::fs::read_link(format!("/proc/{pid}/exe")).ok().map(|p| p.into_os_string().into_vec());
        let truncated = line.len() == page && line[page - 1] != 0;
        let command_line = (!line.is_empty() && (command.is_none() || truncated))
            .then(|| line.iter().map(|&c| if c == 0 { b' ' } else { c }).collect());
        let mut strings: Vec<Vec<u8>> = vec![];
        if !truncated {
            let line = line.strip_suffix(b"\0").unwrap_or(&line);
            strings = line.split(|&c| c == 0).take_while(|s| !s.is_empty()).map(<[u8]>::to_vec).collect();
        }
        CommandLine { command, arguments: (!strings.is_empty()).then(|| strings.split_off(1)), command_line }
    }
}

#[cfg(target_os = "macos")]
mod os {
    use super::{CommandLine, Times};

    fn info(pid: i32) -> Option<libc::proc_taskallinfo> {
        // SAFETY: the buffer has the size that is given.
        unsafe {
            let mut info: libc::proc_taskallinfo = std::mem::zeroed();
            let size = size_of::<libc::proc_taskallinfo>() as i32;
            (libc::proc_pidinfo(pid, libc::PROC_PIDTASKALLINFO, 0, (&raw mut info).cast(), size) == size).then_some(info)
        }
    }

    pub(crate) fn times(pid: i32) -> Option<Times> {
        let info = info(pid)?;
        Some(Times {
            parent: info.pbsd.pbi_ppid as i32,
            total: (info.ptinfo.pti_total_user + info.ptinfo.pti_total_system) as i64,
            start: info.pbsd.pbi_start_tvsec as i64 * 1000 + info.pbsd.pbi_start_tvusec as i64 / 1000,
        })
    }

    pub(crate) fn pids() -> std::io::Result<Vec<i32>> {
        // SAFETY: as above.
        unsafe {
            let count = libc::proc_listallpids(std::ptr::null_mut(), 0);
            let mut pids = vec![0i32; count.max(0) as usize + 64];
            let count = libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * size_of::<i32>()) as i32);
            if count < 0 { return Err(std::io::Error::last_os_error()); }
            pids.truncate(count as usize);
            pids.retain(|&pid| pid > 0);
            Ok(pids)
        }
    }

    pub(crate) fn owner(pid: i32) -> Option<u32> { info(pid).map(|i| i.pbsd.pbi_uid) }

    pub(crate) fn command_line(pid: i32) -> CommandLine {
        let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: as above.
        let len = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
        path.truncate(len.max(0) as usize);
        CommandLine { command: (!path.is_empty()).then_some(path), ..CommandLine::default() }
    }
}

/// A page has one process, and no facts about it.
#[cfg(target_family = "wasm")]
mod os {
    use super::{CommandLine, Times};

    fn is_this(pid: i32) -> bool { pid == std::process::id() as i32 }

    pub(crate) fn times(pid: i32) -> Option<Times> { is_this(pid).then_some(Times { parent: 0, total: 0, start: 0 }) }
    pub(crate) fn pids() -> std::io::Result<Vec<i32>> { Ok(vec![std::process::id() as i32]) }
    pub(crate) fn owner(_pid: i32) -> Option<u32> { None }
    pub(crate) fn command_line(_pid: i32) -> CommandLine { CommandLine::default() }
}

pub(crate) use os::{command_line, pids, times};

/// unix_getUserInfo
pub(crate) fn user_name(pid: i32) -> Option<Vec<u8>> {
    let uid = os::owner(pid)?;
    let mut buffer = vec![0 as libc::c_char; 16 << 10];
    let mut found = null_mut();
    // SAFETY: a passwd of zeros is valid, and the buffer has the size that is given.
    unsafe {
        let mut entry: libc::passwd = std::mem::zeroed();
        while libc::getpwuid_r(uid, &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut found) == libc::EINTR {}
        if found.is_null() || entry.pw_name.is_null() { return None; }
        Some(CStr::from_ptr(entry.pw_name).to_bytes().to_vec()).filter(|name| !name.is_empty())
    }
}
