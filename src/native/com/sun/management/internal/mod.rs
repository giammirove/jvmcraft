mod flag;
mod garbagecollectorextimpl;
#[cfg(target_os = "linux")]
mod operatingsystemimpl;

use crate::native::native_args::NativeFn;
use crate::runtime::jvm::JavaThread;

impl JavaThread {
    pub(crate) fn lookup_management_extensions(class: &str, name: &str) -> Option<NativeFn> {
        match class.strip_prefix("com/sun/management/internal/")? {
            "Flag" => Self::lookup_flag(name),
            "GarbageCollectorExtImpl" => Self::lookup_garbage_collector_extension(name),
            "GcInfoBuilder" => Self::lookup_gc_info_builder(name),
            #[cfg(target_os = "linux")]
            "OperatingSystemImpl" => Self::lookup_operating_system(name),
            _ => None,
        }
    }
}
