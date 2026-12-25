//! Descriptor-driven native argument marshalling for every built-in native.
//!
//! Mirrors HotSpot's `SignatureHandlerLibrary` /
//! `InterpreterRuntime::prepare_native_call` pattern: the dispatcher walks the
//! method descriptor exactly once, pops the caller's operand-stack slots into
//! typed args, and hands them to the native handler. The handler never
//! touches the operand stack itself, so the entire class of bugs around
//! "did this static-native pop a non-existent receiver?" and "did this
//! instance-native forget to pop `this`?" simply cannot exist.
//!
//! ## Linking (HotSpot NativeLookup / Method::native_function)
//!
//! Every built-in native is its own handler function (`NativeFn`). A native
//! method is linked once per call site: `JavaThread::lookup_native` selects
//! the handler from (class, name, descriptor) and the site caches it in a
//! `NativeLink`; later calls go straight to the function. The selection
//! patterns live in `lookup_builtin_native` (which delegates whole classes
//! to per-class lookups).
//!
//! ## When writing a new handler
//!
//! Add a `nat_*` function and its pattern in `lookup_builtin_native`:
//! ```ignore
//! fn nat_name_method_name(&mut self, args: &NativeArgs, class_name: &str, name: &str, descriptor: &str)
//!     -> Result<Slot> {
//!     // ... use args.params[i] / args.this() ...
//!     Ok(Slot::obj_ref(some_ref))
//! }
//! ```
//! The handler never calls `pop_stack` / `push_stack`.

use crate::runtime::compressed_oops::NarrowOop;
use color_eyre::eyre::{eyre, Result};
use std::sync::Mutex;
use std::sync::OnceLock;

use crate::runtime::{
    jvm::*,
    types::Slot,
};
use crate::utils::ju4;

/// Stubbed natives are tagged with `// STUB(category): rationale` directly
/// above their pattern in `lookup_builtin_native`, and the handler body
/// calls `self.stub_warn_once("class/Name", "method")` which records the
/// call here and emits a `warn!` the first time the (class, method) pair
/// fires.
///
/// Categories used today:
///   - `jfr`     Flight Recorder — no recording machinery.
///   - `jni`     JNI surface — partial / null returns.
///   - `partial` Implemented but not byte-for-byte HotSpot-equivalent.
///   - `notimpl` Pure no-op; placeholder until a real impl lands.
fn stub_log_registry() -> &'static Mutex<std::collections::HashSet<String>> {
    static REGISTRY: OnceLock<Mutex<std::collections::HashSet<String>>> =
        OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

impl JavaThread {
    /// Emit a `warn!` the first time a given stubbed native is called.
    /// Subsequent calls are silent. Idempotent across threads.
    pub(crate) fn stub_warn_once(&self, class_name: &str, method_name: &str) {
        let key = format!("{}.{}", class_name, method_name);
        let mut set = stub_log_registry().lock().unwrap();
        if set.insert(key.clone()) {
            log::warn!("[STUB] {} called — see // STUB(...) tag in native_args.rs", key);
        }
    }
}

// JFR Type-id assignment. Mirrors HotSpot's per-Klass monotonic counter
// (jfrTraceId.cpp:next_class_id), shifted left to leave low bits free —
// matches the (counter << TRACE_ID_SHIFT) | EPOCH_CLEARED_BITS shape so
// downstream code that masks low bits sees zero there.
// NOTE: the former `jfr_type_id_registry` / `jfr_configuration_registry` global
// side tables (keyed by the Class-mirror oop ADDRESS, and never rehashed on GC)
// were a latent moving-GC bug: under a copying collector that reuses addresses,
// a stale key silently aliases a different live class. That per-class data now
// lives ON the ClassFile (jfr_type_id / jfr_config_ref), 1:1 with HotSpot's
// JfrTraceIdExtension on the Klass.
// Only the by-NAME id map remains below — it is keyed by a String, not an oop,
// so it has no address-stability hazard.

/// The SINGLE JFR type-id counter shared by BOTH id sources — the by-Class ids
/// (ClassFile::jfr_type_id_or_assign) and the by-name ids (jfr_type_id_for_name).
/// JFR keys its one `TypeLibrary.types` map by these ids, so the two sources MUST
/// draw from the same space: two separate counters both starting at 1 handed out
/// identical ids (65536 to the first class AND the first named type), so a
/// name-registered built-in type (e.g. the "java.lang.Class" type, which has a
/// `classLoader` field) aliased a distinct annotation class → JFR looked up
/// `classLoader` as a method on the annotation proxy → NoSuchMethodException →
/// `InternalError: Could not locate method classLoader in annotation $ProxyN`
/// (worldgen ChunkGenerationEvent.<clinit>). One counter → globally-unique ids.
pub(crate) fn jfr_next_type_id() -> i64 {
    static COUNTER: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    n << 16
}

pub(crate) fn jfr_type_id_for_name(name: &str) -> i64 {
    static NAME_REGISTRY: OnceLock<Mutex<std::collections::HashMap<String, i64>>> = OnceLock::new();
    let reg = NAME_REGISTRY.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    let mut reg = reg.lock().unwrap();
    *reg.entry(name.to_string()).or_insert_with(jfr_next_type_id)
}


// sun/nio/ch/UnixDispatcher's `preCloseFD` static. Mirrors the C `static int`
// in libnio/ch/UnixDispatcher.c: written once by init(), read by preClose0().
fn unix_dispatcher_preclose_cell() -> &'static std::sync::atomic::AtomicI32 {
    static FD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
    &FD
}

pub(crate) fn unix_dispatcher_set_preclose_fd(fd: i32) {
    unix_dispatcher_preclose_cell().store(fd, std::sync::atomic::Ordering::Release);
}

pub(crate) fn unix_dispatcher_preclose_fd() -> i32 {
    unix_dispatcher_preclose_cell().load(std::sync::atomic::Ordering::Acquire)
}

/// Receiver + descriptor-typed args for a native call.
///
/// Cat-2 values (long / double) occupy ONE entry in `params`; the dispatcher
/// has already collapsed the two operand-stack slots into a single Slot. The
/// receiver is always `Some(_)` for instance natives (invokevirtual /
/// invokespecial / invokeinterface) and `None` for static natives
/// (invokestatic). The handler therefore never needs to know the invoke kind.
#[derive(Debug, Clone)]
pub struct NativeArgs {
    /// Receiver object reference (instance natives) or None (static natives).
    /// Use `as_ref()` to read; 0 == null.
    pub receiver: Option<ju4>,

    /// Parameters in declaration order. `params.len()` matches the descriptor
    /// parameter count, NOT the operand-stack slot count.
    pub params: smallvec::SmallVec<[Slot; 6]>,
}

impl NativeArgs {
    /// Convenience accessor for the receiver as a non-null ref. Errors with
    /// `NullPointerException` if the receiver is null or static.
    /// The receiver as a slot (`Slot::NULL` for a static native).
    #[inline(always)]
    pub fn recv(&self) -> Slot {
        Slot::obj_ref(self.receiver.unwrap_or(0))
    }

    pub fn this(&self) -> Result<ju4> {
        match self.receiver {
            Some(r) if r != 0 => Ok(r),
            _ => Err(eyre!("NullPointerException")),
        }
    }
}

/// A linked native (HotSpot `Method::native_function`). The dispatcher pops
/// the arguments per the descriptor before the call (the signature handler)
/// and pushes the returned value per the return type after it (the result
/// handler); the handler never touches the operand stack. Void natives, and
/// natives that leave a pending exception, return `Slot::NONE`.
pub type NativeFn = fn(&mut JavaThread, &NativeArgs, &str, &str, &str) -> Result<Slot>;

/// A signature-polymorphic method-handle invoker (HotSpot's method-handle
/// intrinsics: MethodHandle.invokeBasic / invokeExact / invoke / linkTo*,
/// VarHandle access modes). Not a linked native: the argument shape comes
/// from the call site's descriptor, so it works on the caller's operand
/// stack directly.
pub type IntrinsicFn = fn(&mut JavaThread, &str, &str, &str) -> Result<Option<Slot>>;

/// Result of linking a native method (HotSpot NativeLookup::lookup).
#[derive(Clone, Copy)]
pub enum NativeEntry {
    Native(NativeFn),
    Intrinsic(IntrinsicFn),
    /// Bound through a System.load'ed library (dlsym on each call), else a
    /// built-in.
    Jni,
}

/// A native method's parameter layout, computed once from its descriptor
/// (HotSpot: the signature fingerprint its signature handler is built from).
/// `wide` has bit i set when parameter i is a long/double (two stack slots).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeSignature {
    wide: [u64; 4],
    nparams: u8,
    /// Operand-stack slots taken by the parameters (receiver excluded).
    nslots: u16,
    /// Return descriptor char: b'V', b'J', b'D', b'I', b'L', ...
    ret: u8,
}

impl NativeSignature {
    /// One SignatureIterator pass over a method descriptor. A descriptor
    /// has at most 255 parameter slots (JVMS 4.3.3), so `wide` covers it.
    pub fn parse(descriptor: &str) -> Self {
        let b = descriptor.as_bytes();
        let mut sig = NativeSignature { wide: [0; 4], nparams: 0, nslots: 0, ret: b'V' };
        let mut i = 1; // past '('
        while i < b.len() && b[i] != b')' {
            let n = sig.nparams as usize;
            if b[i] == b'J' || b[i] == b'D' {
                sig.wide[n >> 6] |= 1 << (n & 63);
                sig.nslots += 2;
            } else {
                sig.nslots += 1;
            }
            while b[i] == b'[' { i += 1; }
            if b[i] == b'L' {
                while b[i] != b';' { i += 1; }
            }
            i += 1;
            sig.nparams += 1;
        }
        if i + 1 < b.len() { sig.ret = b[i + 1]; }
        sig
    }

    #[inline(always)]
    fn is_wide(&self, i: usize) -> bool { self.wide[i >> 6] & (1 << (i & 63)) != 0 }

    #[inline(always)]
    pub fn ret(&self) -> u8 { self.ret }
}

/// A linked native: the selected handler plus its precomputed signature.
#[derive(Clone, Debug)]
pub struct LinkedNative {
    pub entry: NativeEntry,
    pub sig: NativeSignature,
    /// Class, name and descriptor, in the frame-name pool (VM lifetime).
    pub method: [*const str; 3],
    /// What a call through JNI needs, once there was one.
    pub(crate) jni: std::sync::OnceLock<JniSignature>,
    /// ACC_SYNCHRONIZED, once there was a call.
    pub(crate) is_synchronized: std::sync::OnceLock<bool>,
}

/// The types of a function for JNI, and the class that it gets if it is static.
#[derive(Clone, Debug)]
pub(crate) struct JniSignature {
    /// The first characters of the descriptors, with those of the environment and of the class or
    /// receiver, and at last that of the result.
    pub(crate) types: Box<[u8]>,
    pub(crate) class: *const crate::class_loader::class_file::ClassFile,
}

// SAFETY: `method` points to immutable strings that are never freed, and classes stay.
unsafe impl Send for LinkedNative {}
unsafe impl Sync for LinkedNative {}

/// A native method being called, for stack traces: it runs on the caller's
/// Java frame, where HotSpot pushes a native frame.
pub(crate) struct NativeFrame {
    pub(crate) linked: *const LinkedNative,
    /// Number of Java frames below this call.
    pub(crate) depth: usize,
    /// What a synchronized one has locked. Null for others.
    pub(crate) lock: *const crate::runtime::jvm::GcRoot,
    pub(crate) prev: *const NativeFrame,
}

impl LinkedNative {
    pub fn link(class_name: &str, name: &str, descriptor: &str) -> Self {
        LinkedNative {
            entry: JavaThread::lookup_native(class_name, name, descriptor),
            sig: NativeSignature::parse(descriptor),
            method: [class_name, name, descriptor].map(crate::runtime::frame::pool_str),
            jni: Default::default(),
            is_synchronized: Default::default(),
        }
    }
}

impl std::fmt::Debug for NativeEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self { NativeEntry::Native(_) => "Native", NativeEntry::Intrinsic(_) => "Intrinsic", NativeEntry::Jni => "Jni" })
    }
}

/// Per-call-site cache of the linked native, set on the first call
/// (HotSpot: Method::_native_function and Method::_signature_handler, set
/// once by the native linker).
#[derive(Default)]
pub struct NativeLink(std::sync::OnceLock<LinkedNative>);

impl NativeLink {
    pub fn new() -> Self { Self(std::sync::OnceLock::new()) }
    #[inline(always)]
    pub fn get_or_link(&self, class_name: &str, name: &str, descriptor: &str) -> &LinkedNative {
        self.0.get_or_init(|| LinkedNative::link(class_name, name, descriptor))
    }
}

impl Clone for NativeLink {
    fn clone(&self) -> Self {
        let l = Self::new();
        if let Some(e) = self.0.get() { let _ = l.0.set(e.clone()); }
        l
    }
}

impl std::fmt::Debug for NativeLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.get().is_some() { "NativeLink(linked)" } else { "NativeLink(unlinked)" })
    }
}

