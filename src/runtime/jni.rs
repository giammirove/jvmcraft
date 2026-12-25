//! The Java Native Interface (prims/jni.cpp): the functions that native code gets in its
//! JNIEnv, and the way into native code and back.
//!
//! A thread in native code has no access to the heap, so that a collection doesn't wait for
//! it. `entry` gives it back for the time of a JNI function. Native code only sees handles
//! (`jni_handles`).

use std::cell::Cell;
use std::ffi::{c_char, c_void, CStr, VaList};
use std::sync::atomic::Ordering;
use std::sync::OnceLock;

use color_eyre::eyre::{eyre, Report, Result};

use super::jni_handles::{resolve, JObject};
use super::jvm::{vm, vm_mut, JavaThread, RegisteredThread};
use super::sync::VmState;
use super::types::{self, ElemType, Slot};
use crate::class_loader::class_file::{ClassFile, FieldEntry, ResolvedStaticEntry, TosState};
use crate::class_loader::methods::MethodInfo;
use crate::native::native_args::NativeArgs;
use crate::utils::{ju4, PrimitiveType};

const JNI_OK: i32 = 0;
const JNI_ERR: i32 = -1;
const JNI_EDETACHED: i32 = -2;
const JNI_EVERSION: i32 = -3;
const JNI_COMMIT: i32 = 1;
const JNI_ABORT: i32 = 2;
const JNI_VERSION_24: i32 = 0x0018_0000;

type Env = *mut c_void;
/// A jclass, jstring, ...: all of them are handles.
type JClass = JObject;
type CStrPtr = *const c_char;
/// A jmethodID is the method, which stays as long as the VM.
type MethodId = *const MethodInfo;

// ---------------------------------------------------------------------------
// Into native code and back
// ---------------------------------------------------------------------------

thread_local! {
    /// The Java thread of this OS thread, while it is in native code.
    static CURRENT: Cell<*mut JavaThread> = const { Cell::new(std::ptr::null_mut()) };
    /// The native code that runs is what attached this thread: no Java method called it.
    static IS_ATTACHED: Cell<bool> = const { Cell::new(false) };
}

fn to_native(jt: &mut JavaThread) {
    jt.transition_to_native(false);
}

fn from_native(jt: &mut JavaThread) {
    jt.transition_from_native();
}

/// Runs native code with its own local references: `prepare` makes those that it gets, `call`
/// is that code, and `finish` has the last use of what it returns.
pub(crate) fn call_native<A, R, T>(
    jt: &mut JavaThread,
    prepare: impl FnOnce(&mut JavaThread) -> Result<A>,
    call: impl FnOnce(A) -> R,
    finish: impl FnOnce(R) -> T,
) -> Result<T> {
    let saved = jt.jni_handles.enter_native();
    let result = prepare(jt).map(|args| {
        let previous = CURRENT.replace(jt);
        let was_attached = IS_ATTACHED.replace(false);
        to_native(jt);
        let result = call(args);
        from_native(jt);
        CURRENT.set(previous);
        IS_ATTACHED.set(was_attached);
        finish(result)
    });
    jt.jni_handles.leave_native(saved);
    result
}

/// JavaThread::thread_from_jni_environment
unsafe fn current<'a>() -> &'a mut JavaThread {
    let jt = CURRENT.get();
    if jt.is_null() { fatal("a JNI function was called on a thread that isn't attached to the VM"); }
    unsafe { &mut *jt }
}

fn fatal(message: &str) -> ! {
    eprintln!("FATAL ERROR in native method: {message}");
    std::process::abort()
}

/// JNI_ENTRY: runs a JNI function. An error becomes the pending exception, and its result is
/// then the default. An exception that was pending before stays, unless there is a new one.
unsafe fn entry<R: Default>(f: impl FnOnce(&mut JavaThread) -> Result<R>) -> R {
    let jt = unsafe { current() };
    from_native(jt);
    let result = {
        let preserved = jt.pending_exception.take().map(|e| jt.gc_root(e));
        let result = f(jt).unwrap_or_else(|e| {
            jt.pending_exception = Some(jt.report_to_exception(&e).0);
            R::default()
        });
        if let (Some(e), None) = (preserved, jt.pending_exception) { jt.pending_exception = Some(e.get()); }
        result
    };
    to_native(jt);
    result
}

/// UpcallLinker::on_entry and on_exit: runs Java code for C code that has called an upcall stub, on
/// a thread that may not be attached yet.
///
/// SAFETY: `vm` is from `java_vm`.
pub(crate) unsafe fn upcall(vm: *const c_void, f: impl FnOnce(&mut JavaThread) -> Result<Slot>) -> Slot {
    if CURRENT.get().is_null() {
        let mut env = std::ptr::null();
        if unsafe { attach(vm as *mut c_void, &mut env, std::ptr::null(), true) } != JNI_OK { fatal("could not attach a thread for an upcall"); }
        // Which detaches it when it ends.
        UPCALL_THREAD.with(|_| ());
    }
    let jt = unsafe { current() };
    from_native(jt);
    let handles = jt.jni_handles.enter_native();
    jt.pending_exception = None;
    let result = f(jt).unwrap_or_else(|e| {
        jt.pending_exception = Some(jt.report_to_exception(&e).0);
        Slot::NONE
    });
    // UpcallLinker::handle_uncaught_exception. The class library has a handler around the target.
    if let Some(e) = jt.pending_exception {
        let class = vm!(jt, heap).get_obj_view(e).map(|e| e.get_classname().to_string()).unwrap_or_default();
        fatal(&format!("uncaught exception in an upcall: {class}"));
    }
    jt.jni_handles.leave_native(handles);
    to_native(jt);
    result
}

/// UpcallContext
struct UpcallThread;
impl Drop for UpcallThread {
    fn drop(&mut self) { unsafe { detach_current_thread(std::ptr::null_mut()); } }
}
thread_local! { static UPCALL_THREAD: UpcallThread = const { UpcallThread }; }

/// JNI_ENTRY_NO_PRESERVE, for a function that can't throw.
unsafe fn entry_no_preserve<R>(f: impl FnOnce(&mut JavaThread) -> R) -> R {
    let jt = unsafe { current() };
    from_native(jt);
    let result = f(jt);
    to_native(jt);
    result
}

fn exception(jt: &mut JavaThread, class: &str, message: &str) -> Report { jt.alloc_exception_msg(class, message).into() }

fn null_pointer(jt: &mut JavaThread) -> Report { jt.alloc_exception("java/lang/NullPointerException").into() }

/// JNIHandles::resolve_non_null. For null HotSpot crashes here.
unsafe fn resolve_non_null(jt: &mut JavaThread, handle: JObject) -> Result<ju4> {
    match unsafe { resolve(handle) } { 0 => Err(null_pointer(jt)), oop => Ok(oop) }
}

/// Modified UTF-8. Without a pointer it is empty.
unsafe fn utf8<'a>(s: CStrPtr) -> std::borrow::Cow<'a, str> {
    if s.is_null() { return "".into(); }
    // SAFETY: the caller has a string that ends with 0.
    let bytes = unsafe { CStr::from_ptr(s) }.to_bytes();
    match std::str::from_utf8(bytes) {
        Ok(s) => s.into(),
        Err(_) => String::from_utf16_lossy(&units_of(bytes)).into(),
    }
}

fn units_of(utf8: &[u8]) -> Vec<u16> { crate::class_loader::constant_pool::decode_modified_utf8_u16(utf8) }

/// UNICODE::as_utf8
fn modified_utf8(units: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(units.len());
    for &c in units {
        match c {
            1..=0x7f => out.push(c as u8),
            0 | 0x80..=0x7ff => out.extend([0xc0 | (c >> 6) as u8, 0x80 | (c & 0x3f) as u8]),
            _ => out.extend([0xe0 | (c >> 12) as u8, 0x80 | (c >> 6 & 0x3f) as u8, 0x80 | (c & 0x3f) as u8]),
        }
    }
    out
}

/// A copy for native code, which `libc::free` frees. Never null.
fn malloc_copy<T: Copy>(data: &[T], extra: usize) -> *mut T {
    // SAFETY: there is room for the data and `extra` more.
    unsafe {
        let size = (data.len() + extra).max(1) * size_of::<T>();
        let copy = libc::calloc(1, size) as *mut T;
        if copy.is_null() { fatal("out of memory"); }
        std::ptr::copy_nonoverlapping(data.as_ptr(), copy, data.len());
        copy
    }
}

