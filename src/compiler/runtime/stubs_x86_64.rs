//! What compiled code calls and what calls it, on x86-64 (HotSpot's SharedRuntime::
//! java_calling_convention, gen_i2c_adapter, gen_c2i_adapter and generate_handler_blob, and
//! stubGenerator_x86_64).
//!
//! The interpreter is Rust code and calls an i2c adapter like a C function, so the
//! adapter is also the call stub: it saves the registers that C code expects to
//! keep and loads the thread register.
//!
//! Compiled code calls a method through its `CompiledEntry`, with the method in `METHOD`.
//! Until the method is compiled, that is `c2i_entry`, the same for all methods: Rust code finds
//! the arguments.
//!
//! A call to the VM goes through a stub that saves all registers, so that compiled code can
//! make it with anything in them. The arguments are in the first words of the frame;
//! the result comes back in `RESULT`. An exception goes on as `exceptions` says.

use super::adapters::AdapterEntry;
use super::dispatch::{InterfaceMethods, ITABLE_OFFSET};
use super::exceptions::enter_vm;
use super::frames::JavaFrameAnchor;
use super::vm_calls::VmCall;
use super::Environment;
use crate::class_loader::{class_file::ClassFile, methods::MethodInfo};
use crate::compiler::asm::x86_64::{Alu, Assembler, Mem, Reg, Xmm};
use crate::compiler::ci::signature::{BasicType, Signature};
use crate::compiler::{code::cache::CodeCache, code::nmethod::Nmethod, Bailout, FROM_COMPILED_ENTRY_OFFSET};
use crate::runtime::{jvm::JavaThread, safepoint::WorldLock, types::{Oop, Slot}};
use crate::utils::ju4;
use crate::runtime::jvm::vm;
use color_eyre::eyre::Result;
use std::mem::offset_of;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::OnceLock;

/// Holds the current JavaThread in compiled code.
pub(crate) const THREAD: Reg = Reg::R15;
/// Holds the called method at its entry.
pub(crate) const METHOD: Reg = Reg::Rbx;

/// j_rarg0 to j_rarg5: the C argument registers shifted by one, so that a call
/// from Java to C with the JNIEnv in front moves nothing.
pub(crate) const INT_ARGS: [Reg; 6] = [Reg::Rsi, Reg::Rdx, Reg::Rcx, Reg::R8, Reg::R9, Reg::Rdi];
const FLOAT_ARGS: usize = 8;

/// Where the caller puts an argument.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ArgLocation {
    Int(Reg),
    Float(Xmm),
    /// The nth word above the return address.
    Stack(usize),
}

impl ArgLocation { pub(crate) fn is_on_stack(self) -> bool { matches!(self, ArgLocation::Stack(_)) } }

/// SharedRuntime::java_calling_convention: the places of the arguments, and the
/// number of words on the stack.
pub(crate) fn java_calling_convention(params: &[BasicType]) -> (Vec<ArgLocation>, usize) {
    let mut ints = INT_ARGS.into_iter();
    let mut floats = (0..FLOAT_ARGS as u8).map(Xmm);
    let mut words = 0;
    let places = params.iter().map(|p| {
        let register = match p {
            BasicType::Float | BasicType::Double => floats.next().map(ArgLocation::Float),
            _ => ints.next().map(ArgLocation::Int),
        };
        register.unwrap_or_else(|| { words += 1; ArgLocation::Stack(words - 1) })
    }).collect();
    (places, words)
}

/// Calls `entry` with the arguments that start at `args` on the interpreter's
/// stack. The result is the bits of the value, floating-point ones too.
pub(crate) type I2cAdapter =
    unsafe extern "C" fn(args: *const Slot, entry: *const u8, thread: *mut JavaThread) -> u64;

/// Of an AdapterEntry.
pub(crate) struct Adapter {
    places: Vec<ArgLocation>,
    i2c: OnceLock<I2cAdapter>,
}

