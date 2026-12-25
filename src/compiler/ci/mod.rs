//! What a compiler sees of the VM (HotSpot's share/ci).

pub(crate) mod block_list;
pub(crate) mod bytecode_stream;
pub(crate) mod call_site;
pub(crate) mod constant_pool;
pub(crate) mod handler_table;
pub(crate) mod intrinsics;
pub(crate) mod liveness;
pub(crate) mod objects;
pub(crate) mod signature;

use crate::class_loader::class_file::ClassFile;
use crate::class_loader::loader::ClassLoader;
use crate::class_loader::methods::MethodInfo;
use crate::compiler::Bailout;
use crate::runtime::oopmap::cp_adapter::analyze_method;
use crate::runtime::safepoint::{HeapAccess, WorldLock};
use dashmap::DashSet;
use objects::ObjectConstants;
use std::sync::Arc;

/// Why a constant of the class can't be used.
#[derive(Debug, PartialEq)]
pub(crate) enum Unavailable {
    /// The interpreter resolves it, or throws an error: deoptimize there.
    Unresolved,
    /// The compiler can't do it.
    Unsupported(Bailout),
}
impl From<Bailout> for Unavailable {
    fn from(reason: Bailout) -> Self { Unavailable::Unsupported(reason) }
}

/// ciMethod::has_balanced_monitors: each `monitorexit` is for the last `monitorenter`, so it can't throw.
pub(crate) fn has_balanced_monitors(holder: &ClassFile, method: &MethodInfo) -> bool {
    *method.compilation.balanced_monitors.get_or_init(|| {
        let has_monitors = |code: &[u8]| bytecode_stream::BytecodeStream::new(code).any(|b| matches!(b.op, 0xc2 | 0xc3));
        !method.get_code().is_some_and(|c| has_monitors(c.get_code_vec())) || analyze_method(holder, method).is_some_and(|a| a.monitor_safe)
    })
}

/// The loaded classes (ciEnv). Compiler threads look, but never load, link or
/// initialize anything.
pub(crate) struct Ci {
    loader: *const ClassLoader,
    /// Names of the classes whose initialization failed.
    erroneous: *const DashSet<String>,
    world: Arc<WorldLock>,
    pub(crate) objects: ObjectConstants,
}

// SAFETY: compiler threads end before the VM goes (CompileBroker::drop), and use
// only what may be read while Java threads run.
unsafe impl Send for Ci {}
unsafe impl Sync for Ci {}

impl Ci {
    pub(crate) fn new(loader: &ClassLoader, erroneous: &DashSet<String>, world: Arc<WorldLock>) -> Self {
        Ci { loader, erroneous, world, objects: ObjectConstants::default() }
    }

    /// While it is held no collection moves objects. For a short time only.
    pub(crate) fn heap_access(&self) -> HeapAccess { self.world.acquire_nested() }

    #[cfg(target_family = "wasm")]
    pub(crate) fn poll_word(&self) -> usize { self.world.poll().word().as_ptr() as usize }

    /// A class by its internal name, if it is loaded. It stays as long as the VM.
    pub(crate) fn loaded_class(&self, name: &str) -> Option<&ClassFile> {
        // SAFETY: as above.
        unsafe { &*self.loader }.find_loaded_class(name)
    }

    /// What a call of MethodHandle.linkToNative calls: `class` is MethodHandle.
    pub(crate) fn link_to_native(&self, class: &ClassFile, descriptor: &str) -> *const MethodInfo {
        let signature = crate::native::java::lang::invoke::methodhandle::basic_type_signature(descriptor, true);
        // SAFETY: as above.
        unsafe { &*self.loader }.method_handle_intrinsic_of(class, "linkToNative", &signature, true)
    }

    /// Whether code may use a class without initializing it first.
    pub(crate) fn is_initialized(&self, class: &ClassFile) -> bool {
        // SAFETY: as above.
        class.is_fully_initialized() && !unsafe { &*self.erroneous }.contains(class.get_name())
    }
}
