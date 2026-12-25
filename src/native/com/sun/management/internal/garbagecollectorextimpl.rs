//! com.sun.management.internal.GarbageCollectorExtImpl and GcInfoBuilder (GarbageCollectorExtImpl.c, GcInfoBuilder.c)

use color_eyre::eyre::Result;

use crate::native::native_args::{NativeArgs, NativeFn};
use crate::runtime::jvm::{vm, vm_mut, JavaThread};
use crate::runtime::memory_service::{self as service, GcStat};
use crate::runtime::types::{ElemType, Slot};
use crate::utils::ju4;

const GC_INFO: &str = "com/sun/management/GcInfo";
/// GCMemoryManager::num_gc_threads
const THREADS: i32 = 1;

impl JavaThread {
    pub(super) fn lookup_garbage_collector_extension(name: &str) -> Option<NativeFn> {
        (name == "setNotificationEnabled").then_some(|jt, args, _, _, _| {
            let collector = jt.collector_of_argument(args)?;
            service::enable_notifications(collector, args.params[1].as_int() != 0);
            Ok(Slot::NONE)
        })
    }

    pub(super) fn lookup_gc_info_builder(name: &str) -> Option<NativeFn> {
        Some(match name {
            // jmm_GetGCExtAttributeInfo: all have one.
            "getNumGcExtAttributes" => |jt, args, _, _, _| jt.collector_of_argument(args).map(|_| Slot::int(1)),
            "fillGcAttributeInfo" => |jt, args, _, _, _| {
                jt.collector_of_argument(args)?;
                let heap = vm!(jt, heap);
                let [name, description] = ["GcThreadCount", "Number of GC threads"].map(|text| heap.alloc_string(vm_mut!(jt, class_loader), text));
                heap.get_array_view(args.params[2].as_ref())?.set(0, Slot::obj_ref(name?))?;
                heap.get_array_view(args.params[3].as_ref())?.set(0, Slot::int('I' as i32))?;
                heap.get_array_view(args.params[4].as_ref())?.set(0, Slot::obj_ref(description?))?;
                Ok(Slot::NONE)
            },
            "getLastGcInfo0" => |jt, args, _, _, _| {
                let collector = jt.collector_of_argument(args)?;
                let Some(stat) = service::last_collection(collector) else { return Ok(Slot::NULL) };
                let builder = jt.gc_root(args.recv().as_ref());
                let [values, before, after] = [2, 4, 5].map(|i| jt.gc_root(args.params[i].as_ref()));
                jt.fill_memory_usages(Slot::obj_ref(before.get()), &stat.before)?;
                jt.fill_memory_usages(Slot::obj_ref(after.get()), &stat.after)?;
                let threads = jt.box_value(Slot::int(THREADS), ElemType::Int)?;
                vm!(jt, heap).get_array_view(values.get())?.set(0, threads)?;
                jt.new_gc_info(builder.get(), &stat, before.get(), after.get(), values.get())
            },
            _ => return None,
        })
    }

    fn collector_of_argument(&mut self, args: &NativeArgs) -> Result<usize> {
        let bean = args.params[0].as_ref();
        if bean == 0 { return Err(self.throw_exception_msg("java/lang/NullPointerException", "Invalid GarbageCollectorMXBean").into()); }
        self.collector_of(bean)
    }

    /// createGcInfo in gcNotifier.cpp
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) fn gc_info(&mut self, builder: ju4, stat: &GcStat) -> Result<Slot> {
        let builder = self.gc_root(builder);
        let before = self.memory_usage_array(&stat.before)?;
        let before = self.gc_root(before.as_ref());
        let after = self.memory_usage_array(&stat.after)?;
        let after = self.gc_root(after.as_ref());
        let threads = self.box_value(Slot::int(THREADS), ElemType::Int)?;
        let values = vm!(self, heap).alloc_array("java/lang/Object", vec![threads], 1)?;
        self.new_gc_info(builder.get(), stat, before.get(), after.get(), values)
    }

    fn new_gc_info(&mut self, builder: ju4, stat: &GcStat, before: ju4, after: ju4, values: ju4) -> Result<Slot> {
        let [builder, before, after, values] = [builder, before, after, values].map(|object| self.gc_root(object));
        let info = self.new_instance(GC_INFO)?;
        let info = self.gc_root(info);
        self.call_and_resolve_method(GC_INFO, "<init>",
            "(Lcom/sun/management/internal/GcInfoBuilder;JJJ[Ljava/lang/management/MemoryUsage;[Ljava/lang/management/MemoryUsage;[Ljava/lang/Object;)V",
            &[Slot::obj_ref(info.get()), Slot::obj_ref(builder.get()), Slot::long(stat.index), Slot::long(stat.start), Slot::long(stat.end),
              Slot::obj_ref(before.get()), Slot::obj_ref(after.get()), Slot::obj_ref(values.get())])?;
        self.check_pending()?;
        Ok(Slot::obj_ref(info.get()))
    }
}