impl Adapter {
    pub(super) fn new(signature: &Signature) -> Self { Adapter { places: java_calling_convention(&signature.params).0, i2c: OnceLock::new() } }
}

impl AdapterEntry {
    pub(crate) fn i2c(&self, cache: &CodeCache) -> Result<I2cAdapter, Bailout> {
        if let Some(&i2c) = self.machine.i2c.get() { return Ok(i2c); }
        let code = cache.add(&gen_i2c_adapter(self))?;
        // SAFETY: gen_i2c_adapter makes a function of this type.
        Ok(*self.machine.i2c.get_or_init(|| unsafe { std::mem::transmute::<*const u8, I2cAdapter>(code) }))
    }
}

fn gen_i2c_adapter(adapter: &AdapterEntry) -> Vec<u8> {
    const CALLEE_SAVED: [Reg; 5] = [Reg::Rbx, Reg::R12, Reg::R13, Reg::R14, Reg::R15];
    // Neither passes an argument to compiled code.
    let (saved_args, entry) = (Reg::Rax, Reg::R11);
    let scratch = Reg::R13;

    let AdapterEntry { signature, machine: Adapter { places, .. } } = adapter;
    let stack_words = places.iter().filter(|p| matches!(p, ArgLocation::Stack(_))).count();
    let mut a = Assembler::default();
    a.push(Reg::Rbp);
    a.mov(true, Reg::Rbp, Reg::Rsp);
    for r in CALLEE_SAVED { a.push(r); }
    // Keep the stack aligned to 16 bytes at the call.
    let words = stack_words + (CALLEE_SAVED.len() + stack_words) % 2;
    a.alu_imm(true, Alu::Sub, Reg::Rsp, 8 * words as i32);
    a.mov(true, saved_args, Reg::Rdi);
    a.mov(true, entry, Reg::Rsi);
    a.mov(true, THREAD, Reg::Rdx);

    let mut slot = 0;
    for (&param, &place) in signature.params.iter().zip(places) {
        let arg = Mem::new(saved_args, 8 * slot);
        slot += param.size() as i32;
        match (place, param) {
            (ArgLocation::Int(r), BasicType::Int) => a.mov(false, r, arg),
            (ArgLocation::Int(r), _) => a.mov(true, r, arg),
            (ArgLocation::Float(x), BasicType::Float) => a.load_fp(false, x, arg),
            (ArgLocation::Float(x), _) => a.load_fp(true, x, arg),
            (ArgLocation::Stack(word), _) => {
                a.mov(true, scratch, arg);
                a.store(true, Mem::new(Reg::Rsp, 8 * word as i32), scratch);
            }
        }
    }
    a.call(entry);
    match signature.result {
        BasicType::Float => a.mov_from_xmm(false, Reg::Rax, Xmm(0)),
        BasicType::Double => a.mov_from_xmm(true, Reg::Rax, Xmm(0)),
        _ => {}
    }

    a.lea(Reg::Rsp, Mem::new(Reg::Rbp, -8 * CALLEE_SAVED.len() as i32));
    for r in CALLEE_SAVED.into_iter().rev() { a.pop(r); }
    a.pop(Reg::Rbp);
    a.ret();
    a.finish()
}

impl Nmethod {
    /// Call it from Rust code: the bits of its result. An exception is pending
    /// afterwards.
    ///
    /// # Safety
    /// `args` are the arguments as on the interpreter's stack; for code that replaces an
    /// interpreted frame, the address of the OSR buffer.
    #[inline(always)]
    pub(crate) unsafe fn call(&self, args: *const Slot, thread: *mut JavaThread) -> u64 {
        // SAFETY: see above.
        unsafe {
            let result = (self.i2c)(args, self.verified_entry(), thread);
            if let Some(panic) = (*thread).compiled.unwinding.take() { std::panic::resume_unwind(panic); }
            result
        }
    }
}

