//! Calls of C functions through java.lang.foreign, and calls back (HotSpot's prims/downcallLinker.cpp
//! and upcallLinker.cpp, cpu/x86/downcallLinker_x86_64.cpp and upcallLinker_x86_64.cpp).
//!
//! The class library has decided which value goes where, as the C ABI wants it: a stub only has
//! to move them.

use color_eyre::eyre::{eyre, Result};

use crate::native::native_args::NativeArgs;
use crate::runtime::jni;
use crate::runtime::jvm::{vm, JavaThread};
use crate::runtime::types::Slot;
use crate::utils::ju4;

#[cfg_attr(target_arch = "x86_64", path = "stubs_x86_64.rs")]
#[cfg_attr(target_family = "wasm", path = "stubs_wasm.rs")]
mod stubs;

type Native = fn(&mut JavaThread, &NativeArgs, &str, &str, &str) -> Result<Slot>;

const ENTRY_POINT: &str = "jdk/internal/foreign/abi/NativeEntryPoint";
const UPCALL_LINKER: &str = "jdk/internal/foreign/abi/UpcallLinker";
const UPCALL_STUBS: &str = "jdk/internal/foreign/abi/UpcallStubs";

/// DowncallLinker::capture_state: the only state that there is outside of Windows.
const CAPTURES_ERRNO: i32 = 1 << 2;

/// VMStorage, with the types of X86_64Architecture.StorageType.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Storage {
    Integer(u8),
    Vector(u8),
    /// The offset in words behind the return address.
    Stack(u32),
    /// StubLocations: they are for the stub, not for the function.
    TargetAddress,
    ReturnBuffer,
    CapturedState,
}

/// The type of a value on the Java side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Type { Int, Long, Float, Double, Object, Void }

impl Type {
    fn of(descriptor: u8) -> Type {
        match descriptor {
            b'J' => Type::Long,
            b'F' => Type::Float,
            b'D' => Type::Double,
            b'V' => Type::Void,
            b'L' | b'[' => Type::Object,
            _ => Type::Int,
        }
    }
    fn is_two_slots(self) -> bool { matches!(self, Type::Long | Type::Double) }
    /// The value in a slot, of the bits in a register.
    fn slot(self, bits: u64) -> Slot {
        match self {
            Type::Int => Slot::int(bits as i32),
            Type::Float => Slot(bits as u32 as u64),
            _ => Slot(bits),
        }
    }
}

/// The parameters and the result of a method.
fn types_of(descriptor: &str) -> (Vec<Type>, Type) {
    let result = descriptor.as_bytes()[descriptor.rfind(')').expect("a method's descriptor") + 1];
    (jni::parameter_types(descriptor).into_iter().map(Type::of).collect(), Type::of(result))
}

// ---------------------------------------------------------------------------
// From Java to C
// ---------------------------------------------------------------------------

/// What NativeEntryPoint.downcallStubAddress points to. WebAssembly has no registers to fill.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
struct DowncallStub {
    /// Where each parameter goes. None: it is the offset of the object before it.
    arguments: Vec<Option<Storage>>,
    results: Vec<Storage>,
    needs_return_buffer: bool,
    captured_state: i32,
    /// Not for Linker.Option.critical.
    needs_transition: bool,
    stack_words: usize,
}

// ---------------------------------------------------------------------------
// From C to Java
// ---------------------------------------------------------------------------

/// What the code of an upcall stub knows. WebAssembly has none.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
struct UpcallStub {
    vm: *const std::ffi::c_void,
    /// The method handle that gets the values, a slot of the global handles.
    handle: u32,
    parameters: Vec<Type>,
    result: Type,
    /// Where they come from.
    arguments: Vec<Storage>,
    results: Vec<Storage>,
    /// Its size, if there is one.
    return_buffer: Option<usize>,
}

impl UpcallStub {
    /// Calls the method handle with the values of the parameters, by their numbers.
    ///
    /// SAFETY: the VM that made the stub is there.
    unsafe fn call(&self, value: impl Fn(usize) -> u64) -> Slot {
        unsafe {
            jni::upcall(self.vm, |jt| {
                let handle = vm!(jt, heap).vm_global(self.handle);
                let mut slots = vec![Slot::obj_ref(handle)];
                for (i, ty) in self.parameters.iter().enumerate() {
                    slots.push(ty.slot(value(i)));
                    // The value of a long or double is in the first of its two slots.
                    if ty.is_two_slots() { slots.push(Slot::NONE); }
                }
                let method = jt.invoke_basic_target(handle)?.ok_or_else(|| eyre!("an upcall without a method handle"))?;
                jt.call_method_ptr(method, &slots, self.result == Type::Void, self.result.is_two_slots())
            })
        }
    }
}

// ---------------------------------------------------------------------------
// The native methods
// ---------------------------------------------------------------------------

impl JavaThread {
    pub(crate) fn lookup_foreign(class: &str, name: &str) -> Option<Native> {
        Some(match (class, name) {
            (ENTRY_POINT, "makeDowncallStub") => |jt, args, _, _, _| jt.make_downcall_stub(args),
            (ENTRY_POINT, "freeDowncallStub0") => |_, args, _, _, _| {
                // SAFETY: from `make_downcall_stub`, and nothing has the entry point any more.
                drop(unsafe { Box::from_raw(args.params[0].as_long() as *mut DowncallStub) });
                Ok(Slot::int(1))
            },
            (UPCALL_LINKER, "makeUpcallStub") => |jt, args, _, _, _| jt.make_upcall_stub(args),
            (UPCALL_STUBS, "freeUpcallStub0") => |jt, args, _, _, _| {
                // SAFETY: its arena is closed.
                let stub = unsafe { stubs::remove_upcall(args.params[0].as_long() as usize) };
                vm!(jt, heap).release_vm_global(stub.handle);
                Ok(Slot::int(1))
            },
            _ => return None,
        })
    }