unsafe fn set_is_copy(is_copy: *mut u8) { if !is_copy.is_null() { unsafe { *is_copy = 1; } } }

// ---------------------------------------------------------------------------
// The types of JNI
// ---------------------------------------------------------------------------

/// A type that JNI functions exist for each of: jboolean is u8, jchar u16, and a jobject u64,
/// which is no other one. `()` is void.
trait JniType: Default + Copy {
    /// Makes a local reference for an object.
    fn of(jt: &mut JavaThread, value: Slot) -> Self;
    unsafe fn slot(self) -> Slot;
}

/// One of those that arrays keep as they are.
trait Primitive: JniType { const NAME: &'static str; }

macro_rules! jni_types {
    ($($ty:ty: $name:literal, $of:expr, $slot:expr;)*) => { $(
        impl JniType for $ty {
            fn of(_: &mut JavaThread, value: Slot) -> Self { let of: fn(Slot) -> $ty = $of; of(value) }
            unsafe fn slot(self) -> Slot { let slot: fn($ty) -> Slot = $slot; slot(self) }
        }
        impl Primitive for $ty { const NAME: &'static str = $name; }
    )* }
}
jni_types! {
    u8: "boolean", |v| (v.as_int() & 1) as u8, |v| Slot::int((v != 0) as i32);
    i8: "byte", |v| v.as_int() as i8, |v| Slot::int(v as i32);
    u16: "char", |v| v.as_int() as u16, |v| Slot::int(v as i32);
    i16: "short", |v| v.as_int() as i16, |v| Slot::int(v as i32);
    i32: "int", |v| v.as_int(), Slot::int;
    i64: "long", |v| v.as_long(), Slot::long;
    f32: "float", |v| v.as_float(), Slot::float;
    f64: "double", |v| v.as_double(), Slot::double;
}

impl JniType for JObject {
    fn of(jt: &mut JavaThread, value: Slot) -> Self { jt.jni_handles.make(value.as_ref()) }
    unsafe fn slot(self) -> Slot { Slot::obj_ref(unsafe { resolve(self) }) }
}

impl JniType for () {
    fn of(_: &mut JavaThread, _: Slot) -> Self {}
    unsafe fn slot(self) -> Slot { Slot::NONE }
}

// ---------------------------------------------------------------------------
// Classes
// ---------------------------------------------------------------------------

/// java_lang_Class::as_Klass. None for a primitive type.
unsafe fn class_of<'a>(jt: &mut JavaThread, class: JClass) -> Result<Option<&'a ClassFile>> {
    let mirror = unsafe { resolve_non_null(jt, class)? };
    // SAFETY: classes stay as long as the VM.
    Ok(unsafe { vm!(jt, heap).mirror_klass(mirror)?.as_ref() })
}

/// The class that a mirror stands for, for a function that a primitive type makes no sense for.
unsafe fn reference_class<'a>(jt: &mut JavaThread, class: JClass) -> Result<&'a ClassFile> {
    match unsafe { class_of(jt, class)? } {
        Some(class) => Ok(class),
        None => Err(exception(jt, "java/lang/InstantiationException", "primitive type")),
    }
}

fn well_known<'a>(jt: &mut JavaThread, name: &str) -> Result<&'a ClassFile> {
    let class: *const ClassFile = vm!(jt, class_loader).get(name)?;
    // SAFETY: classes stay as long as the VM.
    Ok(unsafe { &*class })
}

/// oopDesc::is_a
fn is_a(jt: &mut JavaThread, object: ju4, class: &ClassFile) -> Result<bool> {
    let klass = vm!(jt, heap).obj_klass(object);
    jt.klass_is_subtype_of(klass, class)
}

/// Method::external_name: as in Java source, with full names.
pub(crate) fn external_method_name(class: &str, name: &str, descriptor: &str) -> String {
    let (parameters, result) = descriptor[1..].split_once(')').expect("a method descriptor");
    let mut types = vec![];
    let mut rest = parameters;
    while !rest.is_empty() {
        let dimensions = rest.bytes().take_while(|&c| c == b'[').count();
        let len = if rest.as_bytes()[dimensions] == b'L' { rest.find(';').expect("a class name") + 1 } else { dimensions + 1 };
        types.push(external_type_name(&rest[..len]));
        rest = &rest[len..];
    }
    format!("{} {}.{name}({})", external_type_name(result), class.replace('/', "."), types.join(", "))
}

/// The Java name of the type of a descriptor.
pub(crate) fn external_type_name(descriptor: &str) -> String {
    let element = descriptor.trim_start_matches('[');
    let name = match PrimitiveType::from_descriptor(element) {
        Some(primitive) => primitive.name().to_string(),
        None => element.trim_start_matches('L').trim_end_matches(';').replace('/', "."),
    };
    name + &"[]".repeat(descriptor.len() - element.len())
}

fn external_name(class: &ClassFile) -> String { class.get_name().replace('/', ".") }

fn local_mirror(jt: &mut JavaThread, class: &ClassFile) -> Result<JClass> {
    let mirror = jt.mirror_of(class)?;
    Ok(jt.jni_handles.make(mirror))
}

/// The Java loader of a class; 0 for the boot loader.
fn loader_of(jt: &mut JavaThread, class: &ClassFile) -> Result<ju4> {
    let mirror = jt.mirror_of(class)?;
    Ok(vm!(jt, heap).get_obj_view(mirror)?.get_field("classLoader")?.as_ref())
}

/// The loader whose classes native code sees: that of the class of the native method, or,
/// while a library is loaded, of the class that asked for it.
fn context_loader(jt: &mut JavaThread) -> Result<ju4> {
    // SAFETY: a native method that is running, and names that stay.
    let method = unsafe { jt.native_frame.as_ref().map(|f| &*(*f.linked).method[0]) };
    let Some(name) = method else {
        return Ok(jt.call_and_resolve_method("java/lang/ClassLoader", "getSystemClassLoader", "()Ljava/lang/ClassLoader;", &[])?.as_ref());
    };
    if name != "jdk/internal/loader/NativeLibraries" {
        let class = well_known(jt, name)?;
        return loader_of(jt, class);
    }
    let from_class = jt.call_and_resolve_method(name, "getFromClass", "()Ljava/lang/Class;", &[])?.as_ref();
    if from_class == 0 || jt.has_pending() { return Ok(0); }
    Ok(vm!(jt, heap).get_obj_view(from_class)?.get_field("classLoader")?.as_ref())
}

unsafe extern "C" fn define_class(_: Env, name: CStrPtr, loader: JObject, data: *const u8, len: i32) -> JClass {
    unsafe { entry(|jt| {
        let bytes = vm!(jt, heap).alloc_byte_array(std::slice::from_raw_parts(data, len.max(0) as usize));
        let name = if name.is_null() { 0 } else {
            vm!(jt, heap).alloc_string(vm_mut!(jt, class_loader), &utf8(name).replace('/', "."))?
        };
        let params = [loader.slot(), Slot::obj_ref(name), Slot::obj_ref(bytes), Slot::int(0), Slot::int(len), Slot::NULL, Slot::NULL];
        let class = jt.exec_native_define_class1(&NativeArgs { receiver: None, params: params.into_iter().collect() })?;
        Ok(JObject::of(jt, class))
    }) }
}

unsafe extern "C" fn find_class(_: Env, name: CStrPtr) -> JClass {
    unsafe { entry(|jt| {
        let name = utf8(name);
        if name.contains('.') { return Err(exception(jt, "java/lang/NoClassDefFoundError", &name)); }
        let loader = context_loader(jt)?;
        if jt.has_pending() { return Ok(0); }
        let loader = jt.gc_root(loader);
        let binary_name = vm!(jt, heap).alloc_string(vm_mut!(jt, class_loader), &name.replace('/', "."))?;
        let params = [Slot::obj_ref(binary_name), Slot::int(1), Slot::obj_ref(loader.get()), Slot::NULL];
        let found = jt.exec_native_for_name0(&NativeArgs { receiver: None, params: params.into_iter().collect() });
        let error = match found {
            Ok(class) if !jt.has_pending() => return Ok(JObject::of(jt, class)),
            Ok(_) => jt.take_pending().unwrap_or(0),
            Err(e) => jt.report_to_exception(&e).0,
        };
        // SystemDictionary::handle_resolution_exception
        let not_found = well_known(jt, "java/lang/ClassNotFoundException")?;
        if !is_a(jt, error, not_found)? { return Err(super::errors::PendingException(error).into()); }
        let cause = jt.gc_root(error);
        let error = jt.alloc_exception_msg("java/lang/NoClassDefFoundError", &name);
        vm!(jt, heap).get_obj_view(error.0)?.put(&types::THROWABLE_CAUSE, Slot::obj_ref(cause.get()))?;
        Err(error.into())
    }) }
}

unsafe extern "C" fn get_superclass(_: Env, sub: JClass) -> JClass {
    unsafe { entry(|jt| {
        let Some(class) = class_of(jt, sub)? else { return Ok(0) };
        if class.is_array_klass {
            let object = well_known(jt, "java/lang/Object")?;
            return local_mirror(jt, object);
        }
        if class.is_interface() || !class.has_parent() { return Ok(0); }
        let parent = well_known(jt, class.get_parent_name())?;
        local_mirror(jt, parent)
    }) }
}

unsafe extern "C" fn is_assignable_from(_: Env, sub: JClass, sup: JClass) -> u8 {
    unsafe { entry(|jt| Ok(match (class_of(jt, sub)?, class_of(jt, sup)?) {
        (Some(sub), Some(sup)) => jt.klass_is_subtype_of(sub, sup)? as u8,
        _ => (resolve(sub) == resolve(sup)) as u8,
    })) }
}

unsafe extern "C" fn get_object_class(_: Env, object: JObject) -> JClass {
    unsafe { entry(|jt| {
        let object = resolve_non_null(jt, object)?;
        let class = &*vm!(jt, heap).obj_klass(object);
        local_mirror(jt, class)
    }) }
}

unsafe extern "C" fn is_instance_of(_: Env, object: JObject, class: JClass) -> u8 {
    unsafe { entry(|jt| {
        let object = resolve(object);
        if object == 0 { return Ok(1); }
        Ok(match class_of(jt, class)? { Some(class) => is_a(jt, object, class)? as u8, None => 0 })
    }) }
}

unsafe extern "C" fn get_module(_: Env, class: JClass) -> JObject {
    unsafe { entry(|jt| {
        let mirror = resolve_non_null(jt, class)?;
        let module = vm!(jt, heap).get_obj_view(mirror)?.get_field("module")?;
        Ok(JObject::of(jt, module))
    }) }
}

unsafe extern "C" fn is_virtual_thread(_: Env, object: JObject) -> u8 {
    unsafe { entry(|jt| {
        let object = resolve(object);
        if object == 0 { return Ok(0); }
        let virtual_thread = well_known(jt, "java/lang/BaseVirtualThread")?;
        Ok(is_a(jt, object, virtual_thread)? as u8)
    }) }
}

// ---------------------------------------------------------------------------
// Exceptions
// ---------------------------------------------------------------------------

unsafe extern "C" fn throw(_: Env, throwable: JObject) -> i32 {
    unsafe { entry(|jt| {
        jt.pending_exception = Some(resolve_non_null(jt, throwable)?);
        Ok(JNI_OK)
    }) }
}

unsafe extern "C" fn throw_new(_: Env, class: JClass, message: CStrPtr) -> i32 {
    unsafe { entry(|jt| {
        // Exceptions::new_exception
        let name = reference_class(jt, class)?.get_name();
        let throwable = jt.new_instance(name)?;
        let throwable = jt.gc_root(throwable);
        if message.is_null() {
            jt.call_and_resolve_method(name, "<init>", "()V", &[Slot::obj_ref(throwable.get())])?;
        } else {
            let message = vm!(jt, heap).new_string(vm_mut!(jt, class_loader), &units_of(CStr::from_ptr(message).to_bytes()))?;
            jt.call_and_resolve_method(name, "<init>", "(Ljava/lang/String;)V", &[Slot::obj_ref(throwable.get()), Slot::obj_ref(message)])?;
        }
        // Another one, if the constructor threw.
        if !jt.has_pending() { jt.pending_exception = Some(throwable.get()); }
        Ok(JNI_OK)
    }) }
}

unsafe extern "C" fn exception_occurred(_: Env) -> JObject {
    unsafe { entry_no_preserve(|jt| jt.jni_handles.make(jt.pending_exception.unwrap_or(0))) }
}

unsafe extern "C" fn exception_check(_: Env) -> u8 { unsafe { entry_no_preserve(|jt| jt.has_pending() as u8) } }

unsafe extern "C" fn exception_clear(_: Env) { unsafe { entry_no_preserve(|jt| { jt.pending_exception = None; }) } }

unsafe extern "C" fn exception_describe(_: Env) {
    unsafe { entry_no_preserve(|jt| {
        let Some(e) = jt.take_pending() else { return };
        let heap = vm!(jt, heap);
        let thread_name = heap.get_obj_view(jt.thread_obj.as_ref()).and_then(|t| t.get(&types::THREAD_NAME))
            .and_then(|name| heap.get_string(name.as_ref()));
        eprint!("Exception {}", thread_name.map_or(String::new(), |name| format!("in thread \"{name}\" ")));
        let class = heap.classname_of(e).to_owned();
        // What it throws is thrown away.
        let _ = jt.call_and_resolve_method(&class, "printStackTrace", "()V", &[Slot::obj_ref(e)]);
        jt.pending_exception = None;
    }) }
}

unsafe extern "C" fn fatal_error(_: Env, message: CStrPtr) { fatal(&unsafe { utf8(message) }) }

// ---------------------------------------------------------------------------
// References
// ---------------------------------------------------------------------------

unsafe extern "C" fn push_local_frame(_: Env, capacity: i32) -> i32 {
    if capacity < 0 { return JNI_ERR; }
    unsafe { entry_no_preserve(|jt| jt.jni_handles.push_frame()); }
    JNI_OK
}

unsafe extern "C" fn pop_local_frame(_: Env, result: JObject) -> JObject {
    unsafe { entry_no_preserve(|jt| {
        let object = resolve(result);
        if jt.jni_handles.pop_frame() { jt.jni_handles.make(object) } else { result }
    }) }
}

unsafe extern "C" fn ensure_local_capacity(_: Env, capacity: i32) -> i32 { if capacity >= 0 { JNI_OK } else { JNI_ERR } }

unsafe extern "C" fn new_local_ref(_: Env, r: JObject) -> JObject { unsafe { entry_no_preserve(|jt| jt.jni_handles.make(resolve(r))) } }

unsafe extern "C" fn delete_local_ref(_: Env, r: JObject) { unsafe { entry_no_preserve(|jt| jt.jni_handles.delete(r)) } }

unsafe extern "C" fn new_global_ref(_: Env, r: JObject) -> JObject { unsafe { entry_no_preserve(|jt| jt.make_global_handle(resolve(r))) } }

unsafe extern "C" fn new_weak_global_ref(_: Env, r: JObject) -> JObject {
    unsafe { entry_no_preserve(|jt| jt.make_weak_global_handle(resolve(r))) }
}

/// DeleteGlobalRef and DeleteWeakGlobalRef
unsafe extern "C" fn delete_global_ref(_: Env, r: JObject) { unsafe { entry_no_preserve(|jt| jt.delete_global_handle(r)) } }

unsafe extern "C" fn is_same_object(_: Env, a: JObject, b: JObject) -> u8 {
    unsafe { entry_no_preserve(|_| (resolve(a) == resolve(b)) as u8) }
}

unsafe extern "C" fn get_object_ref_type(_: Env, r: JObject) -> i32 {
    if r == 0 { return super::jni_handles::RefType::Invalid as i32; }
    unsafe { entry_no_preserve(|jt| jt.handle_type(r) as i32) }
}

unsafe extern "C" fn monitor_enter(_: Env, object: JObject) -> i32 {
    unsafe { entry(|jt| {
        if resolve(object) == 0 { jt.pending_exception = Some(jt.alloc_exception("java/lang/NullPointerException").0); return Ok(JNI_ERR); }
        // ObjectSynchronizer::jni_enter: such a lock isn't on the lock stack, since it need
        // not be released in order.
        let monitor = jt.inflate(resolve(object));
        if !monitor.try_enter() { jt.monitor_enter_blocked(&monitor, resolve(object)); }
        Ok(JNI_OK)
    }) }
}

unsafe extern "C" fn monitor_exit(_: Env, object: JObject) -> i32 {
    unsafe { entry(|jt| {
        let error = match resolve(object) {
            0 => jt.alloc_exception("java/lang/NullPointerException"),
            object if jt.inflate(object).exit() => return Ok(JNI_OK),
            _ => jt.alloc_exception_msg("java/lang/IllegalMonitorStateException", "current thread is not owner"),
        };
        jt.pending_exception = Some(error.0);
        Ok(JNI_ERR)
    }) }
}

// ---------------------------------------------------------------------------
// Methods
// ---------------------------------------------------------------------------

/// The arguments of a call: a va_list or an array of jvalue.
enum Args<'a, 'f> { List(VaList<'a, 'f>), Array(*const u64) }

impl Args<'_, '_> {
    /// JNI_ArgumentPusher: the next one, of a type named by the first character of its
    /// descriptor.
    ///
    /// SAFETY: there is one of this type.
    unsafe fn next(&mut self, ty: u8) -> Slot {
        unsafe { match self {
            // Small types are passed as int, and float as double.
            Args::List(list) => match ty {
                b'J' => list.arg::<i64>().slot(),
                b'F' => (list.arg::<f64>() as f32).slot(),
                b'D' => list.arg::<f64>().slot(),
                b'L' | b'[' => list.arg::<JObject>().slot(),
                b'Z' => (list.arg::<i32>() as u8).slot(),
                _ => list.arg::<i32>().slot(),
            },
            Args::Array(values) => {
                let value = *values;
                *values = values.add(1);
                match ty {
                    b'Z' => (*value.cast::<u8>()).slot(),
                    b'B' => (*value.cast::<i8>()).slot(),
                    b'C' => (*value.cast::<u16>()).slot(),
                    b'S' => (*value.cast::<i16>()).slot(),
                    b'I' => (*value.cast::<i32>()).slot(),
                    b'J' => (*value.cast::<i64>()).slot(),
                    b'F' => (*value.cast::<f32>()).slot(),
                    b'D' => (*value.cast::<f64>()).slot(),
                    _ => (*value).slot(),
                }
            }
        } }
    }
}

/// The first character of the descriptor of each parameter.
pub(crate) fn parameter_types(descriptor: &str) -> Vec<u8> {
    let mut types = vec![];
    let mut rest = &descriptor.as_bytes()[1..];
    while rest[0] != b')' {
        types.push(rest[0]);
        let mut n = rest.iter().take_while(|&&c| c == b'[').count();
        if rest[n] == b'L' { n += rest[n..].iter().position(|&c| c == b';').unwrap(); }
        rest = &rest[n + 1..];
    }
    types
}

#[derive(PartialEq)]
enum CallType { Virtual, Nonvirtual, Static }

/// jni_invoke_nonstatic and jni_invoke_static
unsafe fn invoke<T: JniType>(jt: &mut JavaThread, call: CallType, receiver: JObject, method: MethodId, mut args: Args) -> Result<T> {
    // SAFETY: a jmethodID, and classes and methods stay as long as the VM.
    unsafe {
        let mut method = &*method;
        let (name, descriptor) = (method.get_name(), method.get_descriptor());
        let mut slots = vec![];
        if call != CallType::Static {
            let receiver = resolve_non_null(jt, receiver)?;
            if call == CallType::Virtual && !method.is_private() && name != "<init>" {
                let class = &*vm!(jt, heap).obj_klass(receiver);
                if let Some(selected) = vm!(jt, class_loader).resolve_virtual_method_ptr(class.get_name(), name, descriptor) { method = &*selected; }
            }
            slots.push(Slot::obj_ref(receiver));
        }
        if method.is_abstract() { return Err(exception(jt, "java/lang/AbstractMethodError", name)); }
        slots.extend(parameter_types(descriptor).into_iter().map(|ty| args.next(ty)));
        let result = jt.call_and_resolve_method((*method.holder()).get_name(), name, descriptor, &slots)?;
        Ok(if jt.has_pending() { T::default() } else { T::of(jt, result) })
    }
}

unsafe extern "C" fn call_virtual<T: JniType>(_: Env, object: JObject, method: MethodId, mut args: ...) -> T {
    unsafe { entry(|jt| invoke(jt, CallType::Virtual, object, method, Args::List(args.as_va_list()))) }
}
unsafe extern "C" fn call_virtual_v<T: JniType>(_: Env, object: JObject, method: MethodId, args: VaList) -> T {
    unsafe { entry(|jt| invoke(jt, CallType::Virtual, object, method, Args::List(args))) }
}
unsafe extern "C" fn call_virtual_a<T: JniType>(_: Env, object: JObject, method: MethodId, args: *const u64) -> T {
    unsafe { entry(|jt| invoke(jt, CallType::Virtual, object, method, Args::Array(args))) }
}
unsafe extern "C" fn call_nonvirtual<T: JniType>(_: Env, object: JObject, _: JClass, method: MethodId, mut args: ...) -> T {
    unsafe { entry(|jt| invoke(jt, CallType::Nonvirtual, object, method, Args::List(args.as_va_list()))) }
}
unsafe extern "C" fn call_nonvirtual_v<T: JniType>(_: Env, object: JObject, _: JClass, method: MethodId, args: VaList) -> T {
    unsafe { entry(|jt| invoke(jt, CallType::Nonvirtual, object, method, Args::List(args))) }
}
unsafe extern "C" fn call_nonvirtual_a<T: JniType>(_: Env, object: JObject, _: JClass, method: MethodId, args: *const u64) -> T {
    unsafe { entry(|jt| invoke(jt, CallType::Nonvirtual, object, method, Args::Array(args))) }
}
unsafe extern "C" fn call_static<T: JniType>(_: Env, _: JClass, method: MethodId, mut args: ...) -> T {
    unsafe { entry(|jt| invoke(jt, CallType::Static, 0, method, Args::List(args.as_va_list()))) }
}
unsafe extern "C" fn call_static_v<T: JniType>(_: Env, _: JClass, method: MethodId, args: VaList) -> T {
    unsafe { entry(|jt| invoke(jt, CallType::Static, 0, method, Args::List(args))) }
}
unsafe extern "C" fn call_static_a<T: JniType>(_: Env, _: JClass, method: MethodId, args: *const u64) -> T {
    unsafe { entry(|jt| invoke(jt, CallType::Static, 0, method, Args::Array(args))) }
}

/// InstanceKlass::allocate_instance
unsafe fn allocate(jt: &mut JavaThread, class: JClass) -> Result<JObject> {
    let class = unsafe { reference_class(jt, class)? };
    // InstanceKlass::check_valid_for_instantiation
    if class.is_array_klass || class.is_interface() || class.is_abstract_class() {
        return Err(exception(jt, "java/lang/InstantiationException", &external_name(class)));
    }
    if class.get_name() == "java/lang/Class" { return Err(exception(jt, "java/lang/IllegalAccessException", "java.lang.Class")); }
    let object = jt.new_instance(class.get_name())?;
    Ok(jt.jni_handles.make(object))
}

unsafe fn construct(class: JClass, constructor: MethodId, args: Args) -> JObject {
    unsafe { entry(|jt| {
        let object = allocate(jt, class)?;
        invoke::<()>(jt, CallType::Nonvirtual, object, constructor, args)?;
        Ok(object)
    }) }
}

unsafe extern "C" fn alloc_object(_: Env, class: JClass) -> JObject { unsafe { entry(|jt| allocate(jt, class)) } }
unsafe extern "C" fn new_object(_: Env, class: JClass, constructor: MethodId, mut args: ...) -> JObject {
    unsafe { construct(class, constructor, Args::List(args.as_va_list())) }
}
unsafe extern "C" fn new_object_v(_: Env, class: JClass, constructor: MethodId, args: VaList) -> JObject {
    unsafe { construct(class, constructor, Args::List(args)) }
}
unsafe extern "C" fn new_object_a(_: Env, class: JClass, constructor: MethodId, args: *const u64) -> JObject {
    unsafe { construct(class, constructor, Args::Array(args)) }
}

unsafe fn method_id(class: JClass, name: CStrPtr, descriptor: CStrPtr, is_static: bool) -> usize {
    unsafe { entry(|jt| {
        let (name, descriptor) = (if name.is_null() { "<init>".into() } else { utf8(name) }, utf8(descriptor));
        let class = class_of(jt, class)?;
        let mut found = None;
        if let Some(class) = class {
            jt.init_class(class.get_name())?;
            if jt.has_pending() { return Ok(0); }
            found = if name.starts_with('<') {
                // Never that of a superclass.
                class.get_methods().iter().find(|m| m.get_name() == name && m.get_descriptor() == descriptor).map(|m| &**m as MethodId)
            } else {
                vm!(jt, class_loader).resolve_method_ptr(class.get_name(), &name, &descriptor, true)
            };
        }
        match found {
            Some(method) if (*method).is_static() == is_static => Ok(method as usize),
            _ => {
                let class = class.map_or(String::new(), |c| if c.is_array_klass { c.get_name().into() } else { format!("L{};", c.get_name()) });
                let kind = if is_static { "static " } else { "" };
                Err(exception(jt, "java/lang/NoSuchMethodError", &format!("{kind}{class}.{name}{descriptor}")))
            }
        }
    }) }
}

unsafe extern "C" fn get_method_id(_: Env, class: JClass, name: CStrPtr, descriptor: CStrPtr) -> usize {
    unsafe { method_id(class, name, descriptor, false) }
}
unsafe extern "C" fn get_static_method_id(_: Env, class: JClass, name: CStrPtr, descriptor: CStrPtr) -> usize {
    unsafe { method_id(class, name, descriptor, true) }
}

/// The class and one int field of a java.lang.reflect.Method, Constructor or Field.
unsafe fn reflected<'a>(jt: &mut JavaThread, object: JObject, field: &str) -> Result<(&'a ClassFile, i32)> {
    unsafe {
        let view = |jt: &mut JavaThread| { let object = resolve_non_null(jt, object)?; vm!(jt, heap).get_obj_view(object) };
        let mirror = view(jt)?.get_field("clazz")?.as_ref();
        let class = &*vm!(jt, heap).mirror_klass(mirror)?;
        jt.init_class(class.get_name())?;
        Ok((class, view(jt)?.get_field(field)?.as_int()))
    }
}

unsafe extern "C" fn from_reflected_method(_: Env, method: JObject) -> usize {
    unsafe { entry(|jt| {
        let (class, slot) = reflected(jt, method, "slot")?;
        Ok(class.get_methods().get(slot as usize).map_or(0, |m| &**m as MethodId as usize))
    }) }
}

unsafe extern "C" fn to_reflected_method(_: Env, _: JClass, method: MethodId, _is_static: u8) -> JObject {
    unsafe { entry(|jt| {
        let method = &*method;
        let class = &*method.holder();
        let slot = class.get_methods().iter().position(|m| std::ptr::eq(&**m, method)).ok_or_else(|| eyre!("not a jmethodID"))? as i32;
        if method.get_name() != "<init>" {
            jt.init_class("java/lang/reflect/Method")?;
            let mirror = jt.mirror_of(class)?;
            jt.resolve_methods_for_reflection(mirror, |m| std::ptr::eq(m, method))?;
            let object = vm!(jt, heap).alloc_reflect_method(vm_mut!(jt, class_loader), class.get_name(), method, slot)?;
            return Ok(jt.jni_handles.make(object));
        }
        let mirror = jt.mirror_of(class)?;
        let args = NativeArgs { receiver: Some(mirror), params: [Slot::int(0)].into_iter().collect() };
        let constructors = jt.exec_native_get_declared_constructors0(&args)?.as_ref();
        let heap = vm!(jt, heap);
        for constructor in heap.get_array_view(constructors)?.iter() {
            if heap.get_obj_view(constructor.as_ref())?.get_field("slot")?.as_int() == slot { return Ok(JObject::of(jt, constructor)); }
        }
        Err(eyre!("no constructor {slot} in {}", class.get_name()))
    }) }
}

/// JNINativeMethod
#[repr(C)]
struct NativeMethod { name: CStrPtr, signature: CStrPtr, function: *const c_void }

unsafe extern "C" fn register_natives(_: Env, class: JClass, methods: *const NativeMethod, count: i32) -> i32 {
    unsafe { entry(|jt| {
        let class = reference_class(jt, class)?;
        for i in 0..count.max(0) as usize {
            let method = &*methods.add(i);
            let (name, signature) = (utf8(method.name), utf8(method.signature));
            // Method::register_native
            let is_native = class.get_methods().iter().find(|m| m.get_name() == name && m.get_descriptor() == signature).map(|m| m.is_native());
            if is_native != Some(true) {
                let problem = if is_native.is_none() { "name or signature does not match" } else { "is not declared as native" };
                let message = format!("Method '{}' {problem}", external_method_name(class.get_name(), &name, &signature));
                jt.pending_exception = Some(jt.alloc_exception_msg("java/lang/NoSuchMethodError", &message).0);
                return Ok(JNI_ERR);
            }
            vm!(jt, nativelibs).register_native(class.get_name(), &name, &signature, method.function);
        }
        Ok(JNI_OK)
    }) }
}

unsafe extern "C" fn unregister_natives(_: Env, class: JClass) -> i32 {
    unsafe { entry(|jt| {
        let class = reference_class(jt, class)?;
        vm!(jt, nativelibs).unregister_natives(class.get_name());
        Ok(JNI_OK)
    }) }
}

// ---------------------------------------------------------------------------
// Fields. The jfieldID of an instance field is its entry in the layout of the class, and
// that of a static one is from `NativeLibManager::static_field_id`. Both stay.
// ---------------------------------------------------------------------------

/// InstanceKlass::find_field, for a static one: the class that declares it and its index
/// among the static fields there.
fn find_static_field<'a>(jt: &mut JavaThread, class: &'a ClassFile, name: &str, descriptor: &str) -> Result<Option<(&'a ClassFile, usize)>> {
    let mut statics = class.get_fields().iter().filter(|f| f.is_static());
    if let Some(index) = statics.position(|f| f.get_name() == name && f.get_descriptor() == descriptor) { return Ok(Some((class, index))); }
    for interface in class.get_interfaces_arc().iter() {
        let interface = well_known(jt, interface)?;
        if let Some(found) = find_static_field(jt, interface, name, descriptor)? { return Ok(Some(found)); }
    }
    if !class.has_parent() { return Ok(None); }
    let parent = well_known(jt, class.get_parent_name())?;
    find_static_field(jt, parent, name, descriptor)
}

