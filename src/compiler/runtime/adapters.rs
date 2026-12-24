//! Calls between the interpreter and compiled code, and the convention of compiled
//! code (HotSpot's SharedRuntime::java_calling_convention, gen_i2c_adapter and
//! gen_c2i_adapter).
//!
//! The interpreter is Rust code and calls an i2c adapter like a C function, so the
//! adapter is also the call stub: it saves the registers that C code expects to
//! keep and loads the thread register.
//!
//! Compiled code calls a method through `MethodState::from_compiled_entry`, with the
//! method in `METHOD`. Until the method is compiled, that is `c2i_entry`, the same for
//! all methods: Rust code finds the arguments.

use super::exceptions::enter_vm;
use crate::class_loader::methods::MethodInfo;
use crate::compiler::asm::x86_64::{Alu, Assembler, Mem, Reg, Xmm};
use crate::compiler::ci::signature::{BasicType, Signature};
use crate::compiler::{code::cache::CodeCache, code::nmethod::Nmethod, policy, Bailout};
use crate::native::native_args::NativeArgs;
use crate::runtime::jvm::JavaThread;
use crate::runtime::types::Slot;
use crate::utils::ju4;
use crate::vm;
use color_eyre::eyre::Result;
use parking_lot::Mutex;
use smallvec::SmallVec;
use fxhash::FxHashMap as HashMap;
use std::sync::atomic::Ordering;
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

/// What calls to the methods with a signature need (AdapterHandlerEntry).
pub(crate) struct AdapterEntry {
    signature: Signature,
    places: Vec<ArgLocation>,
    i2c: OnceLock<I2cAdapter>,
}

/// By signature (AdapterHandlerLibrary). An entry stays as long as the library.
#[derive(Default)]
pub(crate) struct AdapterLibrary(Mutex<HashMap<Signature, Box<AdapterEntry>>>);

impl AdapterLibrary {
    /// The entry of a method, which the method keeps.
    pub(crate) fn entry(&self, method: &MethodInfo) -> &AdapterEntry {
        let known = &method.compilation.adapter;
        // SAFETY: from this library: a method and its compile broker are of one VM.
        if let Some(entry) = unsafe { known.load(Ordering::Acquire).as_ref() } { return entry; }
        let entry = self.entry_for(Signature::of(method));
        known.store(entry as *const AdapterEntry as *mut AdapterEntry, Ordering::Release);
        entry
    }

    pub(crate) fn entry_for(&self, signature: Signature) -> &AdapterEntry {
        let mut entries = self.0.lock();
        let entry: *const AdapterEntry = &**entries.entry(signature).or_insert_with_key(|signature| {
            let (places, _) = java_calling_convention(&signature.params);
            Box::new(AdapterEntry { signature: signature.clone(), places, i2c: OnceLock::new() })
        });
        // SAFETY: boxed, and never removed.
        unsafe { &*entry }
    }

    pub(crate) fn i2c(&self, cache: &CodeCache, entry: &AdapterEntry) -> Result<I2cAdapter, Bailout> {
        if let Some(&i2c) = entry.i2c.get() { return Ok(i2c); }
        let code = cache.add(&gen_i2c_adapter(entry))?;
        // SAFETY: gen_i2c_adapter makes a function of this type.
        Ok(*entry.i2c.get_or_init(|| unsafe { std::mem::transmute::<*const u8, I2cAdapter>(code) }))
    }
}