/// Where compiled code enters a method (Method::_from_compiled_entry): its code, or `c2i_entry`.
pub(crate) struct CompiledEntry(AtomicPtr<u8>);

impl Default for CompiledEntry {
    fn default() -> Self { CompiledEntry(AtomicPtr::new(c2i_entry as *mut u8)) }
}
impl CompiledEntry {
    pub(crate) fn set(&self, code: &Nmethod) { self.0.store(code.verified_entry() as *mut u8, Ordering::Release); }
    pub(crate) fn clear(&self) { self.0.store(c2i_entry as *mut u8, Ordering::Release); }
}

/// The argument registers as `c2i_entry` saves them.
#[repr(C)]
pub(super) struct ArgumentRegisters { ints: [u64; INT_ARGS.len()], floats: [u64; FLOAT_ARGS] }

const _: () = assert!(matches!((THREAD, METHOD), (Reg::R15, Reg::Rbx)) && size_of::<ArgumentRegisters>() == 112);

/// The entry of every method without compiled code, for calls from compiled code.
#[unsafe(naked)]
pub(crate) unsafe extern "C" fn c2i_entry() {
    std::arch::naked_asm!(
        "push rbp",
        "mov rbp, rsp",
        "sub rsp, 112",
        "mov [rsp], rsi",
        "mov [rsp + 8], rdx",
        "mov [rsp + 16], rcx",
        "mov [rsp + 24], r8",
        "mov [rsp + 32], r9",
        "mov [rsp + 40], rdi",
        "movsd [rsp + 48], xmm0",
        "movsd [rsp + 56], xmm1",
        "movsd [rsp + 64], xmm2",
        "movsd [rsp + 72], xmm3",
        "movsd [rsp + 80], xmm4",
        "movsd [rsp + 88], xmm5",
        "movsd [rsp + 96], xmm6",
        "movsd [rsp + 104], xmm7",
        "mov rdi, r15",
        "mov rsi, rbx",
        "mov rdx, rsp",
        "lea rcx, [rbp + 16]",
        "call {call}",
        // The caller takes the result from the register for its type.
        "movq xmm0, rax",
        "leave",
        "ret",
        call = sym call_from_compiled_code,
    )
}

unsafe extern "C" fn call_from_compiled_code(thread: *mut JavaThread, method: *const MethodInfo, registers: *const ArgumentRegisters, last_sp: *mut usize) -> u64 {
    // SAFETY: called by c2i_entry. A method stays as long as the VM.
    unsafe {
        enter_vm(thread, last_sp, |thread| {
            let result = thread.call_with_compiled_arguments(&*method, &*registers, last_sp).unwrap_or_else(|e| {
                thread.set_pending_report(&e);
                0
            });
            thread.deoptimize_a_lot();
            result
        })
    }
}

impl JavaThread {
    /// The bits of the result. `stack`: the arguments that are there.
    fn call_with_compiled_arguments(&mut self, method: &MethodInfo, registers: &ArgumentRegisters, stack: *const usize) -> Result<u64> {
        // Compiled code compares its stack pointer; here a local variable does.
        if (&raw const method as usize) < self.compiled.machine.stack_limit { return Ok(self.throw("java/lang/StackOverflowError", None)); }
        // MethodHandles::generate_method_handle_dispatch: the target has the same arguments.
        if method.is_invoke_basic() {
            let Some(target) = self.invoke_basic_target(registers.ints[0] as ju4)? else { return Ok(0) };
            // SAFETY: a method stays as long as the VM.
            return self.call_with_compiled_arguments(unsafe { &*target }, registers, stack);
        }
        let adapter: *const AdapterEntry = vm!(self, compile_broker).as_ref().expect("a compiler").adapters().entry(method);
        // SAFETY: it stays.
        let AdapterEntry { signature, machine: Adapter { places, .. } } = unsafe { &*adapter };
        let args = signature.params.iter().zip(places).map(|(&param, &place)| {
            let bits = match place {
                ArgLocation::Int(r) => registers.ints[INT_ARGS.iter().position(|&a| a == r).expect("an argument register")],
                ArgLocation::Float(x) => registers.floats[x.0 as usize],
                // SAFETY: the caller has put it there.
                ArgLocation::Stack(word) => unsafe { *stack.add(word) as u64 },
            };
            // The upper half has no meaning for these.
            (param, Slot(if matches!(param, BasicType::Int | BasicType::Float) { bits as u32 as u64 } else { bits }))
        });
        self.call_method(method, args)
    }
}