fn static_field_id(jt: &mut JavaThread, holder: &ClassFile, index: usize) -> Result<usize> {
    // Constants have their values once there is a mirror. An interface isn't initialized here.
    jt.mirror_of(holder)?;
    let field = holder.get_fields().iter().filter(|f| f.is_static()).nth(index).expect("a static field");
    let entry = ResolvedStaticEntry {
        holder, index: index as u16, tos_state: TosState::from_descriptor(field.get_descriptor()), is_volatile: field.is_volatile(),
    };
    Ok(vm!(jt, nativelibs).static_field_id(entry) as usize)
}

unsafe extern "C" fn get_field_id(_: Env, class: JClass, name: CStrPtr, descriptor: CStrPtr) -> usize {
    unsafe { entry(|jt| {
        let class = reference_class(jt, class)?;
        jt.init_class(class.get_name())?;
        if jt.has_pending() { return Ok(0); }
        let (name, descriptor) = (utf8(name), utf8(descriptor));
        // Those of subclasses come last.
        let field = class.field_layout_if_built()
            .and_then(|l| l.entries.iter().rev().find(|e| *e.name == *name && *e.descriptor == *descriptor));
        match field {
            Some(field) => Ok(field as *const FieldEntry as usize),
            None => Err(exception(jt, "java/lang/NoSuchFieldError", &format!("{}.{name} {descriptor}", external_name(class)))),
        }
    }) }
}

