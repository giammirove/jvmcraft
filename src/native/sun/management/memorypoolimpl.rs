//! sun.management.MemoryPoolImpl (MemoryPoolImpl.c)

use color_eyre::eyre::Result;

use crate::native::native_args::{NativeArgs, NativeFn};
use crate::runtime::jvm::{vm, vm_mut, JavaThread};
use crate::runtime::memory_service::{self as service, usages, Kind, MemoryUsage, MANAGERS, POOLS};
use crate::runtime::types::Slot;

impl JavaThread {
    pub(super) fn lookup_memory_pool(name: &str) -> Option<NativeFn> {
        Some(match name {
            "getMemoryManagers0" => |jt, args, _, _, _| {
                let (pool, _) = jt.pool_and_usage(args)?;
                let managers: Vec<_> = (0..MANAGERS.len()).filter(|&manager| MANAGERS[manager].pools.contains(&pool)).collect();
                jt.memory_managers(&managers)
            },
            "getUsage0" => |jt, args, _, _, _| {
                let (_, usage) = jt.pool_and_usage(args)?;
                jt.memory_usage_object(usage)
            },
            "getPeakUsage0" => |jt, args, _, _, _| {
                let (pool, usage) = jt.pool_and_usage(args)?;
                jt.memory_usage_object(service::peak_usage(pool, usage))
            },
            "resetPeakUsage0" => |jt, args, _, _, _| {
                let (pool, usage) = jt.pool_and_usage(args)?;
                service::reset_peak_usage(pool, usage);
                Ok(Slot::NONE)
            },
            "getCollectionUsage0" => |jt, args, _, _, _| {
                let (pool, usage) = jt.pool_and_usage(args)?;
                service::collection_usage(pool, usage).map_or(Ok(Slot::NULL), |usage| jt.memory_usage_object(usage))
            },
            "setUsageThreshold0" => |jt, args, _, _, _| jt.set_pool_threshold(args, Kind::Usage),
            "setCollectionThreshold0" => |jt, args, _, _, _| jt.set_pool_threshold(args, Kind::Collection),
            "setPoolUsageSensor" => |jt, args, _, _, _| jt.set_pool_sensor(args, Kind::Usage),
            "setPoolCollectionSensor" => |jt, args, _, _, _| jt.set_pool_sensor(args, Kind::Collection),
            _ => return None,
        })
    }

    fn pool_and_usage(&mut self, args: &NativeArgs) -> Result<(usize, MemoryUsage)> {
        let pool = self.bean_index(args.recv().as_ref(), POOLS.map(|pool| pool.name))?;
        Ok((pool, usages(vm_mut!(self, heap).pool_usage())[pool]))
    }

    fn set_pool_threshold(&mut self, args: &NativeArgs, kind: Kind) -> Result<Slot> {
        let threshold = args.params[1].as_long();
        if threshold < 0 { return Err(self.throw_exception_msg("java/lang/IllegalArgumentException", "Invalid threshold value").into()); }
        let (pool, usage) = self.pool_and_usage(args)?;
        service::set_threshold(pool, kind, threshold, usage);
        Ok(Slot::NONE)
    }

    fn set_pool_sensor(&mut self, args: &NativeArgs, kind: Kind) -> Result<Slot> {
        let (pool, _) = self.pool_and_usage(args)?;
        let sensor = vm!(self, heap).new_vm_global(args.params[0].as_ref());
        if let Some(old) = service::set_sensor(pool, kind, sensor) { vm!(self, heap).release_vm_global(old); }
        Ok(Slot::NONE)
    }
}