/// What a JavaThread has for its compiled code besides `CompiledState`: about its stack.
pub(crate) struct MachineState {
    /// What polls read (SafepointMechanism::polling_page).
    pub(crate) polling_page: usize,
    /// Compiled code doesn't call anything with the stack pointer below this.
    pub(crate) stack_limit: usize,
    /// On-stack replacement doesn't start below this.
    osr_limit: usize,
    /// The pthread that the limits are for.
    stack_owner: libc::pthread_t,
}

impl MachineState {
    pub(super) fn new(world: &WorldLock) -> Self { MachineState { polling_page: world.poll().page().address(), stack_limit: 0, osr_limit: 0, stack_owner: 0 } }
    /// Room for VM code that compiled code calls: HotSpot's guard zones. The frames of this VM need
    /// more than StackShadowPages.
    fn shadow_zone() -> usize { (176 << 10) + ((crate::runtime::arguments::flags().StackShadowPages as usize) << 12) }

    /// Know the stack of the thread that runs now.
    #[inline(always)]
    pub(crate) fn enter_stack(&mut self) {
        // SAFETY: no preconditions.
        let owner = unsafe { libc::pthread_self() };
        if self.stack_owner != owner { self.initialize_stack_limit(owner); }
    }

    /// Compiled code itself checks its stack.
    #[inline(always)]
    pub(super) fn can_enter(&mut self, _nmethod: &Nmethod, _anchor: *const JavaFrameAnchor) -> bool { true }

    /// Whether code for on-stack replacement can start. Unlike in HotSpot it runs above the
    /// frame that it replaces, and that again above it once the code is deoptimized. A loop
    /// that does so many times must leave the program enough of the stack.
    pub(super) fn can_enter_osr(&mut self, _nmethod: &Nmethod, _anchor: *const JavaFrameAnchor) -> bool {
        let here = 0u8;
        &raw const here as usize > self.osr_limit
    }

    /// The next call enters it in any case.
    pub(super) fn missed_in_loop(&mut self, _nmethod: &Nmethod) {}

    /// JavaThread::record_stack_base_and_size
    #[cold]
    fn initialize_stack_limit(&mut self, owner: libc::pthread_t) {
        let (mut base, mut size) = (std::ptr::null_mut(), 0);
        // SAFETY: the attributes of the thread itself.
        let bottom = unsafe {
            let mut attributes = std::mem::zeroed();
            assert_eq!(libc::pthread_getattr_np(owner, &mut attributes), 0, "the stack of a thread is unknown");
            libc::pthread_attr_getstack(&attributes, &mut base, &mut size);
            libc::pthread_attr_destroy(&mut attributes);
            base as usize
        };
        self.stack_limit = bottom + Self::shadow_zone();
        self.osr_limit = bottom + (size / 2).max(Self::shadow_zone());
        self.stack_owner = owner;
    }
}

/// The stubs for VmCall.
pub(crate) struct Stubs([usize; VmCall::ALL.len()]);

impl Stubs {
    pub(super) fn new(cache: &CodeCache) -> Result<Self, Bailout> {
        let mut stubs = [0; VmCall::ALL.len()];
        for call in VmCall::ALL { stubs[call as usize] = cache.add(&gen_stub(call))? as usize; }
        Ok(Stubs(stubs))
    }
}