unsafe extern "C" fn get_static_field_id(_: Env, class: JClass, name: CStrPtr, descriptor: CStrPtr) -> usize {
    unsafe { entry(|jt| {
        let class = reference_class(jt, class)?;
        jt.init_class(class.get_name())?;
        if jt.has_pending() { return Ok(0); }
        let name = utf8(name);
        match find_static_field(jt, class, &name, &utf8(descriptor))? {
            Some((holder, index)) => static_field_id(jt, holder, index),
            None => Err(exception(jt, "java/lang/NoSuchFieldError", &name)),
        }
    }) }
}

unsafe extern "C" fn get_field<T: JniType>(_: Env, object: JObject, field: *const FieldEntry) -> T {
    unsafe { entry(|jt| {
        let object = resolve_non_null(jt, object)?;
        let value = (*field).field.load(object, Ordering::SeqCst);
        Ok(T::of(jt, value))
    }) }
}

unsafe extern "C" fn set_field<T: JniType>(_: Env, object: JObject, field: *const FieldEntry, value: T) {
    unsafe { entry(|jt| {
        let object = resolve_non_null(jt, object)?;
        let order = if (*field).is_volatile { Ordering::SeqCst } else { Ordering::Relaxed };
        (*field).field.store(object, value.slot(), order);
        Ok(())
    }) }
}

