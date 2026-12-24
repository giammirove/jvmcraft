//! The stubs of WebAssembly. Java sees the ABI of Linux on x86-64 (src/native/native_impl.rs), where
//! addresses have 64 bits, and so have those that the functions of web/ take and return.

use color_eyre::eyre::Result;
use smallvec::SmallVec;

use super::{DowncallStub, Storage, Type, UpcallStub, CAPTURES_ERRNO};
use crate::native::ffi::call_jni;
use crate::runtime::jni;
use crate::runtime::jvm::JavaThread;
use crate::runtime::types::Slot;
use crate::utils::{errno, errno_for_java};

/// The number of vector registers that a call uses, which only functions with variable arguments read.
const VECTOR_COUNT: Storage = Storage::Integer(0);

impl Type {
    fn descriptor(self) -> u8 {
        match self {
            Type::Int => b'I', Type::Long => b'J', Type::Float => b'F', Type::Double => b'D',
            Type::Object => b'L', Type::Void => b'V',
        }
    }
}

impl DowncallStub {
    /// SAFETY: the values are those of the leaf's parameters.
    pub(super) unsafe fn call(&self, jt: &mut JavaThread, types: &[Type], values: &[u64], result: Type) -> Result<Slot> {
        let (mut target, mut captured_state) = (0, 0);
        let (mut arg_types, mut args) = (SmallVec::<[u8; 24]>::new(), SmallVec::<[u64; 24]>::new());
        for (i, storage) in self.arguments.iter().enumerate() {
            match *storage {
                None | Some(VECTOR_COUNT) => {}
                Some(Storage::TargetAddress) => target = values[i],
                Some(Storage::CapturedState) => captured_state = values[i],
                Some(Storage::ReturnBuffer) => unimplemented!("a C function that returns a struct in two registers"),
                // pd_add_offset_to_oop: only critical calls have objects, which don't move meanwhile.
                Some(_) if types[i] == Type::Object => { arg_types.push(b'J'); args.push(values[i].wrapping_add(values[i + 1])); }
                Some(_) => { arg_types.push(types[i].descriptor()); args.push(values[i]); }
            }
        }
        arg_types.push(result.descriptor());
        // SAFETY: that the function has these parameters is up to who made its handle, a restricted method.
        let call = || unsafe {
            let value = call_jni(target as usize as *const _, &arg_types, &args);
            (value, errno_for_java(errno()))
        };
        let (value, errno) = if self.needs_transition { jni::call_native(jt, |_| Ok(()), |()| call(), |r| r)? } else { call() };
        // SAFETY: the class library has allocated it.
        if self.captured_state & CAPTURES_ERRNO != 0 { unsafe { (captured_state as usize as *mut i32).write_unaligned(errno); } }
        Ok(if result == Type::Void { Slot::NONE } else { result.slot(value?) })
    }
}

/// Calls Java for the functions of web/. The arguments are numbers of 64 bits.
///
/// SAFETY: `stub` is an address from `add_upcall`, and `args` has its arguments.
#[unsafe(no_mangle)]
unsafe extern "C" fn jvmcraft_upcall(stub: u64, args: *const u64) -> u64 {
    unsafe { (*(stub as usize as *const UpcallStub)).call(|i| args.add(i).read()).0 }
}

/// Not the address of a function: these are only in the table of the thread that adds them.
pub(super) fn add_upcall(stub: Box<UpcallStub>) -> Option<usize> { Some(Box::into_raw(stub) as usize) }

/// SAFETY: from `add_upcall`, and C doesn't call it any more.
pub(super) unsafe fn remove_upcall(at: usize) -> Box<UpcallStub> { unsafe { Box::from_raw(at as *mut UpcallStub) } }
