//! What java.lang.management asks the VM for (libmanagement, and jmm_* in HotSpot's services/management.cpp)

mod garbagecollectorimpl;
mod memoryimpl;
mod memorypoolimpl;
mod threadimpl;
mod vmmanagementimpl;

use color_eyre::eyre::{eyre, Result};

use crate::native::native_args::NativeFn;
use crate::runtime::jvm::{vm, JavaThread};
use crate::utils::ju4;

impl JavaThread {
    pub(crate) fn lookup_management(class: &str, name: &str) -> Option<NativeFn> {
        match class.strip_prefix("sun/management/")? {
            "ThreadImpl" => Self::lookup_thread_impl(name),
            "VMManagementImpl" => Self::lookup_vm_management(name),
            "ClassLoadingImpl" => Self::lookup_class_loading(name),
            "MemoryImpl" => Self::lookup_memory(name),
            "MemoryManagerImpl" => Self::lookup_memory_manager(name),
            "MemoryPoolImpl" => Self::lookup_memory_pool(name),
            "GarbageCollectorImpl" => Self::lookup_garbage_collector(name),
            _ => None,
        }
    }

    /// The field `name` of a bean, which says which one it is.
    fn bean_index<const N: usize>(&mut self, bean: ju4, names: [&str; N]) -> Result<usize> {
        let heap = vm!(self, heap);
        let name = heap.get_string(heap.get_obj_view(bean)?.get_field("name")?.as_ref())?;
        names.iter().position(|&n| n == name).ok_or_else(|| eyre!("no memory manager or pool {name}"))
    }
}
