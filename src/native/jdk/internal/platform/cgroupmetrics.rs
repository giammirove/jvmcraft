//! jdk.internal.platform.CgroupMetrics (CgroupMetrics.c)

use crate::native::native_args::NativeFn;
use crate::runtime::arguments::flags;
use crate::runtime::jvm::JavaThread;
use crate::runtime::os_container;
use crate::runtime::types::Slot;

impl JavaThread {
    pub(crate) fn lookup_cgroup_metrics(class: &str, name: &str) -> Option<NativeFn> {
        if class != "jdk/internal/platform/CgroupMetrics" { return None; }
        Some(match name {
            "isUseContainerSupport" => |_, _, _, _, _| Ok(Slot::int(flags().UseContainerSupport as i32)),
            "isContainerized0" => |_, _, _, _, _| Ok(Slot::int(os_container::is_containerized() as i32)),
            "getTotalMemorySize0" => |_, _, _, _, _| Ok(Slot::long(crate::runtime::gc::memory_of_host() as i64)),
            "getTotalSwapSize0" => |_, _, _, _, _| {
                // SAFETY: zeros are valid, and there is room for them.
                let total = unsafe {
                    let mut info: libc::sysinfo = std::mem::zeroed();
                    if libc::sysinfo(&mut info) < 0 { 0 } else { info.totalswap as i64 * info.mem_unit as i64 }
                };
                Ok(Slot::long(total))
            },
            _ => return None,
        })
    }
}