impl Environment {
    /// The address of the stub for a call.
    pub(crate) fn stub(&self, call: VmCall) -> usize { self.stubs.0[call as usize] }
}

/// A stub changes this register only.
pub(crate) const RESULT: Reg = Reg::R10;

/// With the return address these leave the stack aligned to 16 bytes.
const SAVED: [Reg; 15] = {
    use Reg::*;
    [Rax, Rcx, Rdx, Rbx, Rbp, Rsi, Rdi, R8, R9, R10, R11, R12, R13, R14, R15]
};

/// Where a stub saves a register: bytes from the stack pointer before the call.
pub(crate) fn saved_register_offset(r: Reg) -> i32 {
    let i = SAVED.iter().position(|&s| s == r).expect("a register that stubs save");
    -8 * (i as i32 + 2)
}

const XMM_BYTES: i32 = 8 * 16;
/// Of a stub's frame with the return address.
const BELOW_SP: i32 = XMM_BYTES + 8 * (SAVED.len() as i32 + 1);

/// The same for the lower half of a floating-point register.
pub(crate) fn saved_float_register_offset(Xmm(x): Xmm) -> i32 { 8 * x as i32 - BELOW_SP }

fn gen_stub(call: VmCall) -> Vec<u8> {
    let mut a = Assembler::default();
    for r in SAVED { a.push(r); }
    a.alu_imm(true, Alu::Sub, Reg::Rsp, XMM_BYTES);
    for x in 0..16 { a.store_fp(true, Mem::new(Reg::Rsp, 8 * x as i32), Xmm(x)); }
    a.mov(true, Reg::Rdi, THREAD);
    a.lea(Reg::Rsi, Mem::new(Reg::Rsp, BELOW_SP));
    a.mov_imm(Reg::Rdx, call as usize as i64);
    a.mov_imm(Reg::Rax, call_vm as usize as i64);
    a.call(Reg::Rax);
    a.store(true, Mem::new(Reg::Rsp, BELOW_SP + saved_register_offset(RESULT)), Reg::Rax);
    for x in 0..16 { a.load_fp(true, Xmm(x), Mem::new(Reg::Rsp, 8 * x as i32)); }
    a.alu_imm(true, Alu::Add, Reg::Rsp, XMM_BYTES);
    for r in SAVED.into_iter().rev() { a.pop(r); }
    a.ret();
    a.finish()
}

/// `last_sp`: the stack pointer of the compiled frame. The return address is below.
unsafe extern "C" fn call_vm(thread: *mut JavaThread, last_sp: *mut usize, call: VmCall) -> u64 {
    // SAFETY: called by a stub, on the thread itself, with its frame.
    unsafe {
        if call == VmCall::FetchUnrollInfo {
            (*thread).fetch_unroll_info(last_sp as *const u64);
            return 0;
        }
        enter_vm(thread, last_sp, |thread| {
            let result = call.run(thread, last_sp as *const u64);
            if !call.is_leaf() || thread.has_pending() { thread.deoptimize_a_lot(); }
            result
        })
    }
}

/// Where the deoptimization handler finds the result of the call that returned to it, as
/// `ValueSource::Frame` (AbstractInterpreter::deopt_continue_after_entry).
pub(super) fn result_offset(result: BasicType, in_vm_result: bool) -> i32 {
    match result {
        _ if in_vm_result => saved_register_offset(RESULT),
        BasicType::Float | BasicType::Double => saved_float_register_offset(Xmm(0)),
        _ => saved_register_offset(Reg::Rax),
    }
}

