use color_eyre::eyre::{eyre, Result};
use std::ffi::c_void;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicI64, Ordering};

static NEXT_STUB: AtomicI64 = AtomicI64::new(1);
static STUBS: OnceLock<Mutex<HashMap<i64, u32>>> = OnceLock::new();

fn stubs() -> &'static Mutex<HashMap<i64, u32>> {
    STUBS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn make_stub(captured_state_mask: u32) -> Result<i64> {
    if captured_state_mask & !4 != 0 {
        return Err(eyre!("unsupported foreign captured state mask {captured_state_mask}"));
    }
    let id = NEXT_STUB.fetch_add(1, Ordering::Relaxed);
    stubs().lock().unwrap().insert(id, captured_state_mask);
    Ok(id)
}

pub(crate) fn stub_mask(id: i64) -> Result<u32> {
    stubs().lock().unwrap().get(&id).copied()
        .ok_or_else(|| eyre!("foreign downcall stub was freed"))
}

pub(crate) fn free_stub(id: i64) -> bool {
    stubs().lock().unwrap().remove(&id).is_some()
}

#[repr(C)]
struct FfiType {
    size: usize,
    alignment: u16,
    kind: u16,
    elements: *mut *mut FfiType,
}

#[repr(C)]
struct FfiCif {
    abi: u32,
    nargs: u32,
    arg_types: *mut *mut FfiType,
    return_type: *mut FfiType,
    bytes: u32,
    flags: u32,
    /// Room for FFI_EXTRA_CIF_FIELDS, which some architectures have.
    _extra: [u64; 4],
}

#[link(name = "ffi")]
unsafe extern "C" {
    static mut ffi_type_void: FfiType;
    static mut ffi_type_uint8: FfiType;
    static mut ffi_type_sint8: FfiType;
    static mut ffi_type_uint16: FfiType;
    static mut ffi_type_sint16: FfiType;
    static mut ffi_type_sint32: FfiType;
    static mut ffi_type_sint64: FfiType;
    static mut ffi_type_float: FfiType;
    static mut ffi_type_double: FfiType;
    fn ffi_prep_cif(
        cif: *mut FfiCif,
        abi: u32,
        nargs: u32,
        return_type: *mut FfiType,
        arg_types: *mut *mut FfiType,
    ) -> u32;
    fn ffi_call(
        cif: *mut FfiCif,
        function: unsafe extern "C" fn(),
        result: *mut c_void,
        args: *mut *mut c_void,
    );
}

fn ffi_type(descriptor: &str) -> Result<*mut FfiType> {
    match descriptor {
        "V" => Ok(&raw mut ffi_type_void),
        "Z" => Ok(&raw mut ffi_type_uint8),
        "B" => Ok(&raw mut ffi_type_sint8),
        "C" => Ok(&raw mut ffi_type_uint16),
        "S" => Ok(&raw mut ffi_type_sint16),
        "I" => Ok(&raw mut ffi_type_sint32),
        "J" => Ok(&raw mut ffi_type_sint64),
        "F" => Ok(&raw mut ffi_type_float),
        "D" => Ok(&raw mut ffi_type_double),
        _ => Err(eyre!("unsupported foreign argument type {descriptor}")),
    }
}

/// FFI_DEFAULT_ABI: FFI_UNIX64 on x86_64, else FFI_SYSV.
const DEFAULT_ABI: u32 = if cfg!(target_arch = "x86_64") { 2 } else { 1 };

/// Calls the function of a native method. The types are the first characters of descriptors,
/// and a small result has only its own bits.
///
/// SAFETY: `function` has that signature.
pub(crate) unsafe fn call_jni(function: *const c_void, arg_types: &[u8], args: &[u64], return_type: u8) -> Result<u64> {
    let name = |ty: u8| match ty {
        b'L' | b'[' => "J",
        b'V' => "V", b'Z' => "Z", b'B' => "B", b'C' => "C", b'S' => "S",
        b'I' => "I", b'J' => "J", b'F' => "F", _ => "D",
    };
    let types: Vec<&str> = arg_types.iter().map(|&ty| name(ty)).collect();
    unsafe { call(function as u64, &types, args, name(return_type), None) }
}

/// Call the SysV C ABI using the primitive storage types in a native linker leaf.
/// The first Java leaf argument is the function address and is excluded here.
pub(crate) unsafe fn call(
    address: u64,
    arg_types: &[&str],
    arg_bits: &[u64],
    return_type: &str,
    errno_address: Option<u64>,
) -> Result<u64> {
    if address == 0 || arg_types.len() != arg_bits.len() {
        return Err(eyre!("invalid foreign downcall"));
    }
    if errno_address == Some(0) {
        return Err(eyre!("null foreign captured state address"));
    }

    let mut cif: FfiCif = std::mem::zeroed();
    let mut types = arg_types.iter().map(|t| ffi_type(t)).collect::<Result<Vec<_>>>()?;
    let mut values = arg_bits.to_vec();
    let mut pointers = values.iter_mut()
        .map(|value| value as *mut u64 as *mut c_void)
        .collect::<Vec<_>>();
    let result_type = ffi_type(return_type)?;
    if ffi_prep_cif(&mut cif, DEFAULT_ABI, types.len() as u32, result_type, types.as_mut_ptr()) != 0 {
        return Err(eyre!("libffi could not prepare foreign downcall"));
    }
    let mut result = 0u64;
    ffi_call(
        &mut cif,
        std::mem::transmute::<usize, unsafe extern "C" fn()>(address as usize),
        &mut result as *mut u64 as *mut c_void,
        pointers.as_mut_ptr(),
    );
    if let Some(errno_address) = errno_address {
        // The capture layout contains only a 32-bit errno field.
        std::ptr::write_unaligned(errno_address as *mut i32, crate::utils::errno());
    }
    Ok(result)
}