unsafe extern "C" fn get_static_field<T: JniType>(_: Env, _: JClass, field: *const ResolvedStaticEntry) -> T {
    unsafe { entry_no_preserve(|jt| T::of(jt, (*field).load())) }
}

unsafe extern "C" fn set_static_field<T: JniType>(_: Env, _: JClass, field: *const ResolvedStaticEntry, value: T) {
    unsafe { entry_no_preserve(|_| (*field).store(value.slot())) }
}

unsafe extern "C" fn from_reflected_field(_: Env, field: JObject) -> usize {
    unsafe { entry(|jt| {
        const STATIC: i32 = 0x0008;
        let (class, modifiers) = reflected(jt, field, "modifiers")?;
        let field = resolve_non_null(jt, field)?;
        let heap = vm!(jt, heap);
        let name = heap.get_string(heap.get_obj_view(field)?.get_field("name")?.as_ref())?;
        if modifiers & STATIC != 0 {
            let index = class.get_fields().iter().filter(|f| f.is_static()).position(|f| f.get_name() == name);
            return index.map_or(Ok(0), |index| static_field_id(jt, class, index));
        }
        let field = class.field_layout_if_built().and_then(|l| l.find_entry(class.get_name(), &name));
        Ok(field.map_or(0, |e| e as *const FieldEntry as usize))
    }) }
}