/// Where an `Unsafe` typed accessor should read/write.
///
/// Computed once via [`JavaThread::resolve_unsafe_target`] from the
/// `(Object obj, long offset)` pair every Unsafe getter/setter takes,
/// then used by typed read/write helpers. Centralises the four-way
/// dispatch (native memory / static field / instance field / array
/// element) so the ~30 typed accessors don't each re-implement the
/// `class_name == "java/lang/Class"` branch.
#[derive(Debug)]
pub enum UnsafeTarget {
    /// An address, `obj + offset` (HotSpot index_oop_from_field_offset_long): an
    /// instance field, an array element, or native memory for a null base. The
    /// accessor's type gives the width.
    Memory { addr: usize },
    /// Static field on a Class<?> mirror. `offset` is a static-field index
    /// resolved against the declaring class.
    /// `class` is the mirror's (Box-pinned) ClassFile, `idx` the field's
    /// index in its static storage.
    StaticField { class: *mut crate::class_loader::class_file::ClassFile, idx: usize },
}

/// The address `base + offset` (HotSpot index_oop_from_field_offset_long); a
/// null base makes `offset` an absolute address.
#[inline(always)]
fn unsafe_address(base: Slot, offset: i64) -> usize {
    (base.as_ref() as usize).wrapping_add(offset as usize)
}

/// Compare-and-swap the reference at `addr`, with the card mark.
/// Returns the previous value and whether it was replaced.
/// SAFETY: `addr` is the address of a reference field or element of a live object.
unsafe fn cas_reference(addr: usize, expected: Slot, new: Slot) -> (Slot, bool) {
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    let a = unsafe { &*(addr as *const AtomicU32) };
    match a.compare_exchange(NarrowOop::encode(expected.as_ref()).0, NarrowOop::encode(new.as_ref()).0, SeqCst, SeqCst) {
        Ok(prev) => {
            crate::runtime::cardtable::mark(addr as *const NarrowOop);
            (NarrowOop(prev).slot(), true)
        }
        Err(prev) => (NarrowOop(prev).slot(), false),
    }
}

impl JavaThread {
    /// The address of `(obj, offset)`, or None for a static field: an offset past
    /// any instance field, on a class mirror.
    #[inline(always)]
    fn unsafe_raw_address(&self, obj: Slot, offset: i64) -> Option<usize> {
        if offset >= crate::class_loader::class_file::STATIC_FIELD_OFFSET_BASE && !obj.is_null()
            && vm!(self, heap).classname_of(obj.as_ref()) == "java/lang/Class" {
            None
        } else {
            Some(unsafe_address(obj, offset))
        }
    }

    /// Unsafe.get<T>(obj, offset): `mem` converts a value read from raw memory,
    /// `field` one read from a static field.
    #[inline(always)]
    fn unsafe_get<T: Copy>(&mut self, args: &NativeArgs, mem: fn(T) -> Slot, field: fn(Slot) -> Slot) -> Result<Slot> {
        match self.resolve_unsafe_target(args.params[0], args.params[1].as_long())? {
            UnsafeTarget::Memory { addr } => Ok(mem(unsafe { std::ptr::read_unaligned(addr as *const T) })),
            target => Ok(field(self.read_unsafe_target(&target)?)),
        }
    }

    /// Unsafe.put<T>(obj, offset, value): `mem` is the value for raw memory,
    /// `field` the one for a static field.
    #[inline(always)]
    fn unsafe_put<T: Copy>(&mut self, args: &NativeArgs, mem: T, field: Slot) -> Result<Slot> {
        match self.resolve_unsafe_target(args.params[0], args.params[1].as_long())? {
            UnsafeTarget::Memory { addr } => unsafe { std::ptr::write_unaligned(addr as *mut T, mem) },
            target => self.write_unsafe_target(&target, field)?,
        }
        Ok(Slot::NONE)
    }

    /// Resolve `(obj, offset)` into a typed [`UnsafeTarget`].
    ///
    /// Every typed `Unsafe.get*/put*` accessor takes an `(Object obj, long
    /// offset)` prefix.
    pub(crate) fn resolve_unsafe_target(
        &mut self,
        obj: Slot,
        offset: i64,
    ) -> Result<UnsafeTarget> {
        if let Some(addr) = self.unsafe_raw_address(obj, offset) {
            return Ok(UnsafeTarget::Memory { addr });
        }
        let class = vm!(self, heap).mirror_class_mut(vm_mut!(self, class_loader), obj.as_ref())?;
        let field = class.get_static_field_by_offset(offset)?;
        let idx = class.static_field_index(field.get_name())
            .ok_or_else(|| eyre!("static field {}.{} has no storage", class.get_name(), field.get_name()))?;
        Ok(UnsafeTarget::StaticField { class: class as *mut _, idx })
    }

    /// Read a Slot from an `UnsafeTarget`. Caller is responsible for
    /// converting via `as_int()` / `as_long()` / etc. Used by typed get
    /// accessors. Memory variant is NOT handled here — the caller
    /// must have already dereferenced via raw pointer because the type
    /// of `*T` is type-specific (i32 vs i64 vs f64 vs ...).
    pub(crate) fn read_unsafe_target(&self, target: &UnsafeTarget) -> Result<Slot> {
        match target {
            UnsafeTarget::Memory { .. } => {
                Err(eyre!("read_unsafe_target: Memory must be read \
                          via typed pointer by the caller"))
            }
            UnsafeTarget::StaticField { class, idx } => {
                // SAFETY: Box-pinned ClassFile; idx resolved against its storage.
                Ok(*unsafe { &**class }.get_static_field_by_idx(*idx))
            }
        }
    }

    /// Write a Slot into an `UnsafeTarget`. Memory variant similarly
    /// must be handled by the caller (typed pointer write).
    pub(crate) fn write_unsafe_target(
        &mut self,
        target: &UnsafeTarget,
        value: Slot,
    ) -> Result<()> {
        match target {
            UnsafeTarget::Memory { .. } => {
                Err(eyre!("write_unsafe_target: Memory must be written \
                          via typed pointer by the caller"))
            }
            UnsafeTarget::StaticField { class, idx } => {
                // SAFETY: as in read_unsafe_target.
                unsafe { &mut **class }.put_static_field_by_idx(*idx, value);
                Ok(())
            }
        }
    }
}

