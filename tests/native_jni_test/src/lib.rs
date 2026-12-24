//! Test fixture for jvmcraft's JNI dispatch.
//!
//! Each `Java_TestJniDispatch_*` function exercises one part of the bridge:
//! - `nativeDoubleLong` — primitive long round-trip (no JNIEnv calls).
//! - `nativeStringLength` — String arg → `GetStringUTFChars` → length.
//! - `nativeFindClassNonNull` — JNIEnv callback `FindClass`.
//! - `nativeThrowIAE` — JNIEnv `ThrowNew`; Java side observes the throw.
//!
//! The functions are linked into a cdylib that the test driver loads via
//! `System.load("…/libjvmcraft_jni_test.dylib")`. JNI symbols use the
//! short-name mangling `Java_<dotted_class>_<method>` (with `.` → `_`).

use std::ffi::CStr;
use std::os::raw::{c_char, c_int};

/// Minimal JNI types — narrowed enough for our test, no `jni` crate dep.
#[repr(C)]
pub struct JNIEnv {
    /// Pointer to the JNI function table. Layout matches OpenJDK's
    /// `JNINativeInterface_` so we can index into it.
    functions: *const JNINativeInterface,
}

/// Function table layout MUST match jni.h JNINativeInterface_:
///   slots 0..3   reserved
///   slot  4      GetVersion
///   slot  5      DefineClass
///   slot  6      FindClass
///   slots 7..12  FromReflectedMethod, FromReflectedField, ToReflectedMethod,
///                GetSuperclass, IsAssignableFrom, ToReflectedField
///   slot  13     Throw
///   slot  14     ThrowNew
///   slots 15..93 (lots of methods — opaque)
///   slot  94     GetFieldID
///   slot  95     GetObjectField
///   slot  96     GetBooleanField
///   slots 97..100 (Get{Byte,Char,Short,Int}Field)
///   slot  101    GetLongField
///   slots 102..168
///   slot  169    GetStringUTFChars
///   slot  170    ReleaseStringUTFChars
///   slots 171..214 (more opaque)
///   slot  215    RegisterNatives
/// Only the slots we use here are typed; the rest are opaque pointers.
#[repr(C)]
pub struct JNINativeInterface {
    _reserved0: *const std::ffi::c_void,
    _reserved1: *const std::ffi::c_void,
    _reserved2: *const std::ffi::c_void,
    _reserved3: *const std::ffi::c_void,
    _slot4_get_version: *const std::ffi::c_void,
    _slot5_define_class: *const std::ffi::c_void,
    /// Slot 6
    pub find_class: unsafe extern "C" fn(*mut JNIEnv, *const c_char) -> jobject,
    /// Slots 7..=12 — six opaque entries between FindClass and Throw.
    _slots_7_to_12: [*const std::ffi::c_void; 6],
    /// Slot 13
    pub throw: unsafe extern "C" fn(*mut JNIEnv, jobject) -> c_int,
    /// Slot 14
    pub throw_new: unsafe extern "C" fn(*mut JNIEnv, jobject, *const c_char) -> c_int,
    _slots_15_to_30: [*const std::ffi::c_void; 16],
    /// Slot 31 — GetObjectClass(env, obj) -> jclass
    pub get_object_class: unsafe extern "C" fn(*mut JNIEnv, jobject) -> jobject,
    _slots_32_to_93: [*const std::ffi::c_void; 62],
    /// Slot 94 — GetFieldID(env, clazz, name, sig) -> jfieldID
    pub get_field_id: unsafe extern "C" fn(*mut JNIEnv, jobject, *const c_char, *const c_char) -> u64,
    /// Slots 95..=100 — GetObjectField, GetBooleanField, GetByteField,
    /// GetCharField, GetShortField, GetIntField (6 entries between
    /// GetFieldID and GetLongField).
    _slots_95_to_100: [*const std::ffi::c_void; 6],
    /// Slot 101 — GetLongField(env, obj, fieldID) -> jlong
    pub get_long_field: unsafe extern "C" fn(*mut JNIEnv, jobject, u64) -> i64,
    /// Slots 102..=168 — 67 opaque entries between GetLongField and GetStringUTFChars.
    _slots_102_to_168: [*const std::ffi::c_void; 67],
    /// Slot 169 — GetStringUTFChars(env, string, isCopy) -> const char*
    pub get_string_utf_chars: unsafe extern "C" fn(*mut JNIEnv, jstring, *mut u8) -> *const c_char,
    /// Slot 170 — ReleaseStringUTFChars(env, string, chars)
    pub release_string_utf_chars: unsafe extern "C" fn(*mut JNIEnv, jstring, *const c_char),
    /// Slot 171 — GetArrayLength(env, array) -> jsize
    pub get_array_length: unsafe extern "C" fn(*mut JNIEnv, jobject) -> i32,
    /// Slot 172 — NewObjectArray (opaque)
    _slot172_new_object_array: *const std::ffi::c_void,
    /// Slot 173 — GetObjectArrayElement(env, array, index) -> jobject
    pub get_object_array_element: unsafe extern "C" fn(*mut JNIEnv, jobject, i32) -> jobject,
    /// Slots 174..=214 — 41 opaque entries between GetObjectArrayElement and RegisterNatives.
    _slots_174_to_214: [*const std::ffi::c_void; 41],
    /// Slot 215 — RegisterNatives(env, clazz, methods, nMethods) -> jint
    pub register_natives: unsafe extern "C" fn(*mut JNIEnv, jobject, *const JNINativeMethod, c_int) -> c_int,
}