unsafe extern "C" fn to_reflected_field(_: Env, _: JClass, field: *const c_void, is_static: u8) -> JObject {
    unsafe { entry(|jt| {
        jt.init_class("java/lang/reflect/Field")?;
        let (holder, field) = if is_static != 0 {
            let id = &*field.cast::<ResolvedStaticEntry>();
            let holder = &*id.holder;
            (holder, holder.get_fields().iter().filter(|f| f.is_static()).nth(id.index as usize))
        } else {
            let id = &*field.cast::<FieldEntry>();
            let holder = well_known(jt, &id.declaring_class)?;
            (holder, holder.get_fields().iter().find(|f| !f.is_static() && f.get_name() == &*id.name && f.get_descriptor() == &*id.descriptor))
        };
        let field = field.ok_or_else(|| eyre!("not a jfieldID"))?;
        jt.resolve_types_for(holder, field.get_descriptor())?;
        let object = vm!(jt, heap).alloc_reflect_field(vm_mut!(jt, class_loader), holder.get_name(), field)?;
        Ok(jt.jni_handles.make(object))
    }) }
}

// ---------------------------------------------------------------------------
// Strings
// ---------------------------------------------------------------------------

unsafe fn string_units(jt: &mut JavaThread, string: JObject) -> Result<Vec<u16>> {
    let string = unsafe { resolve_non_null(jt, string)? };
    vm!(jt, heap).string_units(string)
}

fn new_local_string(jt: &mut JavaThread, units: &[u16]) -> Result<JObject> {
    let string = vm!(jt, heap).new_string(vm_mut!(jt, class_loader), units)?;
    Ok(jt.jni_handles.make(string))
}

unsafe extern "C" fn new_string(_: Env, units: *const u16, len: i32) -> JObject {
    unsafe { entry(|jt| {
        let units = if units.is_null() || len <= 0 { &[] } else { std::slice::from_raw_parts(units, len as usize) };
        new_local_string(jt, units)
    }) }
}

unsafe extern "C" fn new_string_utf(_: Env, bytes: CStrPtr) -> JObject {
    if bytes.is_null() { return 0; }
    unsafe { entry(|jt| new_local_string(jt, &units_of(CStr::from_ptr(bytes).to_bytes()))) }
}

unsafe extern "C" fn get_string_length(_: Env, string: JObject) -> i32 {
    unsafe { entry(|jt| Ok(string_units(jt, string)?.len() as i32)) }
}

unsafe extern "C" fn get_string_utf_length(env: Env, string: JObject) -> i32 {
    unsafe { get_string_utf_length_as_long(env, string).min(i32::MAX as i64) as i32 }
}

unsafe extern "C" fn get_string_utf_length_as_long(_: Env, string: JObject) -> i64 {
    unsafe { entry(|jt| Ok(modified_utf8(&string_units(jt, string)?).len() as i64)) }
}

/// GetStringChars and GetStringCritical
unsafe extern "C" fn get_string_chars(_: Env, string: JObject, is_copy: *mut u8) -> usize {
    unsafe { entry(|jt| {
        let units = string_units(jt, string)?;
        set_is_copy(is_copy);
        Ok(malloc_copy(&units, 1) as usize)
    }) }
}

unsafe extern "C" fn get_string_utf_chars(_: Env, string: JObject, is_copy: *mut u8) -> usize {
    unsafe { entry(|jt| {
        let bytes = modified_utf8(&string_units(jt, string)?);
        set_is_copy(is_copy);
        Ok(malloc_copy(&bytes, 1) as usize)
    }) }
}

/// ReleaseStringChars, ReleaseStringUTFChars and ReleaseStringCritical
unsafe extern "C" fn release_string(_: Env, _: JObject, chars: *mut c_void) { unsafe { libc::free(chars) } }

unsafe fn string_region(jt: &mut JavaThread, string: JObject, start: i32, len: i32) -> Result<Vec<u16>> {
    let units = unsafe { string_units(jt, string)? };
    if start < 0 || len < 0 || start as usize + len as usize > units.len() {
        return Err(jt.alloc_exception("java/lang/StringIndexOutOfBoundsException").into());
    }
    Ok(units[start as usize..][..len as usize].to_vec())
}

unsafe extern "C" fn get_string_region(_: Env, string: JObject, start: i32, len: i32, buffer: *mut u16) {
    unsafe { entry(|jt| {
        let units = string_region(jt, string, start, len)?;
        std::ptr::copy_nonoverlapping(units.as_ptr(), buffer, units.len());
        Ok(())
    }) }
}

unsafe extern "C" fn get_string_utf_region(_: Env, string: JObject, start: i32, len: i32, buffer: *mut u8) {
    unsafe { entry(|jt| {
        let bytes = modified_utf8(&string_region(jt, string, start, len)?);
        if buffer.is_null() { return Ok(()); }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
        *buffer.add(bytes.len()) = 0;
        Ok(())
    }) }
}

// ---------------------------------------------------------------------------
// Arrays
// ---------------------------------------------------------------------------

fn check_array_size(jt: &mut JavaThread, len: i32) -> Result<usize> {
    if len < 0 { return Err(exception(jt, "java/lang/NegativeArraySizeException", &len.to_string())); }
    if !types::is_array_length(len) {
        return Err(exception(jt, "java/lang/OutOfMemoryError", "Requested array size exceeds VM limit"));
    }
    Ok(len as usize)
}

unsafe extern "C" fn get_array_length(_: Env, array: JObject) -> i32 {
    unsafe { entry(|jt| {
        let array = resolve_non_null(jt, array)?;
        Ok(vm!(jt, heap).get_array_view(array)?.len() as i32)
    }) }
}

unsafe extern "C" fn new_object_array(_: Env, len: i32, element_class: JClass, initial: JObject) -> JObject {
    unsafe { entry(|jt| {
        let class = reference_class(jt, element_class)?;
        let len = check_array_size(jt, len)?;
        let elements = if resolve(initial) == 0 { vec![] } else { vec![initial.slot(); len] };
        let array = vm!(jt, heap).alloc_array(class.get_name(), elements, len)?;
        Ok(jt.jni_handles.make(array))
    }) }
}

