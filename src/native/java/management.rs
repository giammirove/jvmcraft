//! The memory managers and pools of java.lang.management (HotSpot's services/management.cpp,
//! memoryService.cpp, memoryManager.cpp and memoryPool.cpp), as with the Serial collector.
//! Those of the code cache and of metaspace are missing.

use color_eyre::eyre::{eyre, Result};

use crate::native::native_args::NativeArgs;
use crate::runtime::jvm::{vm, vm_mut, JavaThread};
use crate::runtime::types::Slot;
use crate::utils::ju4;

type Native = fn(&mut JavaThread, &NativeArgs, &str, &str, &str) -> Result<Slot>;

const FACTORY: &str = "sun/management/ManagementFactoryHelper";
const COLLECTOR_FACTORY: &str = "com/sun/management/internal/GarbageCollectorExtImpl";
const MANAGER: &str = "java/lang/management/MemoryManagerMXBean";
const POOL: &str = "java/lang/management/MemoryPoolMXBean";

/// Names, and the pools that each manages.
const MANAGERS: [(&str, &[usize]); 2] = [("Copy", &[0, 1]), ("MarkSweepCompact", &[0, 1, 2])];
/// Names, and if they support a threshold for their usage. All have one for that after a collection.
const POOLS: [(&str, bool); 3] = [("Eden Space", false), ("Survivor Space", false), ("Tenured Gen", true)];

impl JavaThread {
    pub(crate) fn lookup_management(class: &str, name: &str) -> Option<Native> {
        Some(match (class, name) {
            ("sun/management/MemoryImpl", "getMemoryManagers0") => |jt, _, _, _, _| jt.memory_beans(0, MANAGER, &[0, 1]),
            ("sun/management/MemoryImpl", "getMemoryPools0") => |jt, _, _, _, _| jt.memory_beans(1, POOL, &[0, 1, 2]),
            ("sun/management/MemoryManagerImpl", "getMemoryPools0") => |jt, args, _, _, _| {
                let manager = jt.bean_index(args.recv().as_ref(), MANAGERS.map(|m| m.0))?;
                jt.memory_beans(1, POOL, MANAGERS[manager].1)
            },
            ("sun/management/MemoryPoolImpl", "getMemoryManagers0") => |jt, args, _, _, _| {
                let pool = jt.bean_index(args.recv().as_ref(), POOLS.map(|p| p.0))?;
                let managers: Vec<_> = (0..MANAGERS.len()).filter(|&m| MANAGERS[m].1.contains(&pool)).collect();
                jt.memory_beans(0, MANAGER, &managers)
            },
            ("sun/management/MemoryPoolImpl", "getUsage0") => |jt, args, _, _, _| {
                let pool = jt.bean_index(args.recv().as_ref(), POOLS.map(|p| p.0))?;
                let usage = vm_mut!(jt, heap).pool_usage()[pool];
                let object = jt.new_instance("java/lang/management/MemoryUsage")?;
                let object = vm!(jt, heap).get_obj_view(object)?;
                for (field, value) in ["init", "used", "committed", "max"].into_iter().zip(usage) { object.put_field(field, Slot::long(value as i64))?; }
                Ok(Slot::obj_ref(object.obj_ref))
            },
            ("sun/management/GarbageCollectorImpl", "getCollectionCount") => |jt, args, _, _, _| {
                let is_full = jt.bean_index(args.recv().as_ref(), MANAGERS.map(|m| m.0))? == 1;
                let gc = &vm!(jt, heap).gc;
                Ok(Slot::long(if is_full { gc.full_count } else { gc.gc_count - gc.full_count } as i64))
            },
            ("sun/management/GarbageCollectorImpl", "getCollectionTime") => |jt, args, _, _, _| {
                let manager = jt.bean_index(args.recv().as_ref(), MANAGERS.map(|m| m.0))?;
                Ok(Slot::long(vm!(jt, heap).gc.times[manager].as_millis() as i64))
            },
            _ => return None,
        })
    }

    fn bean_index<const N: usize>(&mut self, bean: ju4, names: [&str; N]) -> Result<usize> {
        let heap = vm!(self, heap);
        let name = heap.get_string(heap.get_obj_view(bean)?.get_field("name")?.as_ref())?;
        names.iter().position(|&n| n == name).ok_or_else(|| eyre!("no memory manager or pool {name}"))
    }

    /// An array of some of the managers (0) or pools (1). Each is only made once.
    fn memory_beans(&mut self, kind: usize, class: &str, which: &[usize]) -> Result<Slot> {
        if vm!(self, memory_beans).get().is_none() {
            let mut beans = [vec![], vec![]];
            for (name, _) in MANAGERS {
                let name = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), name)?;
                let bean = self.call_and_resolve_method_unbox(COLLECTOR_FACTORY, "createGarbageCollector",
                    "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/management/GarbageCollectorMXBean;", &[Slot::obj_ref(name), Slot::NULL])?;
                if self.has_pending() { return Ok(Slot::NONE); }
                beans[0].push(vm!(self, heap).new_vm_global(bean.as_ref()));
            }
            for (name, has_threshold) in POOLS {
                let name = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), name)?;
                // -1: not supported.
                let bean = self.call_and_resolve_method_unbox(FACTORY, "createMemoryPool", "(Ljava/lang/String;ZJJ)Ljava/lang/management/MemoryPoolMXBean;",
                    &[Slot::obj_ref(name), Slot::int(1), Slot::long(has_threshold as i64 - 1), Slot::long(0)])?;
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