/// Declares code to jump to with the return address on top of the stack, as a method
/// is entered. It runs `$run` as if the caller had called that.
macro_rules! entry_for_caller {
    ($(#[$doc:meta])* $name:ident, $run:expr) => {
        $(#[$doc])*
        #[unsafe(naked)]
        pub(crate) unsafe extern "C" fn $name() {
            unsafe extern "C" fn run(thread: *mut JavaThread, last_sp: *mut usize) -> u64 {
                let run: fn(&mut JavaThread) -> u64 = $run;
                // SAFETY: called by the code below.
                unsafe {
                    enter_vm(thread, last_sp, |thread| {
                        let result = run(thread);
                        thread.deoptimize_a_lot();
                        result
                    })
                }
            }
            std::arch::naked_asm!(
                "mov rdi, r15",
                "lea rsi, [rsp + 8]",
                "sub rsp, 8",
                "call {run}",
                "add rsp, 8",
                // The caller takes a result from the register for its type.
                "movq xmm0, rax",
                "ret",
                run = sym run,
            )
        }
    };
}

entry_for_caller!(
    /// Where a method goes that has left its frame with an exception pending.
    unwind_exception, |_| 0);
entry_for_caller!(
    /// For a method that has no room for its frame.
    throw_stack_overflow, |thread| thread.throw("java/lang/StackOverflowError", None));

/// For an interface call to an object of a class that doesn't implement it: entered as those
/// of `entry_for_caller`, with the receiver in rsi and the interface in rax.
#[unsafe(naked)]
pub(super) unsafe extern "C" fn throw_incompatible_class_change() {
    unsafe extern "C" fn run(thread: *mut JavaThread, last_sp: *mut usize, receiver: *const Oop, interface: *const ClassFile) -> u64 {
        // SAFETY: called by the code below. The receiver is alive, and classes stay.
        unsafe {
            let (class, interface) = ((*receiver).klass.get().expect("the class of an object"), &*interface);
            enter_vm(thread, last_sp, |thread| {
                thread.throw_not_implemented(class.get_name(), interface.get_name());
                thread.deoptimize_a_lot();
                0
            })
        }
    }
    std::arch::naked_asm!(
        "mov rdx, rsi",
        "mov rcx, rax",
        "mov rdi, r15",
        "lea rsi, [rsp + 8]",
        "sub rsp, 8",
        "call {run}",
        "add rsp, 8",
        "ret",
        run = sym run,
    )
}

entry_for_caller!(
    /// Where the deoptimization handler goes once it has left the frame.
    run_unpacked_frame, |thread| thread.run_unpacked_frame().unwrap_or_else(|e| {
        thread.set_pending_report(&e);
        0
    }));

/// Of a call through `interface_call`: the interface and the index of its method.
pub(crate) const INTERFACE: Reg = Reg::Rax;
pub(crate) const INTERFACE_INDEX: Reg = Reg::R10;

const _: () = assert!(matches!((METHOD, THREAD, INTERFACE, INTERFACE_INDEX), (Reg::Rbx, Reg::R15, Reg::Rax, Reg::R10)));

/// MethodHandle.linkToInterface: select the method for the receiver, which is the first
/// argument, and enter it.
#[unsafe(naked)]
pub(crate) unsafe extern "C" fn interface_call() {
    std::arch::naked_asm!(
        "mov ebx, [rsi + {klass}]",
        "mov rbx, [rbx + {itable}]",
        "2:",
        "mov r11, [rbx]",
        "cmp r11, rax",
        "je 3f",
        "add rbx, {entry_size}",
        "test r11, r11",
        "jnz 2b",
        "jmp {miss}",
        "3:",
        "mov rbx, [rbx + {methods}]",
        "mov rbx, [rbx + r10 * 8]",
        "jmp [rbx + {entry}]",
        klass = const offset_of!(Oop, klass),
        itable = const ITABLE_OFFSET,
        entry_size = const size_of::<InterfaceMethods>(),
        methods = const offset_of!(InterfaceMethods, methods),
        entry = const FROM_COMPILED_ENTRY_OFFSET,
        miss = sym throw_incompatible_class_change,
    )
}