/// JNINativeMethod (jni.h) — the binding entry RegisterNatives consumes.
#[repr(C)]
pub struct JNINativeMethod {
    pub name: *const c_char,
    pub signature: *const c_char,
    pub fn_ptr: *const std::ffi::c_void,
}

/// JNI primitives — match OpenJDK's jni.h so the C ABI is identical.
/// `jobject`/`jclass`/`jstring` are pointer-sized handles. In jvmcraft these
/// are u32 obj_refs widened to u64 because that's what our JNI table uses.
pub type jobject = u64;
pub type jstring = u64;

/// Native: takes long, returns long * 2.
/// Verifies primitive arg/return ABI (no JNIEnv calls needed).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_TestJniDispatch_nativeDoubleLong(
    _env: *mut JNIEnv,
    _clazz: jobject,
    n: i64,
) -> i64 {
    n.wrapping_mul(2)
}

/// Native: takes a Java String, calls `GetStringUTFChars`, returns the length
/// of the resulting C string (or -1 if env is null, -2 if functions table
/// is null, -3 if GetStringUTFChars returned NULL).
/// Verifies JNIEnv pointer is valid AND `GetStringUTFChars` (slot 169) is
/// correctly wired. This is the same JNI surface JNA's
/// `Java_com_sun_jna_Native_invokePointer` uses to read string args before
/// calling `IOServiceMatching("AppleARMIODevice")` etc.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_TestJniDispatch_nativeStringLength(
    env: *mut JNIEnv,
    _clazz: jobject,
    s: jstring,
) -> i32 {
    if env.is_null() {
        return -1;
    }
    let functions = (*env).functions;
    if functions.is_null() {
        return -2;
    }
    let chars = ((*functions).get_string_utf_chars)(env, s, std::ptr::null_mut());
    if chars.is_null() {
        return -3;
    }
    let len = CStr::from_ptr(chars).to_bytes().len() as i32;
    ((*functions).release_string_utf_chars)(env, s, chars);
    len
}

/// Native: calls `(*env)->FindClass(env, "java/lang/Long")` and returns 1
/// if the result is non-null, 0 otherwise.
/// Verifies the JNIEnv function table is reachable AND `FindClass` (slot 6)
/// is correctly populated by jvmcraft.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_TestJniDispatch_nativeFindClassNonNull(
    env: *mut JNIEnv,
    _clazz: jobject,
) -> i32 {
    if env.is_null() {
        return -1;
    }
    let functions = (*env).functions;
    if functions.is_null() {
        return -2;
    }
    // C string literal for the class name — JNI expects internal slash form.
    let class_name = CStr::from_bytes_with_nul(b"java/lang/Long\0").unwrap();
    let result = ((*functions).find_class)(env, class_name.as_ptr());
    if result == 0 {
        0
    } else {
        1
    }
}

