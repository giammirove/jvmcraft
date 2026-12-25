//! sun.management.MemoryImpl and MemoryManagerImpl (MemoryImpl.c, MemoryManagerImpl.c)

use color_eyre::eyre::Result;

use crate::native::native_args::NativeFn;
use crate::runtime::jvm::{vm, vm_mut, JavaThread};
use crate::runtime::memory_service::{non_heap_usage, MemoryUsage, Usages, MANAGERS, POOLS};
use crate::runtime::types::Slot;

const FACTORY: &str = "sun/management/ManagementFactoryHelper";
const COLLECTOR_FACTORY: &str = "com/sun/management/internal/GarbageCollectorExtImpl";
const MANAGER: &str = "java/lang/management/MemoryManagerMXBean";
const POOL: &str = "java/lang/management/MemoryPoolMXBean";
const USAGE: &str = "java/lang/management/MemoryUsage";

impl JavaThread {
    pub(super) fn lookup_memory(name: &str) -> Option<NativeFn> {
        Some(match name {
            "getMemoryManagers0" => |jt, _, _, _, _| jt.memory_managers(&std::array::from_fn::<_, { MANAGERS.len() }, _>(|manager| manager)),
            "getMemoryPools0" => |jt, _, _, _, _| jt.memory_pools(&std::array::from_fn::<_, { POOLS.len() }, _>(|pool| pool)),
            "getMemoryUsage0" => |jt, args, _, _, _| {
                let usage = if args.params[0].as_int() != 0 { jt.heap_usage() } else { all_non_heap_usage() };
                jt.memory_usage_object(usage)
            },
            "setVerboseGC" => |_, args, _, _, _| { crate::runtime::unified_logging::set_gc_verbose(args.params[0].as_int() != 0); Ok(Slot::NONE) },
            _ => return None,
        })
    }

    pub(super) fn lookup_memory_manager(name: &str) -> Option<NativeFn> {
        (name == "getMemoryPools0").then_some(|jt, args, _, _, _| {
            let manager = jt.bean_index(args.recv().as_ref(), MANAGERS.map(|manager| manager.name))?;
            jt.memory_pools(MANAGERS[manager].pools)
        })
    }

    /// CollectedHeap::memory_usage
    fn heap_usage(&mut self) -> MemoryUsage {
        let (used, committed) = vm_mut!(self, heap).memory_usage();
        let max = crate::runtime::gc::gc_threshold();
        MemoryUsage { init: crate::runtime::gc::initial_heap_size(max) as i64, used: used as i64, committed: committed as i64, max: vm_mut!(self, heap).max_capacity() as i64 }
    }

    /// MemoryService::create_MemoryUsage_obj
    pub(crate) fn memory_usage_object(&mut self, usage: MemoryUsage) -> Result<Slot> {
        let object = self.new_instance(USAGE)?;
        let object = vm!(self, heap).get_obj_view(object)?;
        for (field, value) in [("init", usage.init), ("used", usage.used), ("committed", usage.committed), ("max", usage.max)] { object.put_field(field, Slot::long(value))?; }
        Ok(Slot::obj_ref(object.obj_ref))
    }

    /// An array for all pools.
    pub(crate) fn memory_usage_array(&mut self, usages: &Usages) -> Result<Slot> {
        self.init_class(USAGE)?;
        let array = vm!(self, heap).alloc_array(USAGE, vec![Slot::NULL; usages.len()], usages.len())?;
        let array = self.gc_root(array);
        self.fill_memory_usages(Slot::obj_ref(array.get()), usages)?;
        Ok(Slot::obj_ref(array.get()))
    }

    /// `array` has room for all pools.
    pub(crate) fn fill_memory_usages(&mut self, array: Slot, usages: &Usages) -> Result<()> {
        let array = self.gc_root(array.as_ref());
        for (pool, &usage) in usages.iter().enumerate() {
            let usage = self.memory_usage_object(usage)?;
            vm!(self, heap).get_array_view(array.get())?.set(pool, usage)?;
        }
        Ok(())
    }

    pub(super) fn memory_managers(&mut self, which: &[usize]) -> Result<Slot> { self.memory_beans(0, MANAGER, which) }
    fn memory_pools(&mut self, which: &[usize]) -> Result<Slot> { self.memory_beans(1, POOL, which) }

    /// An array of some of the managers (0) or pools (1). Each is only made once.
    fn memory_beans(&mut self, kind: usize, class: &str, which: &[usize]) -> Result<Slot> {
        if vm!(self, memory_beans).get().is_none() {
            let mut beans = [vec![], vec![]];
            for manager in &MANAGERS {
                // MemoryManager::get_memory_manager_instance
                let name = Slot::obj_ref(vm!(self, heap).alloc_string(vm_mut!(self, class_loader), manager.name)?);
                let bean = if manager.collector.is_some() {
                    // The module jdk.management may be missing.
                    let factory = if vm_mut!(self, class_loader).get(COLLECTOR_FACTORY).is_ok() { COLLECTOR_FACTORY } else { FACTORY };
                    self.call_and_resolve_method_unbox(factory, "createGarbageCollector",
                        "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/management/GarbageCollectorMXBean;", &[name, Slot::NULL])?
                } else {
                    self.call_and_resolve_method_unbox(FACTORY, "createMemoryManager", "(Ljava/lang/String;)Ljava/lang/management/MemoryManagerMXBean;", &[name])?
                };
                if self.has_pending() { return Ok(Slot::NONE); }
                beans[0].push(vm!(self, heap).new_vm_global(bean.as_ref()));
            }
            for pool in &POOLS {
                // MemoryPool::get_memory_pool_instance. -1: a threshold isn't supported.
                let threshold = |is_supported: bool| Slot::long(is_supported as i64 - 1);
                let name = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), pool.name)?;
                let bean = self.call_and_resolve_method_unbox(FACTORY, "createMemoryPool", "(Ljava/lang/String;ZJJ)Ljava/lang/management/MemoryPoolMXBean;",
                    &[Slot::obj_ref(name), Slot::int(pool.is_heap as i32), threshold(pool.has_usage_threshold), threshold(pool.is_heap)])?;
                if self.has_pending() { return Ok(Slot::NONE); }
                beans[1].push(vm!(self, heap).new_vm_global(bean.as_ref()));
            }
            // Another thread may have been faster.
            if let Err(beans) = vm!(self, memory_beans).set(beans) {
                for bean in beans.into_iter().flatten() { vm!(self, heap).release_vm_global(bean); }
            }
        }
        let beans = &vm!(self, memory_beans).get().expect("just made")[kind];
        let array = vm!(self, heap).alloc_array(class, vec![Slot::NULL; which.len()], which.len())?;
        let elements = vm!(self, heap).get_array_view(array)?;
        for (i, &bean) in which.iter().enumerate() { elements.set(i, Slot::obj_ref(vm!(self, heap).vm_global(beans[bean])))?; }
        Ok(Slot::obj_ref(array))
    }
}

/// jmm_GetMemoryUsage: the sum of the pools. Undefined where one of them is.
fn all_non_heap_usage() -> MemoryUsage {
    let sum = |a: i64, b: i64| if a < 0 || b < 0 { -1 } else { a + b };
    (0..POOLS.len()).filter(|&pool| !POOLS[pool].is_heap).map(non_heap_usage).fold(MemoryUsage::default(), |all, usage| MemoryUsage {
        init: sum(all.init, usage.init),
        used: all.used + usage.used,
        committed: all.committed + usage.committed,
        max: sum(all.max, usage.max),
    })
}
