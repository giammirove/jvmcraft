//! sun.management.VMManagementImpl (VMManagementImpl.c, and jmm_* in services/management.cpp)

use std::sync::atomic::Ordering;

use color_eyre::eyre::Result;

use crate::native::native_args::NativeFn;
use crate::runtime::jvm::{vm, vm_direct, vm_mut, JavaThread};
use crate::runtime::thread_statistics::{MEASURES_ALLOCATION, MEASURES_CPU_TIME, MONITORS_CONTENTION};
use crate::runtime::types::Slot;

/// JMM_VERSION
const VERSION: &str = "4.0";

/// What Management::init says that the VM can do, by the fields of the class.
const OPTIONAL_SUPPORT: [(&str, bool); 8] = [
    ("compTimeMonitoringSupport", true),
    ("threadContentionMonitoringSupport", true),
    ("currentThreadCpuTimeSupport", cfg!(target_os = "linux")),
    ("otherThreadCpuTimeSupport", cfg!(target_os = "linux")),
    ("objectMonitorUsageSupport", true),
    ("synchronizerUsageSupport", true),
    ("threadAllocatedMemorySupport", true),
    ("remoteDiagnosticCommandsSupport", false),
];

impl JavaThread {
    pub(super) fn lookup_vm_management(name: &str) -> Option<NativeFn> {
        Some(match name {
            "getVersion0" => |jt, _, _, _, _| Ok(Slot::obj_ref(vm!(jt, heap).alloc_string(vm_mut!(jt, class_loader), VERSION)?)),
            "initOptionalSupportFields" => |jt, _, class, _, _| {
                let class = vm!(jt, class_loader).get_mut(class)?;
                for (field, is_supported) in OPTIONAL_SUPPORT { class.put_static_field(field, Slot::int(is_supported as i32))?; }
                Ok(Slot::NONE)
            },
            "isThreadContentionMonitoringEnabled" => |_, _, _, _, _| Ok(Slot::int(MONITORS_CONTENTION.load(Ordering::Relaxed) as i32)),
            "isThreadCpuTimeEnabled" => |_, _, _, _, _| Ok(Slot::int(MEASURES_CPU_TIME.load(Ordering::Relaxed) as i32)),
            "isThreadAllocatedMemoryEnabled" => |_, _, _, _, _| Ok(Slot::int(MEASURES_ALLOCATION.load(Ordering::Relaxed) as i32)),
            "getTotalClassCount" => |jt, _, _, _, _| Ok(Slot::long(vm!(jt, class_loader).instance_class_count() as i64)),
            // Classes aren't unloaded yet.
            "getUnloadedClassCount" => |_, _, _, _, _| Ok(Slot::long(0)),
            "getVerboseClass" => |_, _, _, _, _| Ok(Slot::int(crate::class_loader::loader::LOGS_LOADED_CLASSES.load(Ordering::Relaxed) as i32)),
            "getVerboseGC" => |jt, _, _, _, _| Ok(Slot::int(vm!(jt, heap).gc.trace as i32)),
            "getProcessId" => |_, _, _, _, _| Ok(Slot::int(std::process::id() as i32)),
            "getVmArguments0" => |jt, _, _, _, _| jt.string_array(crate::runtime::arguments::arguments().options()),
            "getStartupTime" => |_, _, _, _, _| Ok(Slot::long(crate::runtime::time::init_done_millis())),
            "getUptime0" => |_, _, _, _, _| Ok(Slot::long(crate::runtime::time::elapsed_millis() as i64)),
            "getAvailableProcessors" => JavaThread::nat_runtime_available_processors,
            #[cfg(jit)]
            "getTotalCompileTime" => |_, _, _, _, _| Ok(Slot::long(crate::compiler::broker::total_compilation_time().as_millis() as i64)),
            #[cfg(not(jit))]
            "getTotalCompileTime" => |_, _, _, _, _| Ok(Slot::long(0)),
            "getTotalThreadCount" => |jt, _, _, _, _| Ok(Slot::long(vm_direct!(jt, thread_registry).counts().started as i64)),
            "getLiveThreadCount" => |jt, _, _, _, _| Ok(Slot::int(vm_direct!(jt, thread_registry).counts().live as i32)),
            "getPeakThreadCount" => |jt, _, _, _, _| Ok(Slot::int(vm_direct!(jt, thread_registry).counts().peak as i32)),
            "getDaemonThreadCount" => |jt, _, _, _, _| Ok(Slot::int(vm_direct!(jt, thread_registry).counts().daemons as i32)),
            _ => return None,
        })
    }

    pub(super) fn lookup_class_loading(name: &str) -> Option<NativeFn> {
        (name == "setVerboseClass").then_some(|_, args, _, _, _| -> Result<Slot> {
            crate::class_loader::loader::LOGS_LOADED_CLASSES.store(args.params[0].as_int() != 0, Ordering::Relaxed);
            Ok(Slot::NONE)
        })
    }
}