// ── RegisterNatives end-to-end test ──────────────────────────────────
//
// Two functions deliberately NOT exported under their Java mangled names
// (`Java_TestJniDispatch_*`). They can ONLY be reached if jvmcraft's
// RegisterNatives correctly stores `(class, method, sig) -> fn_ptr` and
// `find_symbol` consults that table before falling back to dlsym.
//
// The Java fixture defines `nativeRegisteredAdd(int, int)` with no
// prior System-loaded symbol of the right name; our JNI_OnLoad below
// registers it. Calling it should invoke `registered_add_int_int`.

/// Counter incremented every time RegisterNatives-bound `regAdd` is
/// called. Exposed via `Java_TestJniDispatch_nativeRegisteredCallCount`
/// so tests can assert it incremented.
static REGISTERED_CALL_COUNT: std::sync::atomic::AtomicI32 =
    std::sync::atomic::AtomicI32::new(0);

/// The function bound via RegisterNatives. Adds two ints and bumps the
/// call counter. Note: this function is NOT exported as
/// `Java_TestJniDispatch_nativeRegisteredAdd` — so dlsym won't find it,
/// only RegisterNatives can wire it up.
unsafe extern "C" fn registered_add_int_int(
    _env: *mut JNIEnv,
    _clazz: jobject,
    a: c_int,
    b: c_int,
) -> c_int {
    REGISTERED_CALL_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    a.wrapping_add(b)
}

/// Probe so the test driver can read the call counter.
/// (This one IS exported under the Java mangled name — it's a
/// debugging hook, not the thing under test.)
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_TestJniDispatch_nativeRegisteredCallCount(
    _env: *mut JNIEnv,
    _clazz: jobject,
) -> c_int {
    REGISTERED_CALL_COUNT.load(std::sync::atomic::Ordering::Relaxed)
}

// ── Chained native call (JNA Pointer.peer round-trip) ────────────────
//
// Reproduces the JNA pattern that surfaces in the OSHI/IOKit SEGV:
//   1. native A returns a long — the "fake CFDictionary*"
//   2. Java wraps it as `new FakePointer(longVal)` (peer field = long)
//   3. native B receives the FakePointer, reads `peer` via
//      GetFieldID + GetLongField, asserts it matches A's return.
//
// Sentinel chosen to catch sign-extension / truncation bugs:
//   0xDEAD_BEEF_CAFE_BABE — high bit set, distinct in every byte.

const SENTINEL_PEER: i64 = 0xDEAD_BEEF_CAFE_BABEu64 as i64;

/// Native A: returns a non-trivial long that Java will wrap into
/// FakePointer.peer. If our long-return marshalling truncates or
/// sign-extends incorrectly, the value Java sees won't match the
/// sentinel and the chained test fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_TestJniDispatch_nativeMakePeer(
    _env: *mut JNIEnv,
    _clazz: jobject,
) -> i64 {
    SENTINEL_PEER
}