impl JavaThread {
    /// `("java/lang/System", "currentTimeMillis", "()J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_system_current_time_millis(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        Ok(Slot::long(crate::runtime::time::current_time_millis()))
    }

    /// `("java/lang/Runtime", "availableProcessors", "()I")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_runtime_available_processors(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        #[cfg(target_os = "linux")]
        let cpus = crate::runtime::os_container::active_processor_count();
        #[cfg(not(target_os = "linux"))]
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
        Ok(Slot::int(cpus as i32))
    }

    /// `("java/lang/Runtime", "maxMemory", "()J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_runtime_max_memory(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        // 1:1 JVM_MaxMemory: report the real -Xmx.
        // Programs SIZE THEMSELVES off this — e.g. the JUC
        // Runtime.maxMemory = the max heap (-Xmx or HotSpot's ergonomic
        // MaxHeapSize) without a survivor space. BasicCancelTest schedules maxMemory()/32 tasks, so a
        // made-up value makes it misbehave.
        Ok(Slot::long(vm_mut!(self, heap).max_capacity() as i64))
    }

    /// `("java/lang/Runtime", "totalMemory", "()J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_runtime_total_memory(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        // JVM_TotalMemory.
        Ok(Slot::long(vm!(self, heap).capacity_bytes() as i64))
    }

    /// `("java/lang/Runtime", "freeMemory", "()J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_runtime_free_memory(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        // JVM_FreeMemory (CollectedHeap::unused).
        let heap = vm!(self, heap);
        Ok(Slot::long(heap.capacity_bytes().saturating_sub(heap.used_heap_bytes()) as i64))
    }

    /// `("sun/nio/ch/KQueue", "keventSize", "()I")`
    #[cfg(target_os = "macos")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_k_queue_kevent_size(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        Ok(Slot::int(std::mem::size_of::<libc::kevent>() as i32))
    }

    /// `("sun/nio/ch/KQueue", "identOffset", "()I")`
    #[cfg(target_os = "macos")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_k_queue_ident_offset(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        Ok(Slot::int(0))
    }

    /// `("sun/nio/ch/KQueue", "filterOffset", "()I")`
    #[cfg(target_os = "macos")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_k_queue_filter_offset(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        Ok(Slot::int(std::mem::size_of::<usize>() as i32))
    }

    /// `("sun/nio/ch/KQueue", "flagsOffset", "()I")`
    #[cfg(target_os = "macos")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_k_queue_flags_offset(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        Ok(Slot::int(std::mem::size_of::<usize>() as i32 + 2))
    }

    /// `("sun/nio/ch/KQueue", "create", "()I")`
    #[cfg(target_os = "macos")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_k_queue_create(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let kqfd = unsafe { libc::kqueue() };
        if kqfd < 0 {
            let errno = crate::utils::errno();
            self.pending_exception = Some(self.alloc_exception_msg(
                "java/io/IOException",
                &format!("kqueue failed: errno {}", errno)).0);
            return Ok(Slot::NONE);
        }
        Ok(Slot::int(kqfd))
    }

    /// `("sun/nio/ch/KQueue", "register", "(IIII)I")`
    #[cfg(target_os = "macos")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_k_queue_register(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let kqfd = args.params[0].as_int();
        let fd = args.params[1].as_int();
        let filter = args.params[2].as_int();
        let flags = args.params[3].as_int();
        let mut change: libc::kevent = unsafe { std::mem::zeroed() };
        change.ident = fd as usize;
        change.filter = filter as i16;
        change.flags = flags as u16;
        let res = unsafe {
            libc::kevent(kqfd, &change as *const _, 1,
                std::ptr::null_mut(), 0, std::ptr::null())
        };
        let rv = if res == -1 { crate::utils::errno() } else { 0 };
        Ok(Slot::int(rv))
    }

    /// `("sun/nio/ch/EPoll", "eventSize", "()I")`
    #[cfg(target_os = "linux")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_e_poll_event_size(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        Ok(Slot::int(std::mem::size_of::<libc::epoll_event>() as i32))
    }

    /// `("sun/nio/ch/EPoll", "eventsOffset", "()I")`
    #[cfg(target_os = "linux")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_e_poll_events_offset(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        Ok(Slot::int(0))
    }

    /// `("sun/nio/ch/EPoll", "dataOffset", "()I")`
    #[cfg(target_os = "linux")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_e_poll_data_offset(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        Ok(Slot::int(std::mem::offset_of!(libc::epoll_event, u64) as i32))
    }

    /// `("sun/nio/ch/EPoll", "create", "()I")`
    #[cfg(target_os = "linux")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_e_poll_create(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let epfd = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
        if epfd < 0 {
            let errno = crate::utils::errno();
            self.pending_exception = Some(self.alloc_exception_msg(
                "java/io/IOException",
                &format!("epoll_create1 failed: errno {}", errno)).0);
            return Ok(Slot::NONE);
        }
        Ok(Slot::int(epfd))
    }

    /// `("sun/nio/ch/EPoll", "ctl", "(IIII)I")`
    #[cfg(target_os = "linux")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_e_poll_ctl(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let epfd = args.params[0].as_int();
        let opcode = args.params[1].as_int();
        let fd = args.params[2].as_int();
        let events = args.params[3].as_int();
        let mut event = libc::epoll_event { events: events as u32, u64: fd as u64 };
        let res = unsafe { libc::epoll_ctl(epfd, opcode, fd, &mut event) };
        let rv = if res == -1 { crate::utils::errno() } else { 0 };
        Ok(Slot::int(rv))
    }

    /// `("sun/nio/ch/IOUtil", "initIDs", "()V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_io_util_init_i_ds_2(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        Ok(Slot::NONE)
    }

    /// `("sun/nio/ch/IOUtil", "setfdVal", "(Ljava/io/FileDescriptor;I)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_io_util_setfd_val(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let fd_ref = args.params[0].as_ref();
        let fd_value = args.params[1].as_int();
        let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
        fd_obj.put_field("fd", Slot::int(fd_value))?;
        Ok(Slot::NONE)
    }

    /// `("sun/nio/ch/IOUtil", "fdVal", "(Ljava/io/FileDescriptor;)I")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_io_util_fd_val(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let fd_ref = args.params[0].as_ref();
        let fd = vm!(self, heap).get_obj_view(fd_ref)?
            .get_field("fd")?.as_int();
        Ok(Slot::int(fd))
    }

    /// `("sun/nio/ch/IOUtil", "iovMax", "()I")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_io_util_iov_max_2(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let iovmax = unsafe { libc::sysconf(libc::_SC_IOV_MAX) };
        let v = if iovmax == -1 { 16 } else { iovmax as i32 };
        Ok(Slot::int(v))
    }

    /// `("sun/nio/ch/IOUtil", "writevMax", "()J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_io_util_writev_max_2(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        Ok(Slot::long(1024))
    }

    /// `("sun/nio/ch/IOUtil", "configureBlocking", "(Ljava/io/FileDescriptor;Z)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_io_util_configure_blocking(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let fd_ref = args.params[0].as_ref();
        let blocking = args.params[1].as_int() != 0;
        let fd = vm!(self, heap).get_obj_view(fd_ref)?
            .get_field("fd")?.as_int();
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if blocking {
                libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK);
            } else {
                libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
        }
        Ok(Slot::NONE)
    }

    /// `("sun/nio/ch/IOUtil", "makePipe", "(Z)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_io_util_make_pipe(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let blocking = args.params[0].as_int() != 0;
        let mut fds = [0i32; 2];
        let rc = unsafe { libc::pipe(fds.as_mut_ptr()) };
        if rc < 0 {
            let errno = crate::utils::errno();
            self.pending_exception = Some(self.alloc_exception_msg(
                "java/io/IOException",
                &format!("Pipe failed: errno {}", errno)).0);
            return Ok(Slot::NONE);
        }
        if !blocking {
            for &fd in &fds {
                unsafe {
                    let f = libc::fcntl(fd, libc::F_GETFL);
                    libc::fcntl(fd, libc::F_SETFL, f | libc::O_NONBLOCK);
                }
            }
        }
        let packed = ((fds[0] as i64) << 32) | (fds[1] as i64 & 0xFFFF_FFFF);
        Ok(Slot::long(packed))
    }

    /// `("sun/nio/ch/IOUtil", "drain", "(I)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_io_util_drain(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let fd = args.params[0].as_int();
        let mut buf = [0u8; 16];
        let mut total = 0i32;
        loop {
            let n = self.blocking_native(true, || unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, 16) });
            if n < 0 {
                let errno = crate::utils::errno();
                if errno != libc::EAGAIN && errno != libc::EWOULDBLOCK {
                    self.pending_exception = Some(self.alloc_exception_msg(
                        "java/io/IOException",
                        &format!("Drain: errno {}", errno)).0);
                    return Ok(Slot::NONE);
                }
                break;
            }
            total += n as i32;
            if (n as usize) < buf.len() { break; }
        }
        Ok(Slot::int(if total > 0 { 1 } else { 0 }))
    }

    /// `("sun/nio/ch/IOUtil", "drain1", "(I)I")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_io_util_drain1(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let fd = args.params[0].as_int();
        let mut buf = [0u8; 1];
        let n = self.blocking_native(true, || unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, 1) });
        let rv = if n < 0 {
            let errno = crate::utils::errno();
            if errno == libc::EAGAIN || errno == libc::EWOULDBLOCK { 0 }
            else if errno == libc::EINTR { -3 /* IOS_INTERRUPTED */ }
            else {
                self.pending_exception = Some(self.alloc_exception_msg(
                    "java/io/IOException",
                    &format!("read: errno {}", errno)).0);
                return Ok(Slot::NONE);
            }
        } else { n as i32 };
        Ok(Slot::int(rv))
    }

    /// `("sun/nio/ch/IOUtil", "fdLimit", "()I")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_io_util_fd_limit(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let mut rlp: libc::rlimit = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut rlp) };
        let rv: i32 = if rc < 0 {
            -1
        } else if rlp.rlim_max == libc::RLIM_INFINITY
            || rlp.rlim_max > i32::MAX as libc::rlim_t {
            i32::MAX
        } else {
            rlp.rlim_max as i32
        };
        Ok(Slot::int(rv))
    }

    /// `("sun/nio/ch/IOUtil", "write1", "(IB)I")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_io_util_write1(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let fd = args.params[0].as_int();
        let b = args.params[1].as_int() as u8;
        let buf = [b];
        let n = self.blocking_native(true, || unsafe { libc::write(fd, buf.as_ptr() as *const libc::c_void, 1) });
        Ok(Slot::int(n as i32))
    }

    /// `("sun/nio/ch/UnixDispatcher", "init", "()V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_dispatcher_init(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let mut sp: [i32; 2] = [0; 2];
        let rc = unsafe { libc::socketpair(libc::PF_UNIX, libc::SOCK_STREAM, 0, sp.as_mut_ptr()) };
        if rc < 0 {
            let errno = crate::utils::errno();
            self.pending_exception = Some(self.alloc_exception_msg(
                "java/io/IOException",
                &format!("socketpair failed: errno {}", errno)).0);
            return Ok(Slot::NONE);
        }
        unix_dispatcher_set_preclose_fd(sp[0]);
        self.blocking_native(true, || unsafe { libc::close(sp[1]) });
        Ok(Slot::NONE)
    }

    /// `("sun/nio/ch/UnixDispatcher", "close0", "(Ljava/io/FileDescriptor;)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_dispatcher_close0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let fd_ref = args.params[0].as_ref();
        let fd = vm!(self, heap).get_obj_view(fd_ref)?
            .get_field("fd")?.as_int();
        if fd != -1 {
            let rc = self.blocking_native(true, || unsafe { libc::close(fd) });
            if rc < 0 {
                let errno = crate::utils::errno();
                self.pending_exception = Some(self.alloc_exception_msg(
                    "java/io/IOException",
                    &format!("Close failed: errno {}", errno)).0);
                return Ok(Slot::NONE);
            }
        }
        Ok(Slot::NONE)
    }

    /// `("sun/nio/ch/UnixDispatcher", "preClose0", "(Ljava/io/FileDescriptor;)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_dispatcher_pre_close0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let fd_ref = args.params[0].as_ref();
        let fd = vm!(self, heap).get_obj_view(fd_ref)?
            .get_field("fd")?.as_int();
        let pre = unix_dispatcher_preclose_fd();
        if pre >= 0 {
            let rc = unsafe { libc::dup2(pre, fd) };
            if rc < 0 {
                let errno = crate::utils::errno();
                self.pending_exception = Some(self.alloc_exception_msg(
                    "java/io/IOException",
                    &format!("dup2 failed: errno {}", errno)).0);
                return Ok(Slot::NONE);
            }
        }
        Ok(Slot::NONE)
    }

    /// `("java/io/UnixFileSystem", "initIDs", "()V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_init_i_ds(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        Ok(Slot::NONE)
    }

    /// `("java/io/UnixFileSystem", "getBooleanAttributes0", "(Ljava/io/File;)I")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_get_boolean_attributes0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let file_obj = args.params[0].as_ref();
        let path_ref = vm!(self, heap).get_obj_view(file_obj)?
            .get_field("path")?.as_ref();
        let path_str = vm!(self, heap).get_string(path_ref)?;
        let path = std::path::Path::new(&path_str);
        let mut r = 0i32;
        if path.exists() { r |= 0x01; }       // BA_EXISTS
        if path.is_file() { r |= 0x02; }      // BA_REGULAR
        if path.is_dir() { r |= 0x04; }       // BA_DIRECTORY
        if path.file_name().and_then(|s| s.to_str())
            .map(|n| n.starts_with('.')).unwrap_or(false) {
            r |= 0x08;                        // BA_HIDDEN
        }
        Ok(Slot::int(r))
    }

    /// `("java/io/UnixFileSystem", "checkAccess0", "(Ljava/io/File;I)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_check_access0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let file_obj = args.params[0].as_ref();
        let access_mode = args.params[1].as_int();
        let path_ref = vm!(self, heap).get_obj_view(file_obj)?
            .get_field("path")?.as_ref();
        let path_str = vm!(self, heap).get_string(path_ref)?;
        // Use access(2) so it reflects the file's ACTUAL permissions
        // (canRead/canWrite/canExecute), not just existence. Java's
        // UnixFileSystem ACCESS_ constants: READ=0x04, WRITE=0x02,
        // EXECUTE=0x01; 0 means existence (F_OK).
        let amode = match access_mode {
            0x04 => libc::R_OK,
            0x02 => libc::W_OK,
            0x01 => libc::X_OK,
            _ => libc::F_OK,
        };
        let cstr = std::ffi::CString::new(path_str)?;
        let ok = unsafe { libc::access(cstr.as_ptr(), amode) } == 0;
        Ok(Slot::int(ok as i32))
    }

    /// `("java/io/UnixFileSystem", "canonicalize0", "(Ljava/lang/String;)Ljava/lang/String;")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_canonicalize0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let path_obj = args.params[0].as_ref();
        let path = vm!(self, heap).get_string(path_obj)?;
        let canonical = std::fs::canonicalize(&path)
            .unwrap_or_else(|_| std::path::PathBuf::from(&path));
        let canonical_str = canonical.to_string_lossy().to_string();
        let canonical_obj = vm!(self, heap)
            .alloc_string(vm_mut!(self, class_loader), &canonical_str)?;
        Ok(Slot::obj_ref(canonical_obj))
    }

    /// `("java/io/UnixFileSystem", "list0", "(Ljava/io/File;)[Ljava/lang/String;")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_list0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let file_obj = args.params[0].as_ref();
        let path_ref = vm!(self, heap).get_obj_view(file_obj)?
            .get_field("path")?.as_ref();
        let path_str = vm!(self, heap).get_string(path_ref)?;
        match std::fs::read_dir(&path_str) {
            Ok(entries) => {
                let mut names: Vec<Slot> = vec![];
                for entry in entries.flatten() {
                    if let Some(n) = entry.file_name().to_str() {
                        let s = vm!(self, heap)
                            .alloc_string(vm_mut!(self, class_loader), n)?;
                        names.push(Slot::obj_ref(s));
                    }
                }
                let len = names.len();
                let arr = vm!(self, heap)
                    .alloc_array("java/lang/String", names, len)?;
                Ok(Slot::obj_ref(arr))
            }
            Err(_) => Ok(Slot::obj_ref(0)),
        }
    }

    /// `("java/io/UnixFileSystem", "getLastModifiedTime0", "(Ljava/io/File;)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_get_last_modified_time0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let file_obj = args.params[0].as_ref();
        let path_ref = vm!(self, heap).get_obj_view(file_obj)?
            .get_field("path")?.as_ref();
        let path_str = vm!(self, heap).get_string(path_ref)?;
        let mtime = std::fs::metadata(&path_str)
            .and_then(|m| m.modified())
            .map(|t| t.duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default().as_millis() as i64)
            .unwrap_or(0);
        Ok(Slot::long(mtime))
    }

    /// `("java/io/UnixFileSystem", "getLength0", "(Ljava/io/File;)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_get_length0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let file_obj = args.params[0].as_ref();
        let path_ref = vm!(self, heap).get_obj_view(file_obj)?
            .get_field("path")?.as_ref();
        let path_str = vm!(self, heap).get_string(path_ref)?;
        let len = std::fs::metadata(&path_str).map(|m| m.len() as i64).unwrap_or(0);
        Ok(Slot::long(len))
    }

    /// `("java/io/UnixFileSystem", "rename0", "(Ljava/io/File;Ljava/io/File;)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_rename0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let src_obj = args.params[0].as_ref();
        let dest_obj = args.params[1].as_ref();
        let src_path_ref = vm!(self, heap).get_obj_view(src_obj)?
            .get_field("path")?.as_ref();
        let src_path = vm!(self, heap).get_string(src_path_ref)?;
        let dest_path_ref = vm!(self, heap).get_obj_view(dest_obj)?
            .get_field("path")?.as_ref();
        let dest_path = vm!(self, heap).get_string(dest_path_ref)?;
        let ok = std::fs::rename(&src_path, &dest_path).is_ok();
        Ok(Slot::int(ok as i32))
    }

    /// `("java/io/UnixFileSystem", "delete0", "(Ljava/io/File;)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_delete0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let file_obj = args.params[0].as_ref();
        let path_ref = vm!(self, heap).get_obj_view(file_obj)?
            .get_field("path")?.as_ref();
        let path_str = vm!(self, heap).get_string(path_ref)?;
        let ok = std::fs::remove_file(&path_str)
            .or_else(|_| std::fs::remove_dir(&path_str))
            .is_ok();
        Ok(Slot::int(ok as i32))
    }

    /// `("java/io/UnixFileSystem", "createDirectory0", "(Ljava/io/File;)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_create_directory0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let file_obj = args.params[0].as_ref();
        let path_ref = vm!(self, heap).get_obj_view(file_obj)?
            .get_field("path")?.as_ref();
        let path_str = vm!(self, heap).get_string(path_ref)?;
        let ok = std::fs::create_dir(&path_str).is_ok();
        Ok(Slot::int(ok as i32))
    }

    /// `("java/io/UnixFileSystem", "createFileExclusively0", "(Ljava/lang/String;)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_create_file_exclusively0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let path_ref = args.params[0].as_ref();
        let path_str = vm!(self, heap).get_string(path_ref)?;
        if path_str == "/" {
            return Ok(Slot::int(0));
        }
        use std::os::unix::fs::OpenOptionsExt;
        let res = std::fs::OpenOptions::new()
            .read(true).write(true).create_new(true).mode(0o666)
            .open(&path_str);
        match res {
            Ok(_f) => Ok(Slot::int(1)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                Ok(Slot::int(0))
            }
            Err(e) => {
                self.pending_exception = Some(self.alloc_exception_msg(
                    "java/io/IOException",
                    &format!("Could not create file: {}", e)).0);
                Ok(Slot::NONE)
            }
        }
    }

    /// `("java/io/UnixFileSystem", "setPermission0", "(Ljava/io/File;IZZ)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_set_permission0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let file_obj = args.params[0].as_ref();
        let access = args.params[1].as_int();
        let enable = args.params[2].as_int() != 0;
        let owneronly = args.params[3].as_int() != 0;
        let path_ref = vm!(self, heap).get_obj_view(file_obj)?
            .get_field("path")?.as_ref();
        let path_str = vm!(self, heap).get_string(path_ref)?;
        let amode: u32 = match access {
            0x04 => if owneronly { 0o400 } else { 0o444 }, // ACCESS_READ
            0x02 => if owneronly { 0o200 } else { 0o222 }, // ACCESS_WRITE
            0x01 => if owneronly { 0o100 } else { 0o111 }, // ACCESS_EXECUTE
            _ => return Ok(Slot::int(0)),
        };
        let ok = match std::fs::metadata(&path_str) {
            Ok(meta) => {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = meta.permissions();
                let cur = perms.mode();
                let new_mode = if enable { cur | amode } else { cur & !amode };
                perms.set_mode(new_mode);
                std::fs::set_permissions(&path_str, perms).is_ok()
            }
            Err(_) => false,
        };
        Ok(Slot::int(ok as i32))
    }

    /// `("java/io/UnixFileSystem", "setLastModifiedTime0", "(Ljava/io/File;J)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_set_last_modified_time0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let file_obj = args.params[0].as_ref();
        let time_ms = args.params[1].as_long();
        let path_ref = vm!(self, heap).get_obj_view(file_obj)?
            .get_field("path")?.as_ref();
        let path_str = vm!(self, heap).get_string(path_ref)?;
        let cstr = std::ffi::CString::new(path_str.clone())?;
        let mut sb: libc::stat = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::stat(cstr.as_ptr(), &mut sb) };
        let ok = if rc == 0 {
            let tv = [
                #[cfg(target_os = "macos")]
                libc::timeval {
                    tv_sec: sb.st_atime,
                    tv_usec: (sb.st_atime_nsec / 1000) as i32,
                },
                #[cfg(not(target_os = "macos"))]
                libc::timeval {
                    tv_sec: sb.st_atime,
                    tv_usec: (sb.st_atime_nsec / 1000) as libc::suseconds_t,
                },
                #[cfg(target_os = "macos")]
                libc::timeval {
                    tv_sec: (time_ms / 1000) as libc::time_t,
                    tv_usec: ((time_ms % 1000) * 1000) as i32,
                },
                #[cfg(not(target_os = "macos"))]
                libc::timeval {
                    tv_sec: (time_ms / 1000) as libc::time_t,
                    tv_usec: ((time_ms % 1000) * 1000) as libc::suseconds_t,
                },
            ];
            unsafe { libc::utimes(cstr.as_ptr(), tv.as_ptr()) == 0 }
        } else { false };
        Ok(Slot::int(ok as i32))
    }

    /// `("java/io/UnixFileSystem", "setReadOnly0", "(Ljava/io/File;)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_set_read_only0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let file_obj = args.params[0].as_ref();
        let path_ref = vm!(self, heap).get_obj_view(file_obj)?
            .get_field("path")?.as_ref();
        let path_str = vm!(self, heap).get_string(path_ref)?;
        let ok = match std::fs::metadata(&path_str) {
            Ok(meta) => {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = meta.permissions();
                let new_mode = perms.mode() & !0o222;
                perms.set_mode(new_mode);
                std::fs::set_permissions(&path_str, perms).is_ok()
            }
            Err(_) => false,
        };
        Ok(Slot::int(ok as i32))
    }

    /// `("java/io/UnixFileSystem", "getSpace0", "(Ljava/io/File;I)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_get_space0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let file_obj = args.params[0].as_ref();
        let kind = args.params[1].as_int();
        let path_ref = vm!(self, heap).get_obj_view(file_obj)?
            .get_field("path")?.as_ref();
        let path_str = vm!(self, heap).get_string(path_ref)?;
        let cstr = std::ffi::CString::new(path_str)?;
        let mut fs: libc::statfs = unsafe { std::mem::zeroed() };
        let rv: i64 = if unsafe { libc::statfs(cstr.as_ptr(), &mut fs) } == 0 {
            #[allow(clippy::unnecessary_cast)] // u32 on macOS
            let bsize = fs.f_bsize as i64;
            match kind {
                0 => bsize.saturating_mul(fs.f_blocks as i64),
                1 => bsize.saturating_mul(fs.f_bfree as i64),
                2 => bsize.saturating_mul(fs.f_bavail as i64),
                _ => 0,
            }
        } else { 0 };
        Ok(Slot::long(rv))
    }

    /// `("jdk/jfr/internal/JVM", "isAvailable", "()Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_jvm_is_available(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.stub_warn_once("jdk/jfr/internal/JVM", "isAvailable");
        Ok(Slot::int(1))
    }

    /// `("jdk/jfr/internal/JVM", "registerNatives", "()V") | ("jdk/jfr/internal/JVM", "markChunkFinal", "()V") | ("jdk/jfr/internal/JVM", "beginRecording", "()V") | ("jdk/jfr/internal/JVM", "endRecording", "()V") | ("jdk/jfr/internal/JVM", "log", "(IILjava/lang/String;)V") | ("jdk/jfr/internal/JVM", "logEvent", "(I[Ljava/lang/String;Z)V") | ("jdk/jfr/internal/JVM", "subscribeLogLevel", "(Ljdk/jfr/internal/LogTag;I)V") | ("jdk/jfr/internal/JVM", "retransformClasses", "([Ljava/lang/Class;)V") | ("jdk/jfr/internal/JVM", "setEnabled", "(JZ)V") | ("jdk/jfr/internal/JVM", "setFileNotification", "(J)V") | ("jdk/jfr/internal/JVM", "setGlobalBufferCount", "(J)V") | ("jdk/jfr/internal/JVM", "setGlobalBufferSize", "(J)V") | ("jdk/jfr/internal/JVM", "setMemorySize", "(J)V") | ("jdk/jfr/internal/JVM", "setMethodSamplingPeriod", "(JJ)V") | ("jdk/jfr/internal/JVM", "setOutput", "(Ljava/lang/String;)V") | ("jdk/jfr/internal/JVM", "setForceInstrumentation", "(Z)V") | ("jdk/jfr/internal/JVM", "setCompressedIntegers", "(Z)V") | ("jdk/jfr/internal/JVM", "setStackDepth", "(I)V") | ("jdk/jfr/internal/JVM", "setStackTraceEnabled", "(JZ)V") | ("jdk/jfr/internal/JVM", "setThreadBufferSize", "(J)V") | ("jdk/jfr/internal/JVM", "storeMetadataDescriptor", "([B)V") | ("jdk/jfr/internal/JVM", "flush", "()V") | ("jdk/jfr/internal/JVM", "flush", "(Ljdk/jfr/internal/event/EventWriter;II)V") | ("jdk/jfr/internal/JVM", "setRepositoryLocation", "(Ljava/lang/String;)V") | ("jdk/jfr/internal/JVM", "setDumpPath", "(Ljava/lang/String;)V") | ("jdk/jfr/internal/JVM", "abort", "(Ljava/lang/String;)V") | ("jdk/jfr/internal/JVM", "emitDataLoss", "(J)V") | ("jdk/jfr/internal/JVM", "emitOldObjectSamples", "(JZZ)V") | ("jdk/jfr/internal/JVM", "exclude", "(Ljava/lang/Thread;)V") | ("jdk/jfr/internal/JVM", "include", "(Ljava/lang/Thread;)V") | ("jdk/jfr/internal/JVM", "setMiscellaneous", "(JJ)V") | ("jdk/jfr/internal/JVM", "uncaughtException", "(Ljava/lang/Thread;Ljava/lang/Throwable;)V") | ("jdk/jfr/internal/JVM", "unregisterStackFilter", "(J)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_jvm_register_natives(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.stub_warn_once("jdk/jfr/internal/JVM", name);
        Ok(Slot::NONE)
    }

    /// `("jdk/jfr/internal/JVM", "createJFR", "(Z)Z") | ("jdk/jfr/internal/JVM", "destroyJFR", "()Z") | ("jdk/jfr/internal/JVM", "isRecording", "()Z") | ("jdk/jfr/internal/JVM", "emitEvent", "(JJJ)Z") | ("jdk/jfr/internal/JVM", "setThreshold", "(JJ)Z") | ("jdk/jfr/internal/JVM", "getAllowedToDoEventRetransforms", "()Z") | ("jdk/jfr/internal/JVM", "addStringConstant", "(JLjava/lang/String;)Z") | ("jdk/jfr/internal/JVM", "isContainerized", "()Z") | ("jdk/jfr/internal/JVM", "isExcluded", "(Ljava/lang/Class;)Z") | ("jdk/jfr/internal/JVM", "isExcluded", "(Ljava/lang/Thread;)Z") | ("jdk/jfr/internal/JVM", "isInstrumented", "(Ljava/lang/Class;)Z") | ("jdk/jfr/internal/JVM", "setCutoff", "(JJ)Z") | ("jdk/jfr/internal/JVM", "setThrottle", "(JJJ)Z") | ("jdk/jfr/internal/JVM", "shouldRotateDisk", "()Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_jvm_create_jfr(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.stub_warn_once("jdk/jfr/internal/JVM", name);
        Ok(Slot::int(0))
    }

    /// `("jdk/jfr/internal/JVM", "counterTime", "()J") | ("jdk/jfr/internal/JVM", "getUnloadedEventClassCount", "()J") | ("jdk/jfr/internal/JVM", "getClassId", "(Ljava/lang/Class;)J") | ("jdk/jfr/internal/JVM", "getStackTraceId", "(IJ)J") | ("jdk/jfr/internal/JVM", "getThreadId", "(Ljava/lang/Thread;)J") | ("jdk/jfr/internal/JVM", "getTicksFrequency", "()J") | ("jdk/jfr/internal/JVM", "nanosNow", "()J") | ("jdk/jfr/internal/JVM", "commit", "(J)J") | ("jdk/jfr/internal/JVM", "getChunkStartNanos", "()J") | ("jdk/jfr/internal/JVM", "hostTotalMemory", "()J") | ("jdk/jfr/internal/JVM", "hostTotalSwapMemory", "()J") | ("jdk/jfr/internal/JVM", "registerStackFilter", "([Ljava/lang/String;[Ljava/lang/String;)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_jvm_counter_time(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.stub_warn_once("jdk/jfr/internal/JVM", name);
        Ok(Slot::long(0))
    }

    /// `("jdk/jfr/internal/JVM", "getTypeId", "(Ljava/lang/Class;)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_jvm_get_type_id(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let class_ref = args.params[0].as_ref();
        // JFR trace id lives ON the Klass (ClassFile), 1:1 with HotSpot's
        // JfrTraceIdExtension — not in a global oop-address-keyed side
        // table (which a moving GC would silently corrupt on reuse).
        let id = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), class_ref)?.jfr_type_id_or_assign();
        Ok(Slot::long(id))
    }

    /// `("jdk/jfr/internal/JVM", "getTypeId", "(Ljava/lang/String;)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_jvm_get_type_id_2(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let str_ref = args.params[0].as_ref();
        let name = vm!(self, heap).get_string(str_ref).unwrap_or_default();
        let id = jfr_type_id_for_name(&name);
        Ok(Slot::long(id))
    }

    /// `("jdk/jfr/internal/JVM", "getTimeConversionFactor", "()D")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_jvm_get_time_conversion_factor(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.stub_warn_once("jdk/jfr/internal/JVM", "getTimeConversionFactor");
        Ok(Slot::double(1.0))
    }

    /// `("jdk/jfr/internal/JVM", "getPid", "()Ljava/lang/String;")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_jvm_get_pid(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.stub_warn_once("jdk/jfr/internal/JVM", "getPid");
        let pid = std::process::id().to_string();
        let s = vm!(self, heap)
            .alloc_string(vm_mut!(self, class_loader), &pid)?;
        Ok(Slot::obj_ref(s))
    }

    /// `("jdk/jfr/internal/JVM", "getAllEventClasses", "()Ljava/util/List;") | ("jdk/jfr/internal/JVM", "getEventWriter", "()Ljdk/jfr/internal/event/EventWriter;") | ("jdk/jfr/internal/JVM", "newEventWriter", "()Ljdk/jfr/internal/event/EventWriter;") | ("jdk/jfr/internal/JVM", "getDumpPath", "()Ljava/lang/String;")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_jvm_get_all_event_classes(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.stub_warn_once("jdk/jfr/internal/JVM", name);
        Ok(Slot::obj_ref(0))
    }

    /// `("jdk/jfr/internal/JVM", "setConfiguration", "(Ljava/lang/Class;Ljdk/jfr/internal/event/EventConfiguration;)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_jvm_set_configuration(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let class_ref = args.params[0].as_ref();
        let cfg_ref = args.params[1].as_ref();
        // Store the EventConfiguration oop ON the Klass (ClassFile), as
        // HotSpot's JfrJavaSupport::set_configuration does. The oop is a GC
        // root (Heap::collect_heap_roots scans jfr_config_ref), so a move
        // updates it in place — no global oop-keyed table to go stale.
        vm!(self, heap).mirror_class(vm_mut!(self, class_loader), class_ref)?.jfr_set_config(cfg_ref);
        Ok(Slot::int(1))
    }

    /// `("jdk/jfr/internal/JVM", "getConfiguration", "(Ljava/lang/Class;)Ljava/lang/Object;")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_jvm_get_configuration(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let class_ref = args.params[0].as_ref();
        let cfg_ref = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), class_ref)?.jfr_get_config();
        Ok(Slot::obj_ref(cfg_ref))
    }

    /// `("jdk/internal/misc/Unsafe", "fullFence", "()V") | ("jdk/internal/misc/Unsafe", "storeFence", "()V") | ("jdk/internal/misc/Unsafe", "loadFence", "()V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_full_fence(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        Ok(Slot::NONE)
    }

    /// `("jdk/internal/misc/Unsafe", "arrayBaseOffset0", "(Ljava/lang/Class;)I")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_array_base_offset0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let array_class = args.params[0].as_ref();
        if array_class == 0 {
            return Err(eyre!("arrayBaseOffset0: null class"));
        }
        let array_obj = vm!(self, heap).get_obj_view(array_class)?;
        let raw_value_ref = array_obj.get_field("name")?.as_ref();
        let inner_name = vm!(self, heap).get_string(raw_value_ref)?;
        let elem = crate::runtime::types::ElemType::of_array_name(&inner_name)
            .ok_or_else(|| eyre!("arrayBaseOffset0: {} is not an array class", inner_name))?;
        Ok(Slot::int(elem.base_offset() as i32))
    }

    /// `("jdk/internal/misc/Unsafe", "arrayIndexScale0", "(Ljava/lang/Class;)I")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_array_index_scale0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let array_class = args.params[0].as_ref();
        if array_class == 0 {
            return Err(eyre!("arrayIndexScale0: null class"));
        }
        let array_obj = vm!(self, heap).get_obj_view(array_class)?;
        let raw_value_ref = array_obj.get_field("name")?.as_ref();
        let inner_name = vm!(self, heap).get_string(raw_value_ref)?;
        let elem = crate::runtime::types::ElemType::of_array_name(&inner_name)
            .ok_or_else(|| eyre!("arrayIndexScale0: {} is not an array class", inner_name))?;
        Ok(Slot::int(1 << elem.log2_size()))
    }

    /// `("jdk/internal/misc/Unsafe", "allocateInstance", "(Ljava/lang/Class;)Ljava/lang/Object;")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_allocate_instance(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        const ACC_ABSTRACT: u16 = 0x400;
        let class_ref = args.params[0].as_ref();
        let class = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), class_ref)? as *const crate::class_loader::class_file::ClassFile;
        // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
        let class = unsafe { &*class };
        // InstanceKlass::check_valid_for_instantiation. A primitive type has no Klass to name.
        let is_primitive = vm!(self, heap).mirror_klass(class_ref)?.is_null();
        if is_primitive || class.is_array_klass || class.get_access_flags() & ACC_ABSTRACT != 0 {
            let name = (!is_primitive).then(|| class.get_name().replace('/', "."));
            self.pending_exception = Some(match name {
                Some(name) => self.alloc_exception_msg("java/lang/InstantiationException", &name),
                None => self.alloc_exception("java/lang/InstantiationException"),
            }.0);
            return Ok(Slot::NULL);
        }
        if class.initialized().is_none() { self.init_class(class.get_name())?; }
        if let Some(obj) = class.initialized().and_then(|class| self.new_instance_fast(class)) { return Ok(Slot::obj_ref(obj)); }
        if let Some(slots) = class.size_if_known() {
            if !self.ensure_heap_capacity_in_call(Self::bytes_of_slots(slots)) { return Ok(Slot::NULL); }
        }
        let obj = vm!(self, heap).alloc_obj_klass(vm_mut!(self, class_loader), class)?;
        Ok(Slot::obj_ref(obj))
    }

    /// `("jdk/internal/misc/Unsafe", "objectFieldOffset0", "(Ljava/lang/reflect/Field;)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_object_field_offset0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let field_ref = args.params[0].as_ref();
        let field_obj = vm!(self, heap).get_obj_view(field_ref)?;
        let clazz_ref = field_obj.get_field("clazz")?.as_ref();
        let class_name = vm!(self, heap).mirror_name(clazz_ref)?;
        let fname_ref = field_obj.get_field("name")?.as_ref();
        let field_name = vm!(self, heap).get_string(fname_ref)?;
        let offset = vm!(self, class_loader)
            .get_field_offset(class_name, &field_name)?;
        Ok(Slot::long(offset))
    }

    /// `("jdk/internal/misc/Unsafe", "objectFieldOffset1", "(Ljava/lang/Class;Ljava/lang/String;)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_object_field_offset1(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let class_ref = args.params[0].as_ref();
        let name_ref = args.params[1].as_ref();
        let class_name = vm!(self, heap)
            .mirror_name(class_ref)?;
        let field_name = vm!(self, heap).get_string(name_ref)?;
        let offset = match vm!(self, class_loader)
            .get_field_offset(class_name, &field_name) {
            Ok(v) => v,
            Err(_) => {
                self.pending_exception = Some(self.alloc_exception_msg(
                    "java/lang/InternalError",
                    &format!("objectFieldOffset1: field {}.{} not found",
                        class_name, field_name)).0);
                return Ok(Slot::NONE);
            }
        };
        Ok(Slot::long(offset))
    }

    /// `("jdk/internal/misc/Unsafe", "staticFieldOffset0", "(Ljava/lang/reflect/Field;)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_static_field_offset0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let field_ref = args.params[0].as_ref();
        let field_obj = vm!(self, heap).get_obj_view(field_ref)?;
        let clazz_ref = field_obj.get_field("clazz")?.as_ref();
        let fname_ref = field_obj.get_field("name")?.as_ref();
        let field_name = vm!(self, heap).get_string(fname_ref)?;
        let class = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), clazz_ref)?;
        let offset = class.get_static_field_offset(&field_name)?;
        Ok(Slot::long(offset))
    }

    /// `("jdk/internal/misc/Unsafe", "staticFieldBase0", "(Ljava/lang/reflect/Field;)Ljava/lang/Object;")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_static_field_base0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let field_ref = args.params[0].as_ref();
        let field_obj = vm!(self, heap).get_obj_view(field_ref)?;
        let clazz_ref = field_obj.get_field("clazz")?.as_ref();
        Ok(Slot::obj_ref(clazz_ref))
    }

    /// `("jdk/internal/misc/Unsafe", "getLoadAverage0", "([DI)I")`
    pub(crate) fn nat_unsafe_get_load_average0(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        #[cfg_attr(target_family = "wasm", allow(unused_mut))]
        let mut averages = [0f64; 3];
        // SAFETY: room for three.
        #[cfg(not(target_family = "wasm"))]
        let count = unsafe { libc::getloadavg(averages.as_mut_ptr(), args.params[1].as_int().min(3)) };
        #[cfg(target_family = "wasm")]
        let count = -1;
        let array = vm!(self, heap).get_array_view(args.params[0].as_ref())?;
        for (i, &average) in averages.iter().enumerate().take(count.max(0) as usize) { array.set(i, Slot::double(average))?; }
        Ok(Slot::int(count))
    }

    /// `("jdk/internal/misc/Unsafe", "allocateMemory0", "(J)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_allocate_memory0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let size = args.params[0].as_long();
        let address = vm!(self, nativememory).alloc(size as u64)?;
        Ok(Slot::long(address as i64))
    }

    /// `("jdk/internal/misc/Unsafe", "freeMemory0", "(J)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_free_memory0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let address = args.params[0].as_long();
        if address != 0 {
            unsafe { libc::free(address as *mut libc::c_void); }
        }
        Ok(Slot::NONE)
    }

    /// `("jdk/internal/misc/Unsafe", "getInt", "(Ljava/lang/Object;J)I") | ("jdk/internal/misc/Unsafe", "getIntVolatile", "(Ljava/lang/Object;J)I")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_get_int(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.unsafe_get::<i32>(args, Slot::int, |s| Slot::int(s.as_int()))
    }

    /// `("jdk/internal/misc/Unsafe", "getLong", "(Ljava/lang/Object;J)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_get_long(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.unsafe_get::<i64>(args, Slot::long, |s| Slot::long(s.as_long()))
    }

    /// `("jdk/internal/misc/Unsafe", "putInt", "(Ljava/lang/Object;JI)V") | ("jdk/internal/misc/Unsafe", "putIntVolatile", "(Ljava/lang/Object;JI)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_put_int(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let value = args.params[2].as_int();
        self.unsafe_put(args, value, Slot::int(value))
    }

    /// `("jdk/internal/misc/Unsafe", "putLong", "(Ljava/lang/Object;JJ)V") | ("jdk/internal/misc/Unsafe", "putLongVolatile", "(Ljava/lang/Object;JJ)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_put_long(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let value = args.params[2].as_long();
        self.unsafe_put(args, value, Slot::long(value))
    }

    /// `("jdk/internal/misc/Unsafe", "getLongVolatile", "(Ljava/lang/Object;J)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_get_long_volatile(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        match self.resolve_unsafe_target(args.params[0], args.params[1].as_long())? {
            UnsafeTarget::Memory { addr } => Ok(Slot::long(
                unsafe { &*(addr as *const std::sync::atomic::AtomicI64) }.load(std::sync::atomic::Ordering::SeqCst))),
            target => Ok(Slot::long(self.read_unsafe_target(&target)?.as_long())),
        }
    }

    /// `("jdk/internal/misc/Unsafe", "getBoolean", "(Ljava/lang/Object;J)Z") | ("jdk/internal/misc/Unsafe", "getBooleanVolatile", "(Ljava/lang/Object;J)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_get_boolean(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.unsafe_get::<u8>(args, |v| Slot::int((v != 0) as i32), |s| Slot::int((s.as_int() != 0) as i32))
    }

    /// `("jdk/internal/misc/Unsafe", "putBoolean", "(Ljava/lang/Object;JZ)V") | ("jdk/internal/misc/Unsafe", "putBooleanVolatile", "(Ljava/lang/Object;JZ)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_put_boolean(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let value = args.params[2].as_int() != 0;
        self.unsafe_put(args, value as u8, Slot::int(value as i32))
    }

    /// `("jdk/internal/misc/Unsafe", "getFloat", "(Ljava/lang/Object;J)F") | ("jdk/internal/misc/Unsafe", "getFloatVolatile", "(Ljava/lang/Object;J)F")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_get_float(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.unsafe_get::<f32>(args, Slot::float, |s| Slot::float(s.as_float()))
    }

    /// `("jdk/internal/misc/Unsafe", "putFloat", "(Ljava/lang/Object;JF)V") | ("jdk/internal/misc/Unsafe", "putFloatVolatile", "(Ljava/lang/Object;JF)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_put_float(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let value = args.params[2].as_float();
        self.unsafe_put(args, value, Slot::float(value))
    }

    /// `("jdk/internal/misc/Unsafe", "getDouble", "(Ljava/lang/Object;J)D")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_get_double(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.unsafe_get::<f64>(args, Slot::double, |s| Slot::double(s.as_double()))
    }

    /// `("jdk/internal/misc/Unsafe", "putDouble", "(Ljava/lang/Object;JD)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_put_double(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let value = args.params[2].as_double();
        self.unsafe_put(args, value, Slot::double(value))
    }

    /// `("jdk/internal/misc/Unsafe", "getReference", "(Ljava/lang/Object;J)Ljava/lang/Object;") | ("jdk/internal/misc/Unsafe", "getReferenceVolatile", "(Ljava/lang/Object;J)Ljava/lang/Object;") | ("jdk/internal/misc/Unsafe", "getReferenceAcquire", "(Ljava/lang/Object;J)Ljava/lang/Object;")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_get_reference(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let obj = args.params[0];
        let offset = args.params[1].as_long();
        if obj.is_null() {
            return Ok(Slot::obj_ref(0));
        }
        let target = self.resolve_unsafe_target(obj, offset)?;
        std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
        if let UnsafeTarget::Memory { addr } = target {
            return Ok(unsafe { *(addr as *const NarrowOop) }.slot());
        }
        let slot = self.read_unsafe_target(&target)?;
        Ok(Slot::obj_ref(slot.as_ref()))
    }

    /// `("jdk/internal/misc/Unsafe", "putReference", "(Ljava/lang/Object;JLjava/lang/Object;)V") | ("jdk/internal/misc/Unsafe", "putReferenceVolatile", "(Ljava/lang/Object;JLjava/lang/Object;)V") | ("jdk/internal/misc/Unsafe", "putReferenceRelease", "(Ljava/lang/Object;JLjava/lang/Object;)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_put_reference(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let obj = args.params[0];
        let offset = args.params[1].as_long();
        let new_value = args.params[2];
        if obj.is_null() {
            return Ok(Slot::NONE);
        }
        let new_type = if new_value.is_null() {
            Slot::NULL
        } else {
            Slot::obj_ref(new_value.as_ref())
        };
        let target = self.resolve_unsafe_target(obj, offset)?;
        std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
        if let UnsafeTarget::Memory { addr } = target {
            unsafe { *(addr as *mut NarrowOop) = NarrowOop::encode(new_type.as_ref()); }
            crate::runtime::cardtable::mark(addr as *const NarrowOop);
            return Ok(Slot::NONE);
        }
        self.write_unsafe_target(&target, new_type)?;
        Ok(Slot::NONE)
    }

    /// `("jdk/internal/misc/Unsafe", "copySwapMemory0", "(Ljava/lang/Object;JLjava/lang/Object;JJJ)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_copy_swap_memory0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        // Copy::conjoint_swap: src and dst may overlap.
        let src = unsafe_address(args.params[0], args.params[1].as_long()) as *const u8;
        let dst = unsafe_address(args.params[2], args.params[3].as_long()) as *mut u8;
        let size = args.params[4].as_long() as usize;
        let elem_size = args.params[5].as_long() as usize;
        unsafe {
            std::ptr::copy(src, dst, size);
            for elem in std::slice::from_raw_parts_mut(dst, size).chunks_exact_mut(elem_size) {
                elem.reverse();
            }
        }
        Ok(Slot::NONE)
    }

    /// `("jdk/internal/misc/Unsafe", "getByte", "(Ljava/lang/Object;J)B") | ("jdk/internal/misc/Unsafe", "getByteVolatile", "(Ljava/lang/Object;J)B")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_get_byte(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.unsafe_get::<i8>(args, |v| Slot::int(v as i32), |s| Slot::int(s.as_int() as i8 as i32))
    }

    /// `("jdk/internal/misc/Unsafe", "putByte", "(Ljava/lang/Object;JB)V") | ("jdk/internal/misc/Unsafe", "putByteVolatile", "(Ljava/lang/Object;JB)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_put_byte(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let value = args.params[2].as_int() as i8;
        self.unsafe_put(args, value, Slot::int(value as i32))
    }

    /// `("jdk/internal/misc/Unsafe", "getChar", "(Ljava/lang/Object;J)C") | ("jdk/internal/misc/Unsafe", "getCharVolatile", "(Ljava/lang/Object;J)C")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_get_char(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.unsafe_get::<u16>(args, |v| Slot::int(v as i32), |s| Slot::int(s.as_int()))
    }

    /// `("jdk/internal/misc/Unsafe", "putChar", "(Ljava/lang/Object;JC)V") | ("jdk/internal/misc/Unsafe", "putCharVolatile", "(Ljava/lang/Object;JC)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_put_char(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let value = args.params[2].as_int() as u16;
        self.unsafe_put(args, value, Slot::int(value as i32))
    }

    /// `("jdk/internal/misc/Unsafe", "getShort", "(Ljava/lang/Object;J)S") | ("jdk/internal/misc/Unsafe", "getShortVolatile", "(Ljava/lang/Object;J)S")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_get_short(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        self.unsafe_get::<i16>(args, |v| Slot::int(v as i32), |s| Slot::int(s.as_int()))
    }

    /// `("jdk/internal/misc/Unsafe", "getShortUnaligned", "(Ljava/lang/Object;JZ)S")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_get_short_unaligned(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let big_endian = args.params[2].as_int() != 0;
        let addr = unsafe_address(args.params[0], args.params[1].as_long()) as *const i16;
        let val = unsafe { std::ptr::read_unaligned(addr) };
        Ok(Slot::int(if big_endian { i16::from_be(val) } else { i16::from_le(val) } as i32))
    }

    /// `("jdk/internal/misc/Unsafe", "putShort", "(Ljava/lang/Object;JS)V") | ("jdk/internal/misc/Unsafe", "putShortVolatile", "(Ljava/lang/Object;JS)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_put_short(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let value = args.params[2].as_int() as i16;
        self.unsafe_put(args, value, Slot::int(value as i32))
    }

    /// `("jdk/internal/misc/Unsafe", "park", "(ZJ)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_park(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let is_absolute = args.params[0].as_int() != 0;
        let time = args.params[1].as_long();
        // Publish PARKED/PARKED_TIMED (HotSpot Unsafe_Park does the same
        // via JavaThreadParkedState) so Thread.getState() reports
        // WAITING/TIMED_WAITING while we block — awaitWaitState-style
        // spin loops in tests/real code depend on observing it.
        use crate::native::native_dispatcher::java_thread_status as jts;
        let status = if time == 0 && !is_absolute { jts::PARKED } else { jts::PARKED_TIMED };
        self.set_thread_status(status);
        use crate::runtime::thread_statistics::WaitKind;
        self.statistics.begin(WaitKind::Park, 0);
        self.transition_to_native(true);
        self.sync.parker.park(is_absolute, time);
        self.transition_from_native();
        self.statistics.end(WaitKind::Park);
        self.unwind_if_shut_down();
        self.set_thread_status(jts::RUNNABLE);
        if self.sync.is_shutdown() {
            return Err(eyre!("thread shutdown"));
        }
        Ok(Slot::NONE)
    }

    /// `("jdk/internal/misc/Unsafe", "unpark", "(Ljava/lang/Object;)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_unpark(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let thread_ref = args.params[0].as_ref();
        // 1:1 HotSpot Unsafe::unpark — NEVER drop the permit. unpark_by_ref
        // arms the target's Parker if registered, else records a deferred
        // permit that `register` flushes, so an unpark that can't currently
        // resolve the target (unpark-before-register / ref not in table) is
        // remembered instead of silently lost (the cross-thread lost-wakeup
        // that stalls worldgen chunk-completion). Was: get_sync(...).map(
        // unpark) which dropped the permit on a lookup miss.
        vm_direct!(self, thread_registry).unpark_by_ref(thread_ref);
        Ok(Slot::NONE)
    }

    /// `("jdk/internal/misc/Unsafe", "ensureClassInitialized0", "(Ljava/lang/Class;)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_ensure_class_initialized0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let class_ref = args.params[0].as_ref();
        let class_name = vm!(self, heap).mirror_name(class_ref)?;
        if crate::utils::PrimitiveType::from_name(class_name).is_some() {
            return Ok(Slot::NONE);
        }
        self.init_class(class_name)?;
        Ok(Slot::NONE)
    }

    /// `("jdk/internal/misc/Unsafe", "throwException", "(Ljava/lang/Throwable;)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_throw_exception(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        // HotSpot: unsafe.cpp Unsafe_ThrowException — `magic` throw
        // that bypasses the JLS checked-exception rule. Just sets
        // the throwable as pending_exception and lets the dispatch
        // loop unwind it.
        let throwable = args.params[0].as_ref();
        self.pending_exception = Some(throwable);
        Ok(Slot::NONE)
    }

    /// `("jdk/internal/misc/Unsafe", "shouldBeInitialized0", "(Ljava/lang/Class;)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_should_be_initialized0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let class_ref = args.params[0].as_ref();
        let class_name = vm!(self, heap).mirror_name(class_ref)?;
        // HotSpot InstanceKlass::should_be_initialized() == !is_initialized(),
        // where the `initialized` state is reached ONLY on successful <clinit>.
        // An ERRONEOUS class (a class whose <clinit> threw, JVMS §5.5) is NOT
        // "initialized" — it's in the terminal error state — so it still
        // "should be initialized", and the follow-up ensureClassInitialized
        // re-raises NoClassDefFoundError. We fold erroneous into
        // fully_initialized+erroneous_classes, so a fully-init class that is
        // ALSO erroneous must report should_be_initialized=true. Otherwise
        // reflective access (MethodHandleAccessorFactory.ensureClassInitialized
        // gates on shouldBeInitialized) silently skips the init and never
        // throws — e.g. ObjectStreamClass.getDeclaredSUID's Field.getLong on
        // serialVersionUID of an erroneous class returned a value instead of
        // NCDFE (Mauve Serializable.BreakMeTestSer).
        let is_erroneous = vm!(self, erroneous_classes).contains(class_name);
        let class = vm!(self, heap)
            .get_class_from_class_obj(vm_mut!(self, class_loader), class_ref)?;
        let should_init = is_erroneous || !class.get_init();
        Ok(Slot::int(should_init as i32))
    }

    /// `("jdk/internal/misc/Unsafe", "copyMemory0", "(Ljava/lang/Object;JLjava/lang/Object;JJ)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_copy_memory0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        // Copy::conjoint_memory_atomic.
        let src = unsafe_address(args.params[0], args.params[1].as_long()) as *const u8;
        let dst = unsafe_address(args.params[2], args.params[3].as_long()) as *mut u8;
        unsafe { std::ptr::copy(src, dst, args.params[4].as_long() as usize); }
        Ok(Slot::NONE)
    }

    /// `("jdk/internal/misc/Unsafe", "setMemory0", "(Ljava/lang/Object;JJB)V")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_set_memory0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let dst = unsafe_address(args.params[0], args.params[1].as_long()) as *mut u8;
        let size = args.params[2].as_long() as usize;
        unsafe { std::ptr::write_bytes(dst, args.params[3].as_int() as u8, size); }
        Ok(Slot::NONE)
    }

    /// `("jdk/internal/misc/Unsafe", "compareAndSetInt", "(Ljava/lang/Object;JII)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_compare_and_set_int(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let obj_ref = args.params[0].as_ref();
        let offset = args.params[1].as_long();
        let expected = args.params[2].as_int();
        let new_val = args.params[3].as_int();
        // cmpxchg at the address.
        if let Some(addr) = self.unsafe_raw_address(args.params[0], offset) {
            let a = unsafe { &*(addr as *const std::sync::atomic::AtomicI32) };
            let ok = a.compare_exchange(expected, new_val, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst).is_ok();
            return Ok(Slot::int(ok as i32));
        }
        // SLOW PATH — static field on a Class mirror (offset is a static
        // index, not a byte offset). Statics live in ClassFile storage, not
        // the object heap, so the mutex + name-based access remains.
        let _cas_guard = vm_direct!(self, cas_lock).lock();
        let class = vm!(self, heap).mirror_class_mut(vm_mut!(self, class_loader), obj_ref)?;
        let field = class.get_static_field_by_offset(offset)?;
        let field_name = field.get_name();
        let current = class.get_static_field(field_name)?.as_int();
        if current == expected {
            class.put_static_field(field_name, Slot::int(new_val))?;
            Ok(Slot::int(1))
        } else {
            Ok(Slot::int(0))
        }
    }

    /// `("jdk/internal/misc/Unsafe", "compareAndExchangeInt", "(Ljava/lang/Object;JII)I")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_compare_and_exchange_int(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let obj_ref = args.params[0].as_ref();
        let offset = args.params[1].as_long();
        let expected = args.params[2].as_int();
        let new_val = args.params[3].as_int();
        // cmpxchg at the address.
        if let Some(addr) = self.unsafe_raw_address(args.params[0], offset) {
            let a = unsafe { &*(addr as *const std::sync::atomic::AtomicI32) };
            let w = match a.compare_exchange(expected, new_val, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst) { Ok(v) | Err(v) => v };
            return Ok(Slot::int(w));
        }
        // SLOW PATH — static field.
        let _cas_guard = vm_direct!(self, cas_lock).lock();
        let class = vm!(self, heap).mirror_class_mut(vm_mut!(self, class_loader), obj_ref)?;
        let field = class.get_static_field_by_offset(offset)?;
        let field_name = field.get_name();
        let current = class.get_static_field(field_name)?.as_int();
        if current == expected {
            class.put_static_field(field_name, Slot::int(new_val))?;
        }
        Ok(Slot::int(current))
    }

    /// `("jdk/internal/misc/Unsafe", "compareAndExchangeLong", "(Ljava/lang/Object;JJJ)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_compare_and_exchange_long(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let obj_ref = args.params[0].as_ref();
        let offset = args.params[1].as_long();
        let expected = args.params[2].as_long();
        let new_val = args.params[3].as_long();
        // cmpxchg at the address.
        if let Some(addr) = self.unsafe_raw_address(args.params[0], offset) {
            let a = unsafe { &*(addr as *const std::sync::atomic::AtomicI64) };
            let w = match a.compare_exchange(expected, new_val, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst) { Ok(v) | Err(v) => v };
            return Ok(Slot::long(w));
        }
        // SLOW PATH — static field (rare).
        let _cas_guard = vm_direct!(self, cas_lock).lock();
        let class = vm!(self, heap).mirror_class_mut(vm_mut!(self, class_loader), obj_ref)?;
        let field = class.get_static_field_by_offset(offset)?;
        let field_name = field.get_name();
        let current = class.get_static_field(field_name)?.as_long();
        if current == expected {
            class.put_static_field(field_name, Slot::long(new_val))?;
        }
        Ok(Slot::long(current))
    }

    /// `("jdk/internal/misc/Unsafe", "compareAndExchangeReference", "(Ljava/lang/Object;JLjava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_compare_and_exchange_reference(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let obj_ref = args.params[0].as_ref();
        let offset = args.params[1].as_long();
        let expected = args.params[2];
        let new_val = args.params[3];
        let new_type = if new_val.is_null() { Slot::NULL } else { Slot::obj_ref(new_val.as_ref()) };
        // HOT PATH — hardware CAS (no lock).
        if let Some(addr) = self.unsafe_raw_address(args.params[0], offset) {
            let (witness, _ok) = unsafe { cas_reference(addr, expected, new_type) };
            return Ok(witness);
        }
        // SLOW PATH — static field.
        let _cas_guard = vm_direct!(self, cas_lock).lock();
        let class = vm!(self, heap).mirror_class_mut(vm_mut!(self, class_loader), obj_ref)?;
        let field = class.get_static_field_by_offset(offset)?;
        let field_name = field.get_name();
        let current_slot = {
            let s = class.get_static_field(field_name)?;
            Slot::obj_ref(s.as_ref())
        };
        if current_slot == expected {
            class.put_static_field(field_name, new_type)?;
        }
        Ok(Slot::obj_ref(current_slot.as_ref()))
    }

    /// `("jdk/internal/misc/Unsafe", "compareAndSetReference", "(Ljava/lang/Object;JLjava/lang/Object;Ljava/lang/Object;)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_compare_and_set_reference(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let obj_ref = args.params[0].as_ref();
        let offset = args.params[1].as_long();
        let expected_value = args.params[2].as_ref();
        let new_value = args.params[3];
        let new_type = if new_value.is_null() {
            Slot::NULL
        } else {
            Slot::obj_ref(new_value.as_ref())
        };
        // NOTE on the expected encoding: a reference slot is a raw oop
        // address (Slot::obj_ref) or NULL(0); the incoming expected param
        // is already in that encoding, so a full-slot hardware CAS
        // compares exactly the reference identity — 1:1 HotSpot.
        let expected_slot = if expected_value == 0 { Slot::NULL } else { Slot::obj_ref(expected_value) };
        // HOT PATHS — hardware CAS (see compareAndSetInt). This is the
        // ConcurrentHashMap.casTabAt / AtomicReference fast path.
        if obj_ref != 0 {
            if let Some(addr) = self.unsafe_raw_address(args.params[0], offset) {
                let (_, ok) = unsafe { cas_reference(addr, expected_slot, new_type) };
                return Ok(Slot::int(ok as i32));
            }
        }
        // SLOW PATH — static field on a Class mirror.
        let _cas_guard = vm_direct!(self, cas_lock).lock();
        let class = vm!(self, heap).mirror_class_mut(vm_mut!(self, class_loader), obj_ref)?;
        let field = class.get_static_field_by_offset(offset)?;
        let field_name = field.get_name();
        let field_value = class.get_static_field(field_name)?.as_ref();
        let status = if field_value == expected_value {
            class.put_static_field(field_name, new_type)?;
            true
        } else { false };
        std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
        Ok(Slot::int(status as i32))
    }

    /// `("jdk/internal/misc/Unsafe", "compareAndSetLong", "(Ljava/lang/Object;JJJ)Z")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unsafe_compare_and_set_long(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let obj_ref = args.params[0].as_ref();
        let offset = args.params[1].as_long();
        let expected_value = args.params[2].as_long();
        let new_value = args.params[3].as_long();
        // cmpxchg at the address.
        if let Some(addr) = self.unsafe_raw_address(args.params[0], offset) {
            let a = unsafe { &*(addr as *const std::sync::atomic::AtomicI64) };
            let ok = a.compare_exchange(expected_value, new_value, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst).is_ok();
            return Ok(Slot::int(ok as i32));
        }
        // SLOW PATH — static field on a Class mirror.
        let _cas_guard = vm_direct!(self, cas_lock).lock();
        let class = vm!(self, heap).mirror_class_mut(vm_mut!(self, class_loader), obj_ref)?;
        let field = class.get_static_field_by_offset(offset)?;
        let field_name = field.get_name();
        let field_value = class.get_static_field(field_name)?.as_long();
        let status = if field_value == expected_value {
            class.put_static_field(field_name, Slot::long(new_value))?;
            true
        } else { false };
        std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
        Ok(Slot::int(status as i32))
    }

    /// `("java/io/UnixFileSystem", "getNameMax0", "(Ljava/lang/String;)J")`
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_unix_file_system_get_name_max0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let path_ref = args.params[0].as_ref();
        let path_str = vm!(self, heap).get_string(path_ref)?;
        let cstr = std::ffi::CString::new(path_str)?;
        let len = unsafe { libc::pathconf(cstr.as_ptr(), libc::_PC_NAME_MAX) };
        let rv = if len != -1 { len as i64 } else { 255 };
        Ok(Slot::long(rv))
    }

    /// `("sun/nio/ch/EventFD", "eventfd0", "()I")`
    #[cfg(target_os = "linux")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_event_fd_eventfd0(&mut self, _args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let efd = unsafe { libc::eventfd(0, 0) };
        if efd == -1 {
            let errno = crate::utils::errno();
            self.pending_exception = Some(self.alloc_exception_msg(
                "java/io/IOException",
                &format!("eventfd failed: errno {}", errno)).0);
            return Ok(Slot::NONE);
        }
        Ok(Slot::int(efd))
    }

    /// `("sun/nio/ch/EventFD", "set0", "(I)I")`
    #[cfg(target_os = "linux")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_event_fd_set0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let efd = args.params[0].as_int();
        let one: u64 = 1;
        let rv = self.blocking_native(true, || unsafe { libc::write(efd, &one as *const u64 as *const libc::c_void, 8) });
        Ok(Slot::int(rv as i32))
    }

    /// `("sun/nio/ch/EPoll", "wait", "(IJII)I")`
    #[cfg(target_os = "linux")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_e_poll_wait(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        // EPoll.c: epoll_wait; -1 timeout blocks indefinitely (Netty's
        // selector loop). Same safepoint-safe discipline as KQueue.poll.
        let epfd = args.params[0].as_int();
        let address = args.params[1].as_long();
        let numfds = args.params[2].as_int();
        let timeout_ms = args.params[3].as_int();
        let events = address as usize as *mut libc::epoll_event;
        let res = self.blocking_native(true, || unsafe { libc::epoll_wait(epfd, events, numfds, timeout_ms) });
        if res == -1 {
            let errno = crate::utils::errno();
            if errno == libc::EINTR {
                return Ok(Slot::int(libc::EINTR));
            }
            self.pending_exception = Some(self.alloc_exception_msg(
                "java/io/IOException",
                &format!("epoll_wait failed: errno {}", errno)).0);
            return Ok(Slot::NONE);
        }
        Ok(Slot::int(res))
    }

    /// `("sun/nio/ch/KQueue", "poll", "(IJIJ)I")`
    #[cfg(target_os = "macos")]
    #[allow(unused_variables, unreachable_code)]
    pub(crate) fn nat_k_queue_poll(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, descriptor: &str) -> Result<Slot> {
        let kqfd = args.params[0].as_int();
        let address = args.params[1].as_long();
        let nevents = args.params[2].as_int();
        let timeout_ms = args.params[3].as_long();
        let events = address as usize as *mut libc::kevent;
        // kevent with a negative timeout blocks the thread in the kernel
        // indefinitely (Netty's selector loop). Like Unsafe.park and
        // Object.wait, mark the thread safepoint-safe across the blocking
        // syscall so a GC coordinator never waits on it forever — without
        // this, the thread stays IN_JAVA while parked in the kernel and
        // the stop-the-world wait loop deadlocks. (No-op without gc/tlab.)
        self.transition_to_native(true);
        let res = if timeout_ms < 0 {
            unsafe {
                libc::kevent(kqfd, std::ptr::null(), 0, events, nevents,
                    std::ptr::null())
            }
        } else {
            let ts = libc::timespec {
                tv_sec: (timeout_ms / 1000) as libc::time_t,
                tv_nsec: ((timeout_ms % 1000) * 1_000_000) as libc::c_long,
            };
            unsafe {
                libc::kevent(kqfd, std::ptr::null(), 0, events, nevents,
                    &ts as *const _)
            }
        };
        self.transition_from_native();
        if res == -1 {
            let errno = crate::utils::errno();
            self.pending_exception = Some(self.alloc_exception_msg(
                "java/io/IOException",
                &format!("kevent failed: errno {}", errno)).0);
            return Ok(Slot::NONE);
        }
        Ok(Slot::int(res))
    }

    /// Pop the arguments of a native call (the signature handler).
    ///
    /// Walks `descriptor`'s parameter list, pops each parameter off the
    /// operand stack (cat-2 collapsed to one Slot), then optionally pops the
    /// receiver. Order on the stack at entry (top-of-stack rightmost):
    ///
    ///   [receiver?, p1, p2, ..., pN]
    ///
    /// Returns args in declaration order: `params[0] = p1`, etc.
    ///
    /// `is_static = true` means no receiver is on the stack (invokestatic
    /// dispatch leaves only the args). `is_static = false` means the
    /// receiver is below the args and must be popped last.
    #[cfg(test)]
    pub(crate) fn pop_native_args(
        &mut self,
        descriptor: &str,
        is_static: bool,
    ) -> Result<NativeArgs> {
        self.pop_native_args_sig(&NativeSignature::parse(descriptor), is_static)
    }

    /// Signature handler for a linked native: read the receiver and the
    /// parameters in place per the precomputed layout (receiver lowest, a
    /// cat-2 value in the lower of its two slots), then drop them from the
    /// operand stack.
    #[inline(always)]
    pub(crate) fn pop_native_args_sig(
        &mut self,
        sig: &NativeSignature,
        is_static: bool,
    ) -> Result<NativeArgs> {
        let nslots = sig.nslots as usize + (!is_static) as usize;
        let frame = self.frames.last_mut()
            .ok_or_else(|| eyre!(crate::runtime::errors::InternalError::FrameNotFound))?;
        if frame.stack_len() < nslots {
            return Err(eyre!("pop_native_args: operand stack underflow ({} slots needed)", nslots));
        }
        let buf = self.arena.buf();
        let base = frame.stack_top - nslots;
        frame.stack_top = base;
        let mut pos = base;
        let receiver = if is_static { None } else { pos += 1; Some(buf[base].as_ref()) };
        let n = sig.nparams as usize;
        // No cat-2 parameter: the parameters are the stack slots as they are.
        let params: smallvec::SmallVec<[Slot; 6]> = if sig.nslots as usize == n {
            smallvec::SmallVec::from_slice(&buf[pos..pos + n])
        } else {
            let mut params = smallvec::SmallVec::with_capacity(n);
            for i in 0..n {
                params.push(buf[pos]);
                pos += 1 + sig.is_wide(i) as usize;
            }
            params
        };

        Ok(NativeArgs { receiver, params })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::jvm::JVM;

    fn jvm() -> JVM {
        JVM::mock("tests/classes/", vec![], true).unwrap()
    }

    fn push_dummy_frame(jvm: &mut JVM) {
        // Any class with a void method works as a host frame for stack ops.
        jvm.push_frame_from_class("TestStaticNativeStack",
            "testReceiverUnderStaticNative", "()I", &[]).unwrap();
    }

    #[test]
    fn static_no_args() {
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        let args = jvm.pop_native_args("()V", true).unwrap();
        assert!(args.receiver.is_none());
        assert!(args.params.is_empty());
    }

    #[test]
    fn instance_no_args_pops_receiver() {
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        jvm.push_stack(Slot::obj_ref(42)).unwrap();
        let args = jvm.pop_native_args("()V", false).unwrap();
        assert_eq!(args.receiver, Some(42));
        assert!(args.params.is_empty());
    }

    #[test]
    fn static_int_arg() {
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        jvm.push_stack(Slot::int(123)).unwrap();
        let args = jvm.pop_native_args("(I)V", true).unwrap();
        assert!(args.receiver.is_none());
        assert_eq!(args.params.len(), 1);
        assert_eq!(args.params[0].as_int(), 123);
    }

    #[test]
    fn instance_long_arg_collapses_cat2() {
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        jvm.push_stack(Slot::obj_ref(7)).unwrap(); // receiver
        jvm.push_stack_cat2(Slot::long(0x1234_5678_DEAD_BEEFi64)).unwrap();
        let args = jvm.pop_native_args("(J)V", false).unwrap();
        assert_eq!(args.receiver, Some(7));
        assert_eq!(args.params.len(), 1);
        assert_eq!(args.params[0].as_long(), 0x1234_5678_DEAD_BEEFu64 as i64);
    }

    #[test]
    fn mixed_args_in_declaration_order() {
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        // (I, J, Object, D)V — push in caller order: int, long, ref, double.
        jvm.push_stack(Slot::int(11)).unwrap();
        jvm.push_stack_cat2(Slot::long(22)).unwrap();
        jvm.push_stack(Slot::obj_ref(33)).unwrap();
        jvm.push_stack_cat2(Slot::double(4.4)).unwrap();
        let args = jvm.pop_native_args(
            "(IJLjava/lang/Object;D)V", true).unwrap();
        assert!(args.receiver.is_none());
        assert_eq!(args.params.len(), 4);
        assert_eq!(args.params[0].as_int(), 11);
        assert_eq!(args.params[1].as_long(), 22);
        assert_eq!(args.params[2].as_ref(), 33);
        assert_eq!(args.params[3].as_double(), 4.4);
    }

    #[test]
    fn signature_layout() {
        // [J and Ljava/Dummy; are one slot; J and D are two.
        let sig = NativeSignature::parse("([JLjava/lang/Double;JID[[DLJ;)J");
        assert_eq!(sig.nparams, 7);
        assert_eq!(sig.nslots, 1 + 1 + 2 + 1 + 2 + 1 + 1);
        let wide: Vec<bool> = (0..7).map(|i| sig.is_wide(i)).collect();
        assert_eq!(wide, [false, false, true, false, true, false, false]);
        assert_eq!(sig.ret(), b'J');
        let v = NativeSignature::parse("()V");
        assert_eq!((v.nparams, v.nslots, v.ret()), (0, 0, b'V'));
        assert_eq!(NativeSignature::parse("(I)[Ljava/lang/Object;").ret(), b'[');
        // Bits past the first word (parameter 70 is a long).
        let many = format!("({}J)V", "I".repeat(70));
        let m = NativeSignature::parse(&many);
        assert!(m.is_wide(70) && !m.is_wide(69));
        assert_eq!(m.nslots, 72);
    }

    #[test]
    fn return_void_pushes_nothing() {
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        let before = jvm.frames.last().unwrap().stack_top;
        jvm.push_native_result(Slot::NONE, "()V").unwrap();
        let after = jvm.frames.last().unwrap().stack_top;
        assert_eq!(after, before);
    }

    #[test]
    fn return_long_pushes_two_slots() {
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        let before = jvm.frames.last().unwrap().stack_top;
        jvm.push_native_result(Slot::long(0x77), "()J").unwrap();
        let after = jvm.frames.last().unwrap().stack_top;
        assert_eq!(after, before + 2);
    }

    #[test]
    fn return_int_pushes_one_slot() {
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        let before = jvm.frames.last().unwrap().stack_top;
        jvm.push_native_result(Slot::int(42), "()I").unwrap();
        let after = jvm.frames.last().unwrap().stack_top;
        assert_eq!(after, before + 1);
    }

    // ─── End-to-end smoke for call_native ───────────────────────────────
    //
    // For each shape of native we've migrated, set up the operand stack
    // exactly as the bytecode dispatcher would, route through
    // call_native (signature handler + result handler), then assert the
    // stack is balanced (caller's pre-call slots untouched, return pushed
    // with the correct width). Catches the bug class where a handler
    // accidentally pops or pushes the wrong number of slots.

    fn dispatch(
        jvm: &mut JVM, is_static: bool,
        cls: &str, name: &str, desc: &str,
    ) {
        jvm.call_native(is_static, cls, name, desc)
            .unwrap_or_else(|e| panic!("{}.{}{} failed: {e}", cls, name, desc));
    }

    #[test]
    fn smoke_static_no_args_long() {
        // System.currentTimeMillis()J — static, no args, returns long.
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        // Marker slot underneath, to detect over-pop.
        jvm.push_stack(Slot::int(0xCAFEBABE_u32 as i32)).unwrap();
        let before = jvm.frames.last().unwrap().stack_top;

        dispatch(&mut jvm, true, "java/lang/System", "currentTimeMillis", "()J");

        // Long return = 2 slots up. Marker still intact.
        let after = jvm.frames.last().unwrap().stack_top;
        assert_eq!(after, before + 2, "currentTimeMillis didn't push 2 slots");
        // Top-of-stack is the long; below that, our marker should still be 0xCAFEBABE.
        let buf = jvm.arena.buf();
        let marker = buf[before - 1].as_int();
        assert_eq!(marker as u32, 0xCAFEBABE,
            "currentTimeMillis over-popped — marker corrupted");
    }

    #[test]
    fn smoke_instance_no_args_int() {
        // Runtime.availableProcessors()I — instance, no args, returns int.
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        jvm.push_stack(Slot::int(0x55555555)).unwrap(); // marker
        jvm.push_stack(Slot::obj_ref(99)).unwrap();     // Runtime receiver
        let before = jvm.frames.last().unwrap().stack_top;

        dispatch(&mut jvm, false, "java/lang/Runtime", "availableProcessors", "()I");

        // Receiver popped (-1), int pushed (+1). Net: 0.
        let after = jvm.frames.last().unwrap().stack_top;
        assert_eq!(after, before, "availableProcessors net-balance wrong");
        let buf = jvm.arena.buf();
        // Marker is now at before-2 because receiver was popped.
        let marker = buf[before - 2].as_int();
        assert_eq!(marker, 0x55555555,
            "availableProcessors over-popped — marker corrupted");
    }

    #[test]
    fn smoke_static_no_args_void() {
        // A constant of the selector's system call is the simplest static-int-return; use it
        // to verify static + Int return on a real handler. For pure void
        // we'd want a static native, and the Unsafe.fence() is closer
        // (instance void, but still pops nothing extra).
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        jvm.push_stack(Slot::int(0xDEADBEEF_u32 as i32)).unwrap(); // marker
        let before = jvm.frames.last().unwrap().stack_top;

        #[cfg(target_os = "macos")]
        let (class, name) = ("sun/nio/ch/KQueue", "identOffset");
        #[cfg(target_os = "linux")]
        let (class, name) = ("sun/nio/ch/EPoll", "dataOffset");
        dispatch(&mut jvm, true, class, name, "()I");

        let after = jvm.frames.last().unwrap().stack_top;
        assert_eq!(after, before + 1, "{name} didn't push 1 slot");
        let buf = jvm.arena.buf();
        assert_eq!(buf[before - 1].as_int() as u32, 0xDEADBEEF,
            "{name} over-popped");
    }

    #[test]
    fn smoke_instance_void_with_arg() {
        // Unsafe.freeMemory0(long)V — instance, cat-2 arg, void return.
        // Pop receiver (-1) + 2 long slots (-2). Net: -3 slots.
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        jvm.push_stack(Slot::int(0x42424242)).unwrap(); // marker
        jvm.push_stack(Slot::obj_ref(7)).unwrap();      // Unsafe receiver
        jvm.push_stack_cat2(Slot::long(0)).unwrap();    // address=0 → no-op free
        let before = jvm.frames.last().unwrap().stack_top;

        dispatch(&mut jvm, false, "jdk/internal/misc/Unsafe", "freeMemory0", "(J)V");

        let after = jvm.frames.last().unwrap().stack_top;
        // Net: -3 (receiver+2-slot long), +0 (void return).
        assert_eq!(after, before - 3, "freeMemory0 didn't pop 3 slots");
        let buf = jvm.arena.buf();
        // Marker is now at the new top.
        let marker = buf[after - 1].as_int();
        assert_eq!(marker as u32, 0x42424242,
            "freeMemory0 over-popped — marker corrupted");
    }

    #[test]
    fn smoke_unknown_native_is_an_error() {
        // A native with no registered implementation must surface as an
        // error (UnsatisfiedLinkError territory), never a silent no-op.
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        let rv = jvm.call_native(true, "this/Class/Definitely", "doesNotExist", "()V");
        assert!(rv.is_err(),
            "dispatcher unexpectedly handled an unknown native");
    }

    // ─── Shape-coverage matrix (Step 5) ────────────────────────────────
    //
    // Each test below targets one signature shape that wasn't covered by
    // the original 5 smoke tests. The shapes are taken from real handlers
    // we've migrated, so the coverage doubles as regression protection
    // against drift in any of those handlers.
    //
    // Convention: every test plants a `Slot::int(MARKER)` slot below the
    // call args and asserts (a) the post-call stack delta matches the
    // descriptor's expectation, (b) the marker survived (no over-pop),
    // (c) the return value lives where it should.

    const MARKER: i32 = 0x12345678;

    fn assert_marker_survived(jvm: &JVM, before_marker_idx: usize) {
        let buf = jvm.arena.buf();
        assert_eq!(buf[before_marker_idx].as_int(), MARKER,
            "marker slot at {} corrupted — handler over-popped or wrote past its frame",
            before_marker_idx);
    }

    #[test]
    fn shape_static_args_with_ref_returns_int() {
        // sun/nio/ch/IOUtil.fdVal(Ljava/io/FileDescriptor;)I — static,
        // one ref arg, int return. Exercises ref-arg marshalling.
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        // Need an actual FileDescriptor with `fd` field set.
        let fd_obj = vm!(jvm, heap)
            .alloc_obj(vm_mut!(jvm, class_loader), "java/io/FileDescriptor").unwrap();
        vm!(jvm, heap).get_obj_view(fd_obj).unwrap()
            .put_field("fd", Slot::int(42)).unwrap();
        jvm.push_stack(Slot::int(MARKER)).unwrap();
        let marker_idx = jvm.frames.last().unwrap().stack_top - 1;
        jvm.push_stack(Slot::obj_ref(fd_obj)).unwrap();
        let before = jvm.frames.last().unwrap().stack_top;

        dispatch(&mut jvm, true, "sun/nio/ch/IOUtil", "fdVal",
            "(Ljava/io/FileDescriptor;)I");

        let after = jvm.frames.last().unwrap().stack_top;
        // Net: -1 (ref arg) + 1 (int return) = 0.
        assert_eq!(after, before, "fdVal stack-delta wrong");
        assert_eq!(jvm.arena.buf()[after - 1].as_int(), 42,
            "fdVal didn't push the FD value");
        assert_marker_survived(&jvm, marker_idx);
    }

    #[test]
    fn shape_static_returns_ref() {
        // Need a handler that returns Ref to test the ref-return path.
        // jdk/internal/misc/Unsafe.staticFieldBase0 returns Object — the
        // Class<?> mirror itself. Build a Field stub with a `clazz` slot.
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);

        // Fake Field instance with a clazz field set.
        let fake_class_ref: ju4 = 0x2700; // aligned like an object
        let field_obj = jvm.new_instance("java/lang/reflect/Field").unwrap();
        vm!(jvm, heap).get_obj_view(field_obj).unwrap()
            .put_field("clazz", Slot::obj_ref(fake_class_ref)).unwrap();

        jvm.push_stack(Slot::int(MARKER)).unwrap();
        let marker_idx = jvm.frames.last().unwrap().stack_top - 1;
        jvm.push_stack(Slot::obj_ref(7)).unwrap();          // Unsafe receiver
        jvm.push_stack(Slot::obj_ref(field_obj)).unwrap();  // Field arg
        let before = jvm.frames.last().unwrap().stack_top;

        dispatch(&mut jvm, false, "jdk/internal/misc/Unsafe", "staticFieldBase0",
            "(Ljava/lang/reflect/Field;)Ljava/lang/Object;");

        let after = jvm.frames.last().unwrap().stack_top;
        // Net: -1 receiver -1 ref arg +1 ref return = -1.
        assert_eq!(after, before - 1, "staticFieldBase0 stack-delta wrong");
        assert_eq!(jvm.arena.buf()[after - 1].as_ref(), fake_class_ref,
            "staticFieldBase0 didn't push the clazz ref");
        assert_marker_survived(&jvm, marker_idx);
    }

    #[test]
    fn shape_pending_exception_pushes_nothing() {
        // KQueue.create()I sets pending_exception when kqueue() fails.
        // We can't easily force kqueue() to fail in a unit test, but we
        // CAN verify the contract that a pending exception suppresses the
        // result push: set one and drive push_native_result directly.
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        jvm.push_stack(Slot::int(MARKER)).unwrap();
        let before = jvm.frames.last().unwrap().stack_top;

        jvm.pending_exception = Some(1);
        jvm.push_native_result(Slot::int(-1), "()I").unwrap();
        jvm.pending_exception = None;

        let after = jvm.frames.last().unwrap().stack_top;
        assert_eq!(after, before,
            "pending exception pushed result slots — should be a no-op");
    }

    #[test]
    fn shape_multiple_cat2_args() {
        // Unsafe.compareAndSetLong(Object, J, J, J)Z — mixed:
        // ref + 3 cat-2 longs + bool return. Stress-tests cat-2 stride.
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        // Null base = absolute native address (HotSpot Unsafe_CompareAndSetLong),
        // so CAS a real off-heap long and check both the marshalled operands
        // (offset / expected / new, each cat-2) and the result.
        let cell = Box::new(std::sync::atomic::AtomicI64::new(0x1111));
        let addr = cell.as_ptr() as i64;

        jvm.push_stack(Slot::int(MARKER)).unwrap();
        let marker_idx = jvm.frames.last().unwrap().stack_top - 1;
        jvm.push_stack(Slot::obj_ref(7)).unwrap();      // Unsafe receiver
        jvm.push_stack(Slot::NULL).unwrap();            // obj arg = null → native address
        jvm.push_stack_cat2(Slot::long(addr)).unwrap();     // offset
        jvm.push_stack_cat2(Slot::long(0x1111)).unwrap();   // expected
        jvm.push_stack_cat2(Slot::long(0x2222)).unwrap();   // new

        dispatch(&mut jvm, false, "jdk/internal/misc/Unsafe", "compareAndSetLong",
            "(Ljava/lang/Object;JJJ)Z");
        assert_eq!(jvm.pop_stack().unwrap().as_int(), 1, "CAS must succeed");
        assert_eq!(cell.load(std::sync::atomic::Ordering::SeqCst), 0x2222);
        assert_marker_survived(&jvm, marker_idx);
    }

    #[test]
    fn shape_args_in_correct_order() {
        // Regression for "params reversed". pop_native_args reverses
        // internally; test the contract directly. We set up an instance
        // call with distinguishable cat-1 / cat-2 / cat-1 args and check
        // that params[0..3] are in declaration order, not reverse order.
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        jvm.push_stack(Slot::obj_ref(11)).unwrap();      // receiver
        jvm.push_stack(Slot::int(0xAA)).unwrap();        // params[0] = I
        jvm.push_stack_cat2(Slot::long(0xBBBB)).unwrap();// params[1] = J
        jvm.push_stack(Slot::int(0xCC)).unwrap();        // params[2] = I

        let args = jvm.pop_native_args("(IJI)V", false).unwrap();
        assert_eq!(args.receiver, Some(11));
        assert_eq!(args.params.len(), 3);
        assert_eq!(args.params[0].as_int(), 0xAA,
            "params[0] is not the leftmost descriptor arg — order reversed");
        assert_eq!(args.params[1].as_long(), 0xBBBB,
            "params[1] cat-2 not collapsed correctly");
        assert_eq!(args.params[2].as_int(), 0xCC,
            "params[2] is not the rightmost descriptor arg");
    }

    #[test]
    fn shape_static_returns_double() {
        // Drive a double result directly to assert push_native_result puts
        // it as 2 cat-2 slots and the bit-pattern is preserved.
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        jvm.push_stack(Slot::int(MARKER)).unwrap();
        let marker_idx = jvm.frames.last().unwrap().stack_top - 1;
        let before = jvm.frames.last().unwrap().stack_top;

        jvm.push_native_result(Slot::double(std::f64::consts::PI), "()D").unwrap();

        let after = jvm.frames.last().unwrap().stack_top;
        assert_eq!(after, before + 2, "double didn't push 2 slots");
        let buf = jvm.arena.buf();
        assert_eq!(buf[before].as_double(), std::f64::consts::PI);
        assert_marker_survived(&jvm, marker_idx);
    }

    #[test]
    fn shape_static_returns_float() {
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        jvm.push_stack(Slot::int(MARKER)).unwrap();
        let marker_idx = jvm.frames.last().unwrap().stack_top - 1;
        let before = jvm.frames.last().unwrap().stack_top;

        jvm.push_native_result(Slot::float(2.75_f32), "()F").unwrap();

        let after = jvm.frames.last().unwrap().stack_top;
        assert_eq!(after, before + 1, "float didn't push 1 slot");
        let buf = jvm.arena.buf();
        assert_eq!(buf[before].as_float(), 2.75_f32);
        assert_marker_survived(&jvm, marker_idx);
    }

    #[test]
    fn shape_static_returns_null_ref() {
        // Ref(0) should land as Slot::NULL (raw u64 = 0), not as a ref
        // into the heap; drive the result handler directly.
        let mut jvm = jvm();
        push_dummy_frame(&mut jvm);
        let before = jvm.frames.last().unwrap().stack_top;

        jvm.push_native_result(Slot::NULL, "()Ljava/lang/Object;").unwrap();

        let after = jvm.frames.last().unwrap().stack_top;
        assert_eq!(after, before + 1);
        let buf = jvm.arena.buf();
        assert!(buf[before].is_null(),
            "Ref(0) didn't land as Slot::NULL");
    }
}
