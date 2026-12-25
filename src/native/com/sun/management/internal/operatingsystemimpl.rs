//! com.sun.management.internal.OperatingSystemImpl (OperatingSystemImpl.c, UnixOperatingSystem.c)

use std::sync::{LazyLock, Mutex};

use color_eyre::eyre::Result;

use crate::native::native_args::{NativeArgs, NativeFn};
use crate::runtime::jvm::JavaThread;
use crate::runtime::types::Slot;

const NANOS_PER_SECOND: i64 = 1_000_000_000;

#[derive(Clone, Copy, Default)]
struct Ticks { used: u64, used_kernel: u64, total: u64 }

/// What the last call saw: a load is that since then.
struct Counters { jvm: Ticks, cpu: Ticks, cpus: Vec<Ticks> }

/// perfInit
static COUNTERS: LazyLock<Mutex<Counters>> = LazyLock::new(|| {
    // Those that are offline can be turned on later.
    let count = sysconf(libc::_SC_NPROCESSORS_CONF).max(1) as usize;
    Mutex::new(Counters {
        jvm: jvm_ticks().unwrap_or_default(),
        cpu: total_ticks(None).unwrap_or_default(),
        cpus: (0..count).map(|cpu| total_ticks(Some(cpu)).unwrap_or_default()).collect(),
    })
});

fn sysconf(name: i32) -> i64 {
    // SAFETY: it has no conditions.
    unsafe { libc::sysconf(name) }
}

/// get_totalticks: of one processor, or of all.
fn total_ticks(cpu: Option<usize>) -> Option<Ticks> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let line = stat.lines().nth(cpu.map_or(0, |cpu| cpu + 1))?;
    if !line.starts_with("cpu") { return None; }
    let mut values = line.split_ascii_whitespace().skip(1).map_while(|value| value.parse::<u64>().ok());
    let [user, nice, system, idle] = [values.next()?, values.next()?, values.next()?, values.next()?];
    let [io_wait, irq, soft_irq] = std::array::from_fn(|_| values.next().unwrap_or(0));
    Some(Ticks { used: user + nice, used_kernel: system + irq + soft_irq, total: user + nice + system + idle + io_wait + irq + soft_irq })
}

/// A field of /proc/self/stat, counted from the state of the process, which follows its name.
fn process_stat<const N: usize>(fields: [usize; N]) -> Option<[u64; N]> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let values: Vec<&str> = stat[stat.rfind(')')? + 1..].split_ascii_whitespace().collect();
    let mut result = [0; N];
    for (value, field) in result.iter_mut().zip(fields) { *value = values.get(field)?.parse().ok()?; }
    Some(result)
}

/// get_jvmticks
fn jvm_ticks() -> Option<Ticks> {
    let [used, used_kernel] = process_stat([11, 12])?;
    Some(Ticks { used, used_kernel, total: total_ticks(None)?.total })
}

/// get_cpuload_internal: for programs and for the kernel.
fn load_since(last: &mut Ticks, now: Option<Ticks>) -> Option<(f64, f64)> {
    let now = now?;
    let before = std::mem::replace(last, now);
    let user = now.used.saturating_sub(before.used);
    let kernel = now.used_kernel.saturating_sub(before.used_kernel);
    let total = now.total.saturating_sub(before.total);
    if total == 0 { return Some((0.0, 0.0)); }
    let total = total.max(user + kernel) as f64;
    Some((user as f64 / total, kernel as f64 / total))
}

/// get_cpu_load
fn cpu_load(cpu: Option<usize>) -> f64 {
    let counters = &mut *COUNTERS.lock().unwrap();
    let last = match cpu {
        None => &mut counters.cpu,
        Some(cpu) => match counters.cpus.get_mut(cpu) { Some(last) => last, None => return -1.0 },
    };
    load_since(last, total_ticks(cpu)).map_or(-1.0, |(user, kernel)| (user + kernel).min(1.0))
}

fn swap_space() -> Option<(i64, i64)> {
    // SAFETY: zeros are a valid sysinfo, and it is written to.
    let mut info: libc::sysinfo = unsafe { std::mem::zeroed() };
    if unsafe { libc::sysinfo(&mut info) } != 0 { return None; }
    let unit = info.mem_unit as i64;
    Some((info.totalswap as i64 * unit, info.freeswap as i64 * unit))
}