/// Native: iterate an Object[] of FakePointers, sum their peer fields.
/// Same iteration JNA's Java_com_sun_jna_Native_invokeInt does on its
/// Object[] args parameter — the path that feeds Mojang's OSHI calls
/// like IOServiceGetMatchingServices(masterPort, matching, ref).
///
/// Returns:
///   sum of all peer fields on success
///   -1 if env or function table is null
///   -2 if array is null
///   -3 if GetArrayLength returned <= 0 (unexpected; we always pass 3)
///   -4 if GetObjectArrayElement returned NULL for a non-null index
///   -5 if GetFieldID("peer", "J") returned 0
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_TestJniDispatch_nativeSumPeers(
    env: *mut JNIEnv,
    _clazz: jobject,
    arr: jobject,
) -> i64 {
    if env.is_null() {
        return -1;
    }
    let functions = (*env).functions;
    if functions.is_null() {
        return -1;
    }
    if arr == 0 {
        return -2;
    }
    let len = ((*functions).get_array_length)(env, arr);
    if len <= 0 {
        return -3;
    }
    let first = ((*functions).get_object_array_element)(env, arr, 0);
    if first == 0 {
        return -4;
    }
    let name = CStr::from_bytes_with_nul(b"peer\0").unwrap();
    let sig = CStr::from_bytes_with_nul(b"J\0").unwrap();
    let fid = ((*functions).get_field_id)(env, ((*functions).get_object_class)(env, first), name.as_ptr(), sig.as_ptr());
    if fid == 0 {
        return -5;
    }

    let mut sum: i64 = 0;
    for i in 0..len {
        let elem = ((*functions).get_object_array_element)(env, arr, i);
        if elem == 0 {
            return -4;
        }
        let peer = ((*functions).get_long_field)(env, elem, fid);
        sum = sum.wrapping_add(peer);
    }
    sum
}

// ── Dereferenceable-pointer round-trip ───────────────────────────────
//
// Previous tests verify the bit pattern of a long survives every step
// of native→Java→native. This one goes one step further: the long
// must remain a *valid C pointer* after the round-trip — exactly what
// IOServiceGetMatchingServices needs. If the OSHI SEGV path is, e.g.,
// "JNA gives Java some heap-relative number that looks like a pointer
// but isn't one IOKit can dereference", this test catches it.
//
// Native A: malloc(8), write SENTINEL_DEREF into it, return its
//   address as i64.
// Native B: receives a FakePointer-like object, reads `peer`, casts
//   to *const i64, dereferences. Returns the read value.
//
// SENTINEL_DEREF is distinct from SENTINEL_PEER so a test failure
// can't be confused with a stale-cache hit on the previous test.

const SENTINEL_DEREF: i64 = 0x1234_5678_9ABC_DEF0u64 as i64;

/// Native A: leak-allocates 8 bytes, stores SENTINEL_DEREF, returns
/// the address. Memory is intentionally leaked — the test deals with
/// a single allocation, no cleanup needed in such a short-lived
/// fixture (ReleaseStringUTFChars-shaped cleanup gets its own test).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_TestJniDispatch_nativeAllocSentinel(
    _env: *mut JNIEnv,
    _clazz: jobject,
) -> i64 {
    // Box::leak gives us a stable raw pointer that won't be dropped.
    let leaked: &'static mut i64 = Box::leak(Box::new(SENTINEL_DEREF));
    leaked as *mut i64 as i64
}

/// Native B: receives FakePointer, reads peer, casts to *const i64,
/// dereferences. Returns:
///   the dereferenced value on success
///   -1 if env or function table is null
///   -2 if obj is null
///   -3 if GetFieldID returned 0
///   -4 if peer was 0 (would segv if dereferenced)
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_TestJniDispatch_nativeDerefPeer(
    env: *mut JNIEnv,
    _clazz: jobject,
    obj: jobject,
) -> i64 {
    if env.is_null() {
        return -1;
    }
    let functions = (*env).functions;
    if functions.is_null() {
        return -1;
    }
    if obj == 0 {
        return -2;
    }
    let name = CStr::from_bytes_with_nul(b"peer\0").unwrap();
    let sig = CStr::from_bytes_with_nul(b"J\0").unwrap();
    let fid = ((*functions).get_field_id)(env, ((*functions).get_object_class)(env, obj), name.as_ptr(), sig.as_ptr());
    if fid == 0 {
        return -3;
    }
    let peer = ((*functions).get_long_field)(env, obj, fid);
    if peer == 0 {
        return -4;
    }
    // The actual dereference. If `peer` isn't a valid address — e.g.
    // because we somewhere relocated it from the original address
    // returned by native A — this faults.
    *(peer as *const i64)
}

