//! Calls of C functions through java.lang.foreign, and calls back (HotSpot's prims/downcallLinker.cpp
//! and upcallLinker.cpp, cpu/x86/downcallLinker_x86_64.cpp and upcallLinker_x86_64.cpp).
//!
//! The class library has decided which value goes where, as the C ABI wants it: a stub only has
//! to move them. Here both kinds move them by way of `Registers`.

use std::arch::naked_asm;
use std::sync::Mutex;

use color_eyre::eyre::{eyre, Result};

use crate::native::native_args::NativeArgs;
use crate::runtime::jni;
use crate::runtime::jvm::{vm, JavaThread};
use crate::runtime::types::Slot;
use crate::utils::{errno, ju4};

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

/// The registers of a call by their numbers, as VMStorage has them. Of a vector there is only what a
/// float or double needs.
#[repr(C)]
#[derive(Default)]
struct Registers {
    integer: [u64; 16],
    vector: [u64; 16],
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

/// What NativeEntryPoint.downcallStubAddress points to.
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

/// Calls `function` with these registers and `stack_words` words at `stack`. Its results are in the
/// registers then.
#[unsafe(naked)]
unsafe extern "C" fn call_with_registers(function: u64, registers: *mut Registers, stack: *const u64, stack_words: usize) {
    naked_asm!(
        "push rbp",
        "mov rbp, rsp",
        "push rbx",
        "push r12",
        "mov rbx, rsi",
        "mov r11, rdi",
        // The arguments on the stack, which stays aligned to 16 bytes.
        "lea rax, [rcx + 1]",
        "and rax, -2",
        "shl rax, 3",
        "sub rsp, rax",
        "mov rsi, rdx",
        "mov rdi, rsp",
        "rep movsq",
        "movsd xmm0, [rbx + 128]",
        "movsd xmm1, [rbx + 136]",
        "movsd xmm2, [rbx + 144]",
        "movsd xmm3, [rbx + 152]",
        "movsd xmm4, [rbx + 160]",
        "movsd xmm5, [rbx + 168]",
        "movsd xmm6, [rbx + 176]",
        "movsd xmm7, [rbx + 184]",
        "mov rax, [rbx]",
        "mov rcx, [rbx + 8]",
        "mov rdx, [rbx + 16]",
        "mov rsi, [rbx + 48]",
        "mov rdi, [rbx + 56]",
        "mov r8, [rbx + 64]",
        "mov r9, [rbx + 72]",
        "call r11",
        "mov [rbx], rax",
        "mov [rbx + 16], rdx",
        "movsd [rbx + 128], xmm0",
        "movsd [rbx + 136], xmm1",
        "lea rsp, [rbp - 16]",
        "pop r12",
        "pop rbx",
        "pop rbp",
        "ret",
    )
}

impl DowncallStub {
    /// SAFETY: the values are those of the leaf's parameters.
    unsafe fn call(&self, jt: &mut JavaThread, types: &[Type], values: &[u64], result: Type) -> Result<Slot> {
        let mut registers = Registers::default();
        let mut few = [0u64; 32];
        let mut many = vec![];
        let stack = if self.stack_words <= few.len() { &mut few[..] } else { many.resize(self.stack_words, 0); &mut many[..] };
        let (mut target, mut return_buffer, mut captured_state) = (0, 0, 0);
        for (i, storage) in self.arguments.iter().enumerate() {
            let Some(storage) = *storage else { continue };
            // pd_add_offset_to_oop: only critical calls have objects, which don't move meanwhile.
            let value = if types[i] == Type::Object { values[i].wrapping_add(values[i + 1]) } else { values[i] };
            match storage {
                Storage::Integer(i) => registers.integer[i as usize] = value,
                Storage::Vector(i) => registers.vector[i as usize] = value,
                Storage::Stack(i) => stack[i as usize] = value,
                Storage::TargetAddress => target = value,
                Storage::ReturnBuffer => return_buffer = value,
                Storage::CapturedState => captured_state = value,
            }
        }
        let (at, stack) = (&raw mut registers, stack.as_ptr());
        // SAFETY: that the function has these parameters is up to who made its handle, a restricted method.
        let call = || unsafe {
            call_with_registers(target, at, stack, self.stack_words);
            errno()
        };
        let errno = if self.needs_transition { jni::call_native(jt, |_| Ok(()), |()| call(), |errno| errno)? } else { call() };
        // SAFETY: the class library has allocated both buffers.
        unsafe {
            if self.captured_state & CAPTURES_ERRNO != 0 { (captured_state as *mut i32).write_unaligned(errno); }
            if self.needs_return_buffer {
                let mut at = return_buffer as *mut u8;
                for &storage in &self.results {
                    let (value, size) = match storage {
                        Storage::Integer(i) => (registers.integer[i as usize], 8),
                        Storage::Vector(i) => (registers.vector[i as usize], 16),
                        _ => unreachable!("results are in registers"),
                    };
                    at.cast::<u64>().write_unaligned(value);
                    at = at.add(size);
                }
            }
        }
        Ok(match self.results.first() {
            Some(Storage::Vector(i)) if !self.needs_return_buffer => result.slot(registers.vector[*i as usize]),
            Some(Storage::Integer(i)) if !self.needs_return_buffer => result.slot(registers.integer[*i as usize]),
            _ => Slot::NONE,
        })
    }
}

// ---------------------------------------------------------------------------
// From C to Java
// ---------------------------------------------------------------------------

/// What the code of an upcall stub knows.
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

/// The entry of all upcalls, with the stub in r10.
#[unsafe(naked)]
unsafe extern "C" fn upcall_entry() {
    naked_asm!(
        "push rbp",
        "mov rbp, rsp",
        "sub rsp, 256",
        "mov [rsp], rax",
        "mov [rsp + 8], rcx",
        "mov [rsp + 16], rdx",
        "mov [rsp + 48], rsi",
        "mov [rsp + 56], rdi",
        "mov [rsp + 64], r8",
        "mov [rsp + 72], r9",
        "movsd [rsp + 128], xmm0",
        "movsd [rsp + 136], xmm1",
        "movsd [rsp + 144], xmm2",
        "movsd [rsp + 152], xmm3",
        "movsd [rsp + 160], xmm4",
        "movsd [rsp + 168], xmm5",
        "movsd [rsp + 176], xmm6",
        "movsd [rsp + 184], xmm7",
        "mov rdi, r10",
        "mov rsi, rsp",
        // Behind the saved rbp and the return address.
        "lea rdx, [rbp + 16]",
        "call {upcall}",
        "mov rax, [rsp]",
        "mov rdx, [rsp + 16]",
        "movsd xmm0, [rsp + 128]",
        "movsd xmm1, [rsp + 136]",
        "leave",
        "ret",
        upcall = sym upcall,
    )
}

unsafe extern "C" fn upcall(stub: &UpcallStub, registers: &mut Registers, stack: *const u64) {
    let mut buffer = vec![0u64; stub.return_buffer.unwrap_or(0).div_ceil(8)];
    let buffer_address = buffer.as_mut_ptr() as u64;
    let value = |registers: &Registers, storage: Storage| match storage {
        Storage::ReturnBuffer => buffer_address,
        Storage::Integer(i) => registers.integer[i as usize],
        Storage::Vector(i) => registers.vector[i as usize],
        // SAFETY: C calls the stub as the function that it was made for.
        Storage::Stack(i) => unsafe { stack.add(i as usize).read() },
        Storage::TargetAddress | Storage::CapturedState => unreachable!("only for calls from Java"),
    };
    // SAFETY: the VM that made the stub.
    let result = unsafe {
        jni::upcall(stub.vm, |jt| {
            let handle = vm!(jt, heap).vm_global(stub.handle);
            let mut slots = vec![Slot::obj_ref(handle)];
            for (ty, &storage) in stub.parameters.iter().zip(&stub.arguments) {
                slots.push(ty.slot(value(registers, storage)));
                // The value of a long or double is in the first of its two slots.
                if ty.is_two_slots() { slots.push(Slot::NONE); }
            }
            let method = jt.invoke_basic_target(handle)?.ok_or_else(|| eyre!("an upcall without a method handle"))?;
            jt.call_method_ptr(method, &slots, stub.result == Type::Void, stub.result.is_two_slots())
        })
    };
    if stub.return_buffer.is_some() {
        let mut at = 0;
        for &storage in &stub.results {
            match storage {
                Storage::Integer(i) => { registers.integer[i as usize] = buffer[at]; at += 1; }
                Storage::Vector(i) => { registers.vector[i as usize] = buffer[at]; at += 2; }
                _ => unreachable!("results are in registers"),
            }
        }
    } else {
        match stub.results.first() {
            Some(Storage::Vector(i)) => registers.vector[*i as usize] = result.0,
            Some(Storage::Integer(i)) => registers.integer[*i as usize] = result.0,
            _ => {}
        }
    }
}

/// The code of the upcall stubs: each loads its `UpcallStub`, and jumps to `upcall_entry`.
struct UpcallCode { page: usize, used: usize, free: Vec<usize> }

const STUB_SIZE: usize = 32;
const CODE_SIZE: usize = 64 << 10;

static UPCALL_CODE: Mutex<UpcallCode> = Mutex::new(UpcallCode { page: 0, used: CODE_SIZE, free: vec![] });

impl UpcallCode {
    /// None: no memory.
    fn add(&mut self, stub: Box<UpcallStub>) -> Option<usize> {
        let at = match self.free.pop() {
            Some(at) => at,
            None => {
                if self.used + STUB_SIZE > CODE_SIZE {
                    // SAFETY: a new anonymous mapping.
                    let page = unsafe {
                        libc::mmap(std::ptr::null_mut(), CODE_SIZE, libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0)
                    };
                    if page == libc::MAP_FAILED { return None; }
                    (self.page, self.used) = (page as usize, 0);
                }
                self.used += STUB_SIZE;
                self.page + self.used - STUB_SIZE
            }
        };
        let mut code = Vec::with_capacity(STUB_SIZE);
        // mov r10, stub; mov r11, upcall_entry; jmp r11
        code.extend([0x49, 0xba]);
        code.extend((Box::into_raw(stub) as u64).to_le_bytes());
        code.extend([0x49, 0xbb]);
        code.extend((upcall_entry as unsafe extern "C" fn() as usize as u64).to_le_bytes());
        code.extend([0x41, 0xff, 0xe3]);
        // SAFETY: nobody has the address of this part of the mapping.
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len()); }
        Some(at)
    }

    /// SAFETY: from `add`, and C doesn't call it any more.
    unsafe fn remove(&mut self, at: usize) -> Box<UpcallStub> {
        self.free.push(at);
        unsafe { Box::from_raw(((at + 2) as *const u64).read_unaligned() as *mut UpcallStub) }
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
                let stub = unsafe { UPCALL_CODE.lock().unwrap().remove(args.params[0].as_long() as usize) };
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
        Ok(Slot::long(UPCALL_CODE.lock().unwrap().add(stub).unwrap_or(0) as i64))
    }

    /// linkToNative: the arguments are on the operand stack, and the NativeEntryPoint above them.
    pub(crate) fn exec_native_link_to_native(&mut self, descriptor: &str) -> Result<Option<Slot>> {
        let (types, result) = types_of(descriptor);
        let mut values = vec![0; types.len()];
        for (i, ty) in types.iter().enumerate().rev() {
            values[i] = if ty.is_two_slots() { self.pop_stack_cat2()? } else { self.pop_stack()? }.0;
        }
        let entry_point = *values.last().ok_or_else(|| eyre!("linkToNative without arguments"))?;
        let stub = vm!(self, heap).get_obj_view(entry_point)?.get_field("downcallStubAddress")?.as_long() as *const DowncallStub;
        // SAFETY: the stub stays as long as its entry point, which the caller has.
        let value = unsafe { (*stub).call(self, &types, &values, result)? };
        match result {
            Type::Void => {}
            ty if ty.is_two_slots() => self.push_stack_cat2(value)?,
            _ => self.push_stack(value)?,
        }
        Ok(None)
    }
}
