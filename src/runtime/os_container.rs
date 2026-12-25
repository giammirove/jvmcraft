//! The limits that control groups set for a container (HotSpot's osContainer_linux.cpp and cgroup*Subsystem_linux.cpp)

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::arguments::flags;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Container { is_containerized: bool, memory_limit: Option<usize>, processors: Option<usize> }

static CONTAINER: LazyLock<Container> = LazyLock::new(|| if flags().UseContainerSupport { Container::detect().unwrap_or_default() } else { Container::default() });

/// OSContainer::is_containerized
pub(crate) fn is_containerized() -> bool { CONTAINER.is_containerized }

/// OSContainer::memory_limit_in_bytes, if it is below what the computer has.
pub(crate) fn memory_limit() -> Option<usize> { CONTAINER.memory_limit }

/// os::active_processor_count
pub(crate) fn active_processor_count() -> usize {
    // User has overridden the number of active processors
    let given = crate::runtime::arguments::flags().ActiveProcessorCount;
    if given > 0 { return given as usize; }
    let host = processors_of_host();
    CONTAINER.processors.map_or(host, |limit| limit.min(host))
}

/// os::Linux::active_processor_count: those that the process may use.
fn processors_of_host() -> usize {
    // SAFETY: zeros are an empty set, and there is room for it.
    let count = unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(0, size_of::<libc::cpu_set_t>(), &mut set) == 0 { libc::CPU_COUNT(&set) as i64 } else { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) }
    };
    count.max(1) as usize
}

/// A line of /proc/self/mountinfo for control groups.
struct Mount<'a> { root: &'a str, at: &'a str, is_read_only: bool, is_v2: bool, controllers: Vec<&'a str> }

impl<'a> Mount<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let (mount, file_system) = line.split_once(" - ")?;
        let mount: Vec<&str> = mount.split(' ').collect();
        let mut file_system = file_system.split(' ');
        let is_v2 = match file_system.next()? { "cgroup2" => true, "cgroup" => false, _ => return None };
        Some(Mount {
            root: mount.get(3)?,
            at: mount.get(4)?,
            is_read_only: mount.get(5)?.split(',').any(|option| option == "ro"),
            is_v2,
            controllers: file_system.nth(1)?.split(',').collect(),
        })
    }

    /// The directories of the group and of those above it, each of which can have a limit
    /// (CgroupController::set_subsystem_path, CgroupUtil::adjust_controller).
    fn groups(&self, group: &str) -> Vec<PathBuf> {
        let top = Path::new(self.at);
        let below = if group == self.root { "" } else { group.strip_prefix(self.root).filter(|_| self.root != "/").unwrap_or(group) };
        let own = top.join(below.trim_start_matches('/'));
        own.ancestors().take_while(|directory| directory.starts_with(top)).filter(|directory| directory.is_dir()).map(Path::to_owned).collect()
    }
}

/// The lowest of the limits.
fn lowest(groups: &[PathBuf], limit: impl Fn(&Path) -> Option<usize>) -> Option<usize> { groups.iter().filter_map(|group| limit(group)).min() }

fn number(file: PathBuf) -> Option<i64> { std::fs::read_to_string(file).ok()?.trim().parse().ok() }

/// CgroupUtil::processor_count
fn processors(quota: i64, period: i64) -> Option<usize> { (quota > -1 && period > 0).then(|| (quota as usize).div_ceil(period as usize).max(1)) }

impl Container {
    /// CgroupSubsystemFactory::create and OSContainer::init
    fn detect() -> Option<Self> {
        let mounts = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
        let groups = std::fs::read_to_string("/proc/self/cgroup").ok()?;
        let mounts: Vec<Mount> = mounts.lines().filter_map(Mount::parse).collect();
        let controller = |name: &str| mounts.iter().find(|mount| !mount.is_v2 && mount.controllers.contains(&name));
        let host = super::gc::memory_of_host();
        let below_host = |limit: i64| usize::try_from(limit).ok().filter(|&limit| limit > 0 && limit < host);

        let (is_read_only, memory_limit, processors) = if let (Some(memory), Some(cpu)) = (controller("memory"), controller("cpu")) {
            let group_of = |name: &str| groups.lines().find_map(|line| {
                let mut fields = line.splitn(3, ':').skip(1);
                fields.next()?.split(',').any(|controller| controller == name).then(|| fields.next())?
            });
            let limit = lowest(&memory.groups(group_of("memory")?), |group| below_host(number(group.join("memory.limit_in_bytes"))?));
            let processors = lowest(&cpu.groups(group_of("cpu")?), |group| processors(number(group.join("cpu.cfs_quota_us"))?, number(group.join("cpu.cfs_period_us"))?));
            let all = [Some(memory), Some(cpu), controller("cpuset"), controller("cpuacct")];
            (all.into_iter().all(|mount| mount.is_some_and(|mount| mount.is_read_only)), limit, processors)
        } else {
            let mount = mounts.iter().find(|mount| mount.is_v2)?;
            let groups = mount.groups(groups.lines().find_map(|line| line.strip_prefix("0::"))?);
            // "max" is no limit, and no number.
            let limit = lowest(&groups, |group| below_host(number(group.join("memory.max"))?));
            let processors = lowest(&groups, |group| {
                let limit = std::fs::read_to_string(group.join("cpu.max")).ok()?;
                let (quota, period) = limit.trim().split_once(' ')?;
                processors(quota.parse().ok()?, period.parse().ok()?)
            });
            (mount.is_read_only, limit, processors)
        };
        let has_limit = memory_limit.is_some() || processors.is_some_and(|count| count < processors_of_host());
        Some(Container { is_containerized: is_read_only || has_limit, memory_limit, processors })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mounts() {
        let v2 = Mount::parse("48 46 0:31 / /sys/fs/cgroup ro,nosuid,relatime shared:7 - cgroup2 cgroup2 rw,nsdelegate").unwrap();
        assert!(v2.is_v2 && v2.is_read_only && v2.root == "/" && v2.at == "/sys/fs/cgroup");
        let v1 = Mount::parse("40 32 0:35 /docker/1 /sys/fs/cgroup/cpu,cpuacct rw,nosuid - cgroup cgroup rw,cpu,cpuacct").unwrap();
        assert!(!v1.is_v2 && !v1.is_read_only && v1.controllers.contains(&"cpuacct"));
        assert!(Mount::parse("22 1 0:20 / /proc rw - proc proc rw").is_none());
    }

    #[test]
    fn test_processors() {
        assert_eq!([processors(150_000, 100_000), processors(1000, 100_000), processors(-1, 100_000)], [Some(2), Some(1), None]);
    }
}