// ── Full JNA-shaped chained call (mimics the OSHI pattern) ───────────
//
// IOServiceGetMatchingServices(masterPort, matching, ref) is the call
// that SEGVs in the real Mojang run. Mimic its shape WITHOUT JNA:
//   args[0] = FakePointer(MASTER_PORT)   // pretend this is masterPort
//   args[1] = FakePointer(matching_addr) // result from a prior native call
//   args[2] = FakePointer(ref_buf_addr)  // pre-allocated ref buf
// Native iterates Object[], extracts each .peer via JNI, then
// *dereferences args[1].peer* — exactly what IOKit's IOCFSerialize
// does on the matching dict. Returns *matching + masterPort + ref_peer
// so a wrong extraction at any step leaves a recognizable signature.

const FULL_CHAIN_MASTER_PORT: i64 = 0x4242;

/// Iterate JNA-shaped args[] = [FakePointer, FakePointer, FakePointer].
/// Read each element's `peer` field, then dereference args[1].peer (the
/// "matching" CFDictionary*). Returns dereffed_value + master_port +
/// ref_peer.
///
/// Failure codes:
///   -1 env / functions null
///   -2 args null
///   -3 GetArrayLength returned != 3
///   -4 element fetch returned NULL
///   -5 GetFieldID failed
///   -7 args[1].peer was 0 (would SEGV on deref)
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_TestJniDispatch_nativeChainedDeref(
    env: *mut JNIEnv,
    _clazz: jobject,
    args: jobject,
) -> i64 {
    if env.is_null() {
        return -1;
    }
    let functions = (*env).functions;
    if functions.is_null() {
        return -1;
    }
    if args == 0 {
        return -2;
    }
    let len = ((*functions).get_array_length)(env, args);
    if len != 3 {
        return -3;
    }

    let elem0 = ((*functions).get_object_array_element)(env, args, 0);
    let elem1 = ((*functions).get_object_array_element)(env, args, 1);
    let elem2 = ((*functions).get_object_array_element)(env, args, 2);
    if elem0 == 0 || elem1 == 0 || elem2 == 0 {
        return -4;
    }

    let peer_name = CStr::from_bytes_with_nul(b"peer\0").unwrap();
    let peer_sig = CStr::from_bytes_with_nul(b"J\0").unwrap();
    let fid = ((*functions).get_field_id)(env, ((*functions).get_object_class)(env, elem1), peer_name.as_ptr(), peer_sig.as_ptr());
    if fid == 0 {
        return -5;
    }

    let master_port = ((*functions).get_long_field)(env, elem0, fid);
    let matching_addr = ((*functions).get_long_field)(env, elem1, fid);
    let ref_addr = ((*functions).get_long_field)(env, elem2, fid);

    if matching_addr == 0 {
        return -7;
    }

    // Dereference the matching pointer — the OSHI-shaped step.
    let dereffed = *(matching_addr as *const i64);
    dereffed.wrapping_add(master_port).wrapping_add(ref_addr)
}

/// Native B: receives a FakePointer (or any object with a `long peer`
/// field), reads peer via GetFieldID + GetLongField, returns:
///   the read peer value on success
///   -1 if env or functions table is null
///   -2 if obj is null
///   -3 if GetFieldID returned 0 (no such field)
///
/// The Rust test asserts B(A_result) == SENTINEL_PEER, exercising the
/// long-round-trip path: ffi return → Java long → field write → field
/// read via JNI → ffi arg. JNA does this between every chained
/// IOServiceMatching → IOServiceGetMatchingServices call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_TestJniDispatch_nativeReadPeer(
    env: *mut JNIEnv,
    _clazz: jobject,
    obj: jobject,
) -> i64 {
    if env.is_null() {
        return -1;
    }
    let functions = (*env).functions;
    if functions.is_null() {
        return -1;
    }
    if obj == 0 {
        return -2;
    }
    let name = CStr::from_bytes_with_nul(b"peer\0").unwrap();
    let sig = CStr::from_bytes_with_nul(b"J\0").unwrap();
    let fid = ((*functions).get_field_id)(env, ((*functions).get_object_class)(env, obj), name.as_ptr(), sig.as_ptr());
    if fid == 0 {
        return -3;
    }
    ((*functions).get_long_field)(env, obj, fid)
}