unsafe fn object_array(jt: &mut JavaThread, array: JObject, index: i32) -> Result<types::ArrayView> {
    let array = unsafe { resolve_non_null(jt, array)? };
    let array = vm!(jt, heap).get_array_view(array)?;
    if index as u32 as usize >= array.len() {
        let message = format!("Index {index} out of bounds for length {}", array.len());
        return Err(exception(jt, "java/lang/ArrayIndexOutOfBoundsException", &message));
    }
    Ok(array)
}

unsafe extern "C" fn get_object_array_element(_: Env, array: JObject, index: i32) -> JObject {
    unsafe { entry(|jt| {
        let element = object_array(jt, array, index)?.get(index as usize)?;
        Ok(JObject::of(jt, element))
    }) }
}

unsafe extern "C" fn set_object_array_element(_: Env, array: JObject, index: i32, value: JObject) {
    unsafe { entry(|jt| {
        let array = object_array(jt, array, index)?;
        let element = resolve(value);
        if element != 0 && !jt.aastore_type_ok(array.get_ref(), element)? {
            // The index goes to the outer dimension.
            let array_type = external_type_name(array.get_classname());
            let (bottom, dimensions) = array_type.split_once("[]").expect("an array");
            let class = external_name(&*vm!(jt, heap).obj_klass(element));
            let message = format!("type mismatch: can not store {class} to {bottom}[{index}]{dimensions}");
            return Err(exception(jt, "java/lang/ArrayStoreException", &message));
        }
        array.set(index as usize, Slot::obj_ref(element))
    }) }
}

unsafe extern "C" fn new_primitive_array<T: Primitive>(_: Env, len: i32) -> JObject {
    unsafe { entry(|jt| {
        let len = check_array_size(jt, len)?;
        let array = vm!(jt, heap).alloc_array_primitive(T::NAME, vec![], len)?;
        Ok(jt.jni_handles.make(array))
    }) }
}

/// The bytes of a primitive array, which are valid until the next safepoint.
unsafe fn array_bytes<'a>(jt: &mut JavaThread, array: JObject) -> Result<&'a mut [u8]> {
    let array = unsafe { resolve_non_null(jt, array)? };
    let view = vm!(jt, heap).get_array_view(array)?;
    if view.elem_type() == ElemType::Ref { return Err(eyre!("{} is not a primitive array", view.get_classname())); }
    // SAFETY: that many elements follow the header.
    Ok(unsafe { std::slice::from_raw_parts_mut(types::Oop::elements(array, view.elem_type()), view.len() << view.elem_type().log2_size()) })
}

/// Get...ArrayElements and GetPrimitiveArrayCritical
unsafe extern "C" fn get_array_elements(_: Env, array: JObject, is_copy: *mut u8) -> usize {
    unsafe { entry(|jt| {
        let bytes = array_bytes(jt, array)?;
        set_is_copy(is_copy);
        Ok(malloc_copy(bytes, 0) as usize)
    }) }
}

/// Release...ArrayElements and ReleasePrimitiveArrayCritical
unsafe extern "C" fn release_array_elements(_: Env, array: JObject, elements: *mut u8, mode: i32) {
    unsafe {
        if mode != JNI_ABORT {
            entry(|jt| {
                let bytes = array_bytes(jt, array)?;
                std::ptr::copy_nonoverlapping(elements, bytes.as_mut_ptr(), bytes.len());
                Ok(())
            });
        }
        if mode != JNI_COMMIT { libc::free(elements.cast()); }
    }
}

/// The region, as bytes, after check_bounds.
unsafe fn array_region<'a, T: Primitive>(jt: &mut JavaThread, array: JObject, start: i32, len: i32) -> Result<&'a mut [u8]> {
    let bytes = unsafe { array_bytes(jt, array)? };
    let array_len = bytes.len() / size_of::<T>();
    if start < 0 || len < 0 || start as usize + len as usize > array_len {
        let message = format!("Array region {start}..{} out of bounds for length {array_len}", start as i64 + len as i64);
        return Err(exception(jt, "java/lang/ArrayIndexOutOfBoundsException", &message));
    }
    Ok(&mut bytes[start as usize * size_of::<T>()..][..len as usize * size_of::<T>()])
}

unsafe extern "C" fn get_array_region<T: Primitive>(_: Env, array: JObject, start: i32, len: i32, buffer: *mut T) {
    unsafe { entry(|jt| {
        let region = array_region::<T>(jt, array, start, len)?;
        std::ptr::copy_nonoverlapping(region.as_ptr(), buffer.cast(), region.len());
        Ok(())
    }) }
}

unsafe extern "C" fn set_array_region<T: Primitive>(_: Env, array: JObject, start: i32, len: i32, buffer: *const T) {
    unsafe { entry(|jt| {
        let region = array_region::<T>(jt, array, start, len)?;
        std::ptr::copy_nonoverlapping(buffer.cast(), region.as_mut_ptr(), region.len());
        Ok(())
    }) }
}

// ---------------------------------------------------------------------------
// Direct buffers
// ---------------------------------------------------------------------------

unsafe extern "C" fn new_direct_byte_buffer(_: Env, address: *mut c_void, capacity: i64) -> JObject {
    unsafe { entry(|jt| {
        const NAME: &str = "java/nio/DirectByteBuffer";
        if !address.is_null() && capacity > 0 { vm!(jt, nativememory).register(address as u64, capacity as u64); }
        let buffer = jt.new_instance(NAME)?;
        let handle = jt.jni_handles.make(buffer);
        jt.call_and_resolve_method(NAME, "<init>", "(JJ)V", &[Slot::obj_ref(buffer), Slot::long(address as i64), Slot::long(capacity)])?;
        Ok(if jt.has_pending() { 0 } else { handle })
    }) }
}

/// A field of a direct buffer.
unsafe fn direct_buffer_field(jt: &mut JavaThread, buffer: JObject, field: &str) -> Result<Option<Slot>> {
    let buffer = unsafe { resolve(buffer) };
    let direct_buffer = well_known(jt, "sun/nio/ch/DirectBuffer")?;
    if buffer == 0 || !is_a(jt, buffer, direct_buffer)? { return Ok(None); }
    vm!(jt, heap).get_obj_view(buffer)?.get_field(field).map(Some)
}

unsafe extern "C" fn get_direct_buffer_address(_: Env, buffer: JObject) -> i64 {
    unsafe { entry(|jt| Ok(direct_buffer_field(jt, buffer, "address")?.map_or(0, |v| v.as_long()))) }
}

unsafe extern "C" fn get_direct_buffer_capacity(_: Env, buffer: JObject) -> i64 {
    unsafe { entry(|jt| Ok(direct_buffer_field(jt, buffer, "capacity")?.map_or(-1, |v| v.as_int() as i64))) }
}

// ---------------------------------------------------------------------------
// The VM
// ---------------------------------------------------------------------------

unsafe extern "C" fn get_version(_: Env) -> i32 { JNI_VERSION_24 }

unsafe extern "C" fn get_java_vm(_: Env, vm: *mut *const c_void) -> i32 {
    unsafe { *vm = java_vm(current()); }
    JNI_OK
}

/// Threads::is_supported_jni_version_including_1_1
fn is_supported_version(version: i32) -> bool {
    matches!(version, 0x0001_0001 | 0x0001_0002 | 0x0001_0004 | 0x0001_0006 | 0x0001_0008 | 0x0009_0000 | 0x000a_0000
        | 0x0013_0000 | 0x0014_0000 | 0x0015_0000 | JNI_VERSION_24)
}

unsafe extern "C" fn get_env(_: *mut c_void, env: *mut *const c_void, version: i32) -> i32 {
    let (result, value) = if CURRENT.get().is_null() { (JNI_EDETACHED, std::ptr::null()) }
        else if !is_supported_version(version) { (JNI_EVERSION, std::ptr::null()) }
        else { (JNI_OK, jni_env()) };
    unsafe { *env = value; }
    result
}

/// JavaVMAttachArgs
#[repr(C)]
struct AttachArgs { version: i32, name: CStrPtr, group: JObject }

