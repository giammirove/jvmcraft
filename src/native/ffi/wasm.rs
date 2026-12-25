//! In WebAssembly a call must name the types of the function. So for each list of types there is a
//! function that makes such calls, in a module of its own, which each thread links for itself.

use crate::compiler::asm::wasm::{function_type, link, module, Access, Function, Op, ValType};
use color_eyre::eyre::Result;
use fxhash::FxHashMap;
use std::cell::RefCell;
use std::ffi::c_void;

/// Gets the function and its arguments, of 8 bytes each, and returns the bits of the result.
type Caller = unsafe extern "C" fn(*const c_void, *const u64) -> u64;

thread_local! {
    /// By the types of the arguments, and at last that of the result.
    static CALLERS: RefCell<FxHashMap<Box<[u8]>, Caller>> = RefCell::default();
}

/// Of a descriptor's first character. References have 64 bits.
fn val_type(ty: u8) -> Option<ValType> {
    match ty {
        b'V' => None,
        b'J' | b'L' | b'[' => Some(ValType::I64),
        b'F' => Some(ValType::F32),
        b'D' => Some(ValType::F64),
        _ => Some(ValType::I32),
    }
}

fn make_caller(types: &[u8]) -> Caller {
    let mut f = Function::new(&[ValType::I32; 2], Some(ValType::I64));
    let (&result, args) = types.split_last().expect("the type of the result");
    let params: Vec<_> = args.iter().map(|&a| val_type(a).expect("the type of an argument")).collect();
    for (i, param) in params.iter().enumerate() {
        f.get(1);
        f.access(match param { ValType::I32 => Access::I32Load, ValType::I64 => Access::I64Load, ValType::F32 => Access::F32Load, ValType::F64 => Access::F64Load, ValType::V128 => unreachable!("Java has no such values") }, 8 * i as u32);
    }
    f.get(0);
    let result = val_type(result);
    f.call_indirect(function_type(&params, result));
    match result {
        None => f.i64(0),
        Some(ValType::I32) => f.op(Op::I64ExtendI32U),
        Some(ValType::I64) => {}
        Some(ValType::F32) => f.ops(&[Op::I32ReinterpretF32, Op::I64ExtendI32U]),
        Some(ValType::F64) => f.op(Op::I64ReinterpretF64),
        Some(ValType::V128) => unreachable!("Java has no such values"),
    }
    let name = format!("call_{}", String::from_utf8_lossy(types));
    // SAFETY: a function of this type.
    unsafe { std::mem::transmute::<usize, Caller>(link(&module(&[(&name, &f)], &[])).expect("no room for the code of a native call") as usize) }
}

/// Calls the function of a native method. The types are the first characters of descriptors, that of the
/// result behind those of the arguments, and a small result has only its own bits.
///
/// SAFETY: `function` has that signature.
pub(crate) unsafe fn call_jni(function: *const c_void, types: &[u8], args: &[u64]) -> Result<u64> {
    debug_assert_eq!(types.len(), args.len() + 1);
    // Not borrowed during the call, which can come back here.
    let known = CALLERS.with_borrow(|callers| callers.get(types).copied());
    let caller = known.unwrap_or_else(|| {
        let caller = make_caller(types);
        CALLERS.with_borrow_mut(|callers| callers.insert(types.into(), caller));
        caller
    });
    Ok(unsafe { caller(function, args.as_ptr()) })
}