/// Without the one that reads the folder.
fn open_files() -> Option<i64> {
    let names = std::fs::read_dir("/proc/self/fd").ok()?;
    Some(names.count() as i64 - 1)
}

fn max_files() -> Option<i64> {
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: room for the limits.
    (unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } == 0).then_some(limit.rlim_cur as i64)
}

fn process_cpu_time() -> Option<i64> {
    let per_second = sysconf(libc::_SC_CLK_TCK);
    if per_second == -1 { return None; }
    // SAFETY: zeros are a valid tms, and it is written to.
    let mut time: libc::tms = unsafe { std::mem::zeroed() };
    unsafe { libc::times(&mut time); }
    Some((time.tms_utime + time.tms_stime) * (NANOS_PER_SECOND / per_second))
}

fn host_cpu_ticks() -> i64 {
    let per_second = sysconf(libc::_SC_CLK_TCK);
    let mut counters = COUNTERS.lock().unwrap();
    let Some(now) = total_ticks(None) else { return -1 };
    counters.cpu = now;
    now.total as i64 * (NANOS_PER_SECOND / per_second)
}

impl JavaThread {
    pub(super) fn lookup_operating_system(name: &str) -> Option<NativeFn> {
        Some(match name {
            "initialize0" => |_, _, _, _, _| Ok(Slot::NONE),
            "getCommittedVirtualMemorySize0" => |jt, _, _, _, _| jt.or_internal_error(process_stat([20]).map(|[size]| size as i64), "Unable to get virtual memory usage"),
            "getFreeMemorySize0" => |_, _, _, _, _| Ok(Slot::long(sysconf(libc::_SC_AVPHYS_PAGES) * sysconf(libc::_SC_PAGESIZE))),
            "getTotalMemorySize0" => |_, _, _, _, _| Ok(Slot::long(sysconf(libc::_SC_PHYS_PAGES) * sysconf(libc::_SC_PAGESIZE))),
            "getFreeSwapSpaceSize0" => |jt, _, _, _, _| jt.or_internal_error(swap_space().map(|(_, free)| free), "sysinfo failed to get swap size"),
            "getTotalSwapSpaceSize0" => |jt, _, _, _, _| jt.or_internal_error(swap_space().map(|(total, _)| total), "sysinfo failed to get swap size"),
            "getOpenFileDescriptorCount0" => |jt, _, _, _, _| jt.or_internal_error(open_files(), "Unable to open directory /proc/self/fd"),
            "getMaxFileDescriptorCount0" => |jt, _, _, _, _| jt.or_internal_error(max_files(), "getrlimit failed"),
            "getProcessCpuTime0" => |jt, _, _, _, _| jt.or_internal_error(process_cpu_time(), "sysconf failed - not able to get clock tick"),
            "getProcessCpuLoad0" => |_, _, _, _, _| {
                Ok(Slot::double(load_since(&mut COUNTERS.lock().unwrap().jvm, jvm_ticks()).map_or(-1.0, |(user, kernel)| user + kernel)))
            },
            "getCpuLoad0" => |_, _, _, _, _| Ok(Slot::double(cpu_load(None))),
            "getSingleCpuLoad0" => |_, args: &NativeArgs, _, _, _| Ok(Slot::double(usize::try_from(args.params[0].as_int()).map_or(-1.0, |cpu| cpu_load(Some(cpu))))),
            "getHostConfiguredCpuCount0" => |_, _, _, _, _| Ok(Slot::int(COUNTERS.lock().unwrap().cpus.len() as i32)),
            "getHostOnlineCpuCount0" => |_, _, _, _, _| Ok(Slot::int(sysconf(libc::_SC_NPROCESSORS_ONLN).max(1) as i32)),
            "getHostTotalCpuTicks0" => |_, _, _, _, _| Ok(Slot::long(host_cpu_ticks())),
            _ => return None,
        })
    }

    fn or_internal_error(&mut self, value: Option<i64>, message: &str) -> Result<Slot> {
        value.map(Slot::long).ok_or_else(|| self.throw_exception_msg("java/lang/InternalError", message).into())
    }
}