/// JNI_OnLoad: the JVM calls this when the library is loaded via
/// `System.load(...)`. We use it to register `nativeRegisteredAdd`
/// explicitly via RegisterNatives — the same mechanism JNA uses.
///
/// JavaVM* layout: pointer to a function table; we only need GetEnv
/// (slot 6) which gives us a JNIEnv*. We don't actually call GetEnv
/// because the ENV argument coming from jvmcraft can be passed through
/// — `(*env)->RegisterNatives(env, clazz, methods, n)` works directly.
///
/// Returns the JNI version (0x00010001 = JNI_VERSION_1_1).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn JNI_OnLoad(
    vm: *mut std::ffi::c_void,
    _reserved: *mut std::ffi::c_void,
) -> c_int {
    // JavaVM is *const *const JNIInvokeInterface_ ; slot 6 = GetEnv.
    // Pull JNIEnv* out so we can call RegisterNatives via the env table.
    type GetEnvFn = unsafe extern "C" fn(*mut std::ffi::c_void, *mut *mut JNIEnv, c_int) -> c_int;
    if vm.is_null() { return 0; }
    let vm_table = *(vm as *const *const *const std::ffi::c_void);
    if vm_table.is_null() { return 0; }
    // GetEnv is at slot 6 of the JNIInvokeInterface_ table
    let get_env_ptr = *vm_table.add(6);
    if get_env_ptr.is_null() { return 0; }
    let get_env: GetEnvFn = std::mem::transmute(get_env_ptr);

    let mut env: *mut JNIEnv = std::ptr::null_mut();
    if get_env(vm, &mut env, 0x00010001) != 0 || env.is_null() {
        return 0;
    }

    let functions = (*env).functions;
    if functions.is_null() { return 0; }

    let class_name = CStr::from_bytes_with_nul(b"TestJniDispatch\0").unwrap();
    let clazz = ((*functions).find_class)(env, class_name.as_ptr());
    if clazz == 0 { return 0; }

    // Bind nativeRegisteredAdd(int, int) → registered_add_int_int.
    let name = CStr::from_bytes_with_nul(b"nativeRegisteredAdd\0").unwrap();
    let sig = CStr::from_bytes_with_nul(b"(II)I\0").unwrap();
    let methods = [JNINativeMethod {
        name: name.as_ptr(),
        signature: sig.as_ptr(),
        fn_ptr: registered_add_int_int as *const std::ffi::c_void,
    }];
    let rc = ((*functions).register_natives)(env, clazz, methods.as_ptr(), 1);
    if rc != 0 {
        return 0;
    }

    0x00010001 // JNI_VERSION_1_1
}

/// Native: calls `(*env)->ThrowNew(env, clazz(IAE), "boom")` and returns 0.
/// Java side catches IllegalArgumentException; the test passes if the catch
/// block runs with the expected message.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_TestJniDispatch_nativeThrowIAE(
    env: *mut JNIEnv,
    _clazz: jobject,
) -> i32 {
    if env.is_null() {
        return -1;
    }
    let functions = (*env).functions;
    if functions.is_null() {
        return -2;
    }
    let iae_name = CStr::from_bytes_with_nul(b"java/lang/IllegalArgumentException\0").unwrap();
    let iae_class = ((*functions).find_class)(env, iae_name.as_ptr());
    if iae_class == 0 {
        return -3;
    }
    let msg = CStr::from_bytes_with_nul(b"boom from native\0").unwrap();
    let _ = ((*functions).throw_new)(env, iae_class, msg.as_ptr());
    // After ThrowNew, the JVM has a pending exception; the return value of a
    // native that called ThrowNew is conventionally ignored, but we return 0
    // to signal "ThrowNew was called". If Java sees this 0 returned without
    // catching the IAE, the bridge isn't propagating exceptions correctly.
    0
}