fn gen_i2c_adapter(adapter: &AdapterEntry) -> Vec<u8> {
    const CALLEE_SAVED: [Reg; 5] = [Reg::Rbx, Reg::R12, Reg::R13, Reg::R14, Reg::R15];
    // Neither passes an argument to compiled code.
    let (saved_args, entry) = (Reg::Rax, Reg::R11);
    let scratch = Reg::R13;

    let AdapterEntry { signature, places, .. } = adapter;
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

impl Nmethod {
    /// The result of `call`, as the interpreter keeps it on the stack.
    pub(crate) fn result_slot(&self, bits: u64) -> Slot {
        Slot(if matches!(self.result, BasicType::Int | BasicType::Float) { bits as u32 as u64 } else { bits })
    }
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
    /// Count a call that VM code makes. Returns the method's compiled code if it has
    /// some, maybe because of this call.
    pub(crate) fn count_call(&self, method: &MethodInfo) -> Option<&'static Nmethod> {
        let broker = vm!(self, compile_broker).as_ref()?;
        let state = &method.compilation;
        if state.code().is_null() && state.invocations.invoked() { policy::invocation_event(broker, method); }
        // SAFETY: compiled code stays.
        unsafe { state.code().as_ref() }
    }

    /// Call compiled code with arguments from the operand stack, and push the result.
    pub(crate) fn call_compiled(&mut self, nmethod: &Nmethod) {
        let frame = self.frames.last_mut().expect("a caller");
        frame.stack_top -= nmethod.size_of_parameters;
        let args = &raw const self.arena.buf()[frame.stack_top];
        // SAFETY: that is where they are.
        let bits = unsafe { nmethod.call(args, self) };
        if self.has_pending() { return; }
        self.push_result(nmethod, bits);
    }

    /// Push the result of `nmethod` for the youngest interpreted frame.
    pub(crate) fn push_result(&mut self, nmethod: &Nmethod, bits: u64) {
        let value = nmethod.result_slot(bits);
        let frame = self.frames.last_mut().expect("the caller");
        for _ in 0..nmethod.result.size() {
            self.arena.buf_mut()[frame.stack_top] = value;
            frame.stack_top += 1;
        }
    }

    /// The bits of the result. `stack`: the arguments that are there.
    fn call_with_compiled_arguments(&mut self, method: &MethodInfo, registers: &ArgumentRegisters, stack: *const usize) -> Result<u64> {
        // Compiled code compares its stack pointer; here a local variable does.
        if (&raw const method as usize) < self.compiled.stack_limit { return Ok(self.throw("java/lang/StackOverflowError", None)); }
        // MethodHandles::generate_method_handle_dispatch: the target has the same arguments.
        if method.is_invoke_basic() {
            let Some(target) = self.invoke_basic_target(registers.ints[0] as ju4)? else { return Ok(0) };
            // SAFETY: a method stays as long as the VM.
            return self.call_with_compiled_arguments(unsafe { &*target }, registers, stack);
        }
        let adapter: *const AdapterEntry = vm!(self, compile_broker).as_ref().expect("a compiler").adapters().entry(method);
        // SAFETY: it stays.
        let AdapterEntry { signature, places, .. } = unsafe { &*adapter };
        let mut args = signature.params.iter().zip(places).map(|(&param, &place)| {
            let bits = match place {
                ArgLocation::Int(r) => registers.ints[INT_ARGS.iter().position(|&a| a == r).expect("an argument register")],
                ArgLocation::Float(x) => registers.floats[x.0 as usize],
                // SAFETY: the caller has put it there.
                ArgLocation::Stack(word) => unsafe { *stack.add(word) as u64 },
            };
            // The upper half has no meaning for these.
            (param, Slot(if matches!(param, BasicType::Int | BasicType::Float) { bits as u32 as u64 } else { bits }))
        });

        // SAFETY: the holder outlives its method.
        let class = || unsafe { method.holder().as_ref() }.map_or("?", |c| c.get_name());
        let (name, descriptor) = (method.get_name(), method.get_descriptor());
        if method.is_native() {
            let receiver = if method.is_static() { None } else { args.next().map(|a| a.1.as_ref()) };
            // Filled where it stays: a copy right after the writes would have to wait for them.
            let mut native = NativeArgs { receiver, params: SmallVec::new() };
            for (_, value) in args { native.params.push(value); }
            let linked = method.native_link.get_or_link(class(), name, descriptor);
            return Ok(self.run_native(linked, &native, class(), name, descriptor)?.0);
        }
        if method.get_code().is_none() {
            return Ok(self.throw("java/lang/AbstractMethodError", Some(&format!("{}.{name}{descriptor}", class()))));
        }

        let mut slots: SmallVec<[Slot; 16]> = SmallVec::new();
        for (param, value) in args { for _ in 0..param.size() { slots.push(value); } }
        // SAFETY: these are its arguments.
        if let Some(nmethod) = self.count_call(method) { return Ok(unsafe { nmethod.call(slots.as_ptr(), self) }); }

        self.run_interpreted(self.frames.len() + 1, |thread| {
            thread.push_frame_method_ptr(method, &slots)?;
            Ok(true)
        })
    }

    /// Run the interpreted frames that `push` makes, unless that returns false, for a
    /// compiled caller. The first will be the `depth`th. The bits of its result.
    pub(super) fn run_interpreted(&mut self, depth: usize, push: impl FnOnce(&mut Self) -> Result<bool>) -> Result<u64> {
        // The interpreter also leaves the result with the interpreted caller, which
        // here isn't the caller.
        let stack_top = self.frames.last().map(|f| f.stack_top);
        if !push(self)? { return Ok(0); }
        let result = self.run_frames_from(depth);
        if let (Some(f), Some(top)) = (self.frames.last_mut(), stack_top) { f.stack_top = top; }
        Ok(result?.0)
    }
}
