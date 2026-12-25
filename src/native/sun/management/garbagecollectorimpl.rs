//! sun.management.GarbageCollectorImpl (GarbageCollectorImpl.c)

use color_eyre::eyre::Result;

use crate::native::native_args::NativeFn;
use crate::runtime::jvm::{vm, JavaThread};
use crate::runtime::memory_service::{FIRST_COLLECTOR, MANAGERS};
use crate::runtime::types::Slot;
use crate::utils::ju4;

impl JavaThread {
    /// Which collector a GarbageCollectorMXBean is: 0 for young collections, 1 for full ones.
    pub(crate) fn collector_of(&mut self, bean: ju4) -> Result<usize> {
        self.bean_index(bean, [MANAGERS[FIRST_COLLECTOR].name, MANAGERS[FIRST_COLLECTOR + 1].name])
    }

    pub(super) fn lookup_garbage_collector(name: &str) -> Option<NativeFn> {
        Some(match name {
            "getCollectionCount" => |jt, args, _, _, _| {
                let is_full = jt.collector_of(args.recv().as_ref())? == 1;
                let gc = &vm!(jt, heap).gc;
                Ok(Slot::long(if is_full { gc.full_count } else { gc.gc_count - gc.full_count } as i64))
            },
            "getCollectionTime" => |jt, args, _, _, _| {
                let collector = jt.collector_of(args.recv().as_ref())?;
                Ok(Slot::long(vm!(jt, heap).gc.times[collector].as_millis() as i64))
            },
            _ => return None,
        })
    }
}