/// attach_current_thread
unsafe fn attach(vm: *mut c_void, env: *mut *const c_void, args: *const c_void, is_daemon: bool) -> i32 {
    if CURRENT.get().is_null() {
        // The VM is gone.
        let Some(vm) = unsafe { &*(vm as *const JavaVm) }.vm.upgrade() else { return JNI_ERR };
        let args = unsafe { (args as *const AttachArgs).as_ref() }.filter(|a| is_supported_version(a.version));
        let name = args.filter(|a| !a.name.is_null()).map(|a| unsafe { utf8(a.name) });
        let Some(thread) = RegisteredThread::attach_current(&vm, name.as_deref(), args.map_or(0, |a| a.group), is_daemon) else { return JNI_ERR };
        // As in HotSpot a thread that ends without detaching stays one of the VM's.
        CURRENT.set(thread.into_raw());
        IS_ATTACHED.set(true);
    }
    unsafe { *env = jni_env(); }
    JNI_OK
}

unsafe extern "C" fn attach_current_thread(vm: *mut c_void, env: *mut *const c_void, args: *mut c_void) -> i32 {
    unsafe { attach(vm, env, args, false) }
}

unsafe extern "C" fn attach_current_thread_as_daemon(vm: *mut c_void, env: *mut *const c_void, args: *mut c_void) -> i32 {
    unsafe { attach(vm, env, args, true) }
}

unsafe extern "C" fn detach_current_thread(_: *mut c_void) -> i32 {
    if CURRENT.get().is_null() { return JNI_OK; }
    // One with Java frames can't.
    if !IS_ATTACHED.replace(false) { return JNI_ERR; }
    // SAFETY: from `attach`, which nothing else has.
    unsafe { RegisteredThread::from_raw(CURRENT.replace(std::ptr::null_mut())) }.detach_current();
    JNI_OK
}

/// Only the launcher ends the VM.
unsafe extern "C" fn destroy_java_vm(_: *mut c_void) -> i32 { JNI_ERR }

/// The functions of a JNIEnv or JavaVM, and a pointer to them, which a JNIEnv* points to.
struct Interface<const N: usize> { functions: [*const c_void; N], pointer: OnceLock<usize> }

// SAFETY: the functions don't change.
unsafe impl<const N: usize> Send for Interface<N> {}
unsafe impl<const N: usize> Sync for Interface<N> {}

impl<const N: usize> Interface<N> {
    fn new(functions: [*const c_void; N]) -> Self { Interface { functions, pointer: OnceLock::new() } }
    fn address(&'static self) -> *const c_void {
        self.pointer.get_or_init(|| self.functions.as_ptr() as usize) as *const usize as *const c_void
    }
}

/// What a JavaVM* points to. It starts as jni.h says.
#[repr(C)]
struct JavaVm { functions: *const c_void, vm: std::sync::Weak<VmState> }

/// The JavaVM of the thread's VM. Native code may keep it for longer than that lives.
pub(crate) fn java_vm(jt: &JavaThread) -> *const c_void {
    static FUNCTIONS: OnceLock<Interface<8>> = OnceLock::new();
    *jt.vm.java_vm.get_or_init(|| {
        let null = std::ptr::null();
        let functions = FUNCTIONS.get_or_init(|| Interface::new([null, null, null, destroy_java_vm as _, attach_current_thread as _,
            detach_current_thread as _, get_env as _, attach_current_thread_as_daemon as _]));
        Box::leak(Box::new(JavaVm { functions: functions.functions.as_ptr() as _, vm: std::sync::Arc::downgrade(&jt.vm) })) as *const JavaVm as usize
    }) as *const c_void
}

pub(crate) fn jni_env() -> *const c_void {
    static ENV: OnceLock<Interface<FUNCTIONS>> = OnceLock::new();
    ENV.get_or_init(|| Interface::new(functions())).address()
}

/// How many entries JNINativeInterface_ has in jni.h.
const FUNCTIONS: usize = 236;

/// jni_NativeInterface, in the order of jni.h.
fn functions() -> [*const c_void; FUNCTIONS] {
    let mut table: [*const c_void; FUNCTIONS] = [std::ptr::null(); FUNCTIONS];
    let mut set = |first: usize, functions: &[*const c_void]| {
        for (i, &f) in functions.iter().enumerate() {
            assert!(table[first + i].is_null(), "two JNI functions with index {}", first + i);
            table[first + i] = f;
        }
    };
    /// A function for each type, in the order that they always have.
    macro_rules! primitives { ($f:ident) => {
        [$f::<u8> as *const c_void, $f::<i8> as _, $f::<u16> as _, $f::<i16> as _, $f::<i32> as _, $f::<i64> as _, $f::<f32> as _, $f::<f64> as _]
    } }
    macro_rules! calls { ($first:expr, $f:ident, $v:ident, $a:ident) => { {
        let (f, v, a) = (primitives!($f), primitives!($v), primitives!($a));
        set($first, &[$f::<JObject> as _, $v::<JObject> as _, $a::<JObject> as _]);
        for i in 0..f.len() { set($first + 3 * (i + 1), &[f[i], v[i], a[i]]); }
        set($first + 27, &[$f::<()> as _, $v::<()> as _, $a::<()> as _]);
    } } }

    set(4, &[get_version as _, define_class as _, find_class as _, from_reflected_method as _, from_reflected_field as _,
        to_reflected_method as _, get_superclass as _, is_assignable_from as _, to_reflected_field as _,
        throw as _, throw_new as _, exception_occurred as _, exception_describe as _, exception_clear as _, fatal_error as _,
        push_local_frame as _, pop_local_frame as _, new_global_ref as _, delete_global_ref as _, delete_local_ref as _,
        is_same_object as _, new_local_ref as _, ensure_local_capacity as _,
        alloc_object as _, new_object as _, new_object_v as _, new_object_a as _, get_object_class as _, is_instance_of as _, get_method_id as _]);
    calls!(34, call_virtual, call_virtual_v, call_virtual_a);
    calls!(64, call_nonvirtual, call_nonvirtual_v, call_nonvirtual_a);
    set(94, &[get_field_id as _, get_field::<JObject> as _]);
    set(96, &primitives!(get_field));
    set(104, &[set_field::<JObject> as _]);
    set(105, &primitives!(set_field));
    set(113, &[get_static_method_id as _]);
    calls!(114, call_static, call_static_v, call_static_a);
    set(144, &[get_static_field_id as _, get_static_field::<JObject> as _]);
    set(146, &primitives!(get_static_field));
    set(154, &[set_static_field::<JObject> as _]);
    set(155, &primitives!(set_static_field));
    set(163, &[new_string as _, get_string_length as _, get_string_chars as _, release_string as _,
        new_string_utf as _, get_string_utf_length as _, get_string_utf_chars as _, release_string as _,
        get_array_length as _, new_object_array as _, get_object_array_element as _, set_object_array_element as _]);
    set(175, &primitives!(new_primitive_array));
    set(183, &[get_array_elements as *const c_void; 8]);
    set(191, &[release_array_elements as *const c_void; 8]);
    set(199, &primitives!(get_array_region));
    set(207, &primitives!(set_array_region));
    set(215, &[register_natives as _, unregister_natives as _, monitor_enter as _, monitor_exit as _, get_java_vm as _,
        get_string_region as _, get_string_utf_region as _, get_array_elements as _, release_array_elements as _,
        get_string_chars as _, release_string as _, new_weak_global_ref as _, delete_global_ref as _, exception_check as _,
        new_direct_byte_buffer as _, get_direct_buffer_address as _, get_direct_buffer_capacity as _, get_object_ref_type as _,
        get_module as _, is_virtual_thread as _, get_string_utf_length_as_long as _]);
    assert!(table[4..].iter().all(|f| !f.is_null()), "a JNI function is missing");
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parameter_types() {
        assert_eq!(parameter_types("()V"), b"");
        assert_eq!(parameter_types("(I[[JLjava/lang/String;[Ljava/lang/Object;D)V"), b"I[L[D");
    }

    #[test]
    fn test_external_method_name() {
        assert_eq!(external_method_name("a/B", "m", "(I[[JLjava/lang/String;[La/C;)[Z"), "boolean[] a.B.m(int, long[][], java.lang.String, a.C[])");
    }

    #[test]
    fn test_modified_utf8() {
        let units: Vec<u16> = "a\0é€😀".encode_utf16().collect();
        let bytes = modified_utf8(&units);
        assert!(!bytes.contains(&0));
        assert_eq!(bytes.len(), 1 + 2 + 2 + 3 + 6);
        assert_eq!(units_of(&bytes), units);
    }

    #[test]
    fn test_all_functions_are_there() { assert!(functions()[..4].iter().all(|f| f.is_null())); }
}