    /// ForeignGlobals::parse_vmstorage, of an array.
    fn storages(&mut self, array: ju4) -> Result<Vec<Option<Storage>>> {
        let heap = vm!(self, heap);
        let array = heap.get_array_view(array)?;
        (0..array.len()).map(|i| {
            let storage = array.get(i)?.as_ref();
            if storage == 0 { return Ok(None); }
            let storage = heap.get_obj_view(storage)?;
            let index = storage.get_field("indexOrOffset")?.as_int();
            Ok(Some(match (storage.get_field("type")?.as_int(), index) {
                (0, 0..16) => Storage::Integer(index as u8),
                (1, 0..16) => Storage::Vector(index as u8),
                (3, _) => Storage::Stack(index as u32 / 8),
                (4, 0) => Storage::TargetAddress,
                (4, 1) => Storage::ReturnBuffer,
                (4, 2) => Storage::CapturedState,
                (ty, _) => return Err(eyre!("a register of type {ty} with number {index}")),
            }))
        }).collect()
    }

    /// NEP_makeDowncallStub
    fn make_downcall_stub(&mut self, args: &NativeArgs) -> Result<Slot> {
        let arguments = self.storages(args.params[2].as_ref())?;
        let results = self.storages(args.params[3].as_ref())?.into_iter().flatten().collect();
        let stack_words = arguments.iter().flatten().map(|s| if let Storage::Stack(i) = s { *i as usize + 1 } else { 0 }).max().unwrap_or(0);
        let stub = DowncallStub {
            arguments, results, stack_words,
            needs_return_buffer: args.params[4].as_int() != 0,
            captured_state: args.params[5].as_int(),
            needs_transition: args.params[6].as_int() != 0,
        };
        Ok(Slot::long(Box::into_raw(Box::new(stub)) as i64))
    }

    /// UL_MakeUpcallStub
    fn make_upcall_stub(&mut self, args: &NativeArgs) -> Result<Slot> {
        let handle = args.params[0].as_ref();
        let registers = vm!(self, heap).get_obj_view(args.params[2].as_ref())?;
        let (arguments, results) = (registers.get_field("argRegs")?.as_ref(), registers.get_field("retRegs")?.as_ref());
        let arguments: Vec<_> = self.storages(arguments)?.into_iter().flatten().collect();
        let results = self.storages(results)?.into_iter().flatten().collect();
        let method = self.invoke_basic_target(handle)?.ok_or_else(|| eyre!("an upcall stub without a method handle"))?;
        // SAFETY: a method stays as long as the VM.
        let (mut parameters, result) = types_of(unsafe { &*method }.get_descriptor());
        // The handle itself.
        parameters.remove(0);
        let return_buffer = (args.params[3].as_int() != 0).then(|| args.params[4].as_long() as usize);
        if parameters.len() != arguments.len() {
            return Err(eyre!("{} registers for the {} parameters of an upcall", arguments.len(), parameters.len()));
        }
        let handle = vm!(self, heap).new_vm_global(handle);
        let stub = Box::new(UpcallStub { vm: jni::java_vm(self), handle, parameters, result, arguments, results, return_buffer });
        // For 0 the class library throws an OutOfMemoryError.
        Ok(Slot::long(stubs::add_upcall(stub).unwrap_or(0) as i64))
    }

    /// linkToNative: the arguments are on the operand stack, and the NativeEntryPoint above them.
    pub(crate) fn exec_native_link_to_native(&mut self, descriptor: &str) -> Result<Option<Slot>> {
        let (types, result) = types_of(descriptor);
        let mut values = vec![0; types.len()];
        for (i, ty) in types.iter().enumerate().rev() {
            values[i] = if ty.is_two_slots() { self.pop_stack_cat2()? } else { self.pop_stack()? }.0;
        }
        let value = self.call_native_entry_point(&types, &values, result)?;
        match result {
            Type::Void => {}
            ty if ty.is_two_slots() => self.push_stack_cat2(value)?,
            _ => self.push_stack(value)?,
        }
        Ok(None)
    }

    /// The same with the arguments in `values`, the NativeEntryPoint last.
    #[cfg(jit)]
    pub(crate) fn link_to_native(&mut self, descriptor: &str, values: &[u64]) -> Result<Slot> {
        let (types, result) = types_of(descriptor);
        self.call_native_entry_point(&types, values, result)
    }

    fn call_native_entry_point(&mut self, types: &[Type], values: &[u64], result: Type) -> Result<Slot> {
        let entry_point = *values.last().ok_or_else(|| eyre!("linkToNative without arguments"))?;
        let stub = vm!(self, heap).get_obj_view(entry_point)?.get_field("downcallStubAddress")?.as_long() as *const DowncallStub;
        // SAFETY: the stub stays as long as its entry point, which the caller has.
        unsafe { (*stub).call(self, types, values, result) }
    }
}
