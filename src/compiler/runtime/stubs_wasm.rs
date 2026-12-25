//! What compiled code calls and what calls it, in WebAssembly.
//!
//! WebAssembly has neither addresses of code nor a stack that others can read or change. So
//! compiled methods keep what the VM has to know of their frames on a stack of their own, in
//! memory: references, the objects that they have locked, and before each call the number of the
//! call, which stands for the return address. The stack grows down, and a frame is as on x86-64:
//! the return address is just below the frame of the caller. A method that finds another
//! return address after a call doesn't go on, but leaves its frame through `leave_frame`: for the
//! interpreter if it has been deoptimized, or else with an exception.
//!
//! Each thread has to link the code for itself, in modules: one for the methods that it has wanted to
//! call for some time, because every module takes the browser time and up to 128 KB. Until then the
//! interpreter runs them. Calls find the function in `MachineState::entries`, by the number of the
//! method. Without one there they go to `call_from_compiled_code`. The functions have the parameters (thread, end
//! of the caller's frame, arguments), references as 32-bit addresses, and return the result.

use super::exceptions::enter_vm;
use super::frames::JavaFrameAnchor;
use super::vm_calls::{VmCall, ARGUMENTS};
use super::Environment;
use crate::class_loader::{class_file::ClassFile, methods::MethodInfo};
use crate::compiler::asm::wasm::{link, module_of_methods};
use crate::compiler::ci::signature::{BasicType, Signature};
use crate::compiler::{code::cache::CodeCache, code::nmethod::Nmethod, options::Options, policy, Bailout};
use crate::runtime::arena::{MAX_TLAB_SLOTS, OBJ_HEADER_SLOTS};
use crate::runtime::{jvm::JavaThread, safepoint::WorldLock, types::{Oop, Slot}};
use crate::utils::ju4;
use crate::vm;
use color_eyre::eyre::Result;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

/// The arguments are passed as they are.
pub(crate) struct Adapter;
impl Adapter {
    pub(super) fn new(_signature: &Signature) -> Self { Adapter }
}

/// Of a method that has compiled code, or that such code calls: its number, or 0.
#[derive(Default)]
pub(crate) struct CompiledEntry(AtomicU32);

/// The most methods that get a number.
const MAX_ENTRIES: usize = 1 << 16;
static LAST_ENTRY: AtomicU32 = AtomicU32::new(0);
/// The `entries` of all threads.
static ALL_ENTRIES: Mutex<Vec<Entries>> = Mutex::new(vec![]);

/// By number of the method: the index of its code in the thread's table of functions, or 0.
#[derive(Copy, Clone, PartialEq)]
struct Entries(*mut AtomicU32);
// SAFETY: atomic; they stay as long as they are in ALL_ENTRIES.
unsafe impl Send for Entries {}

impl Entries {
    /// SAFETY: they are still there.
    unsafe fn set(self, number: u32, function: u32) { unsafe { (*self.0.add(number as usize)).store(function, Ordering::Release); } }
}

impl CompiledEntry {
    pub(crate) fn number(&self) -> Result<u32, Bailout> {
        let known = self.0.load(Ordering::Acquire);
        if known != 0 { return Ok(known); }
        let new = LAST_ENTRY.fetch_add(1, Ordering::Relaxed) + 1;
        if new as usize >= MAX_ENTRIES { return Err("too many methods"); }
        Ok(self.0.compare_exchange(0, new, Ordering::AcqRel, Ordering::Acquire).map_or_else(|other| other, |_| new))
    }
    /// Threads link themselves to the code when they call it.
    pub(crate) fn set(&self, _code: &Nmethod) {}
    pub(crate) fn clear(&self) {
        let number = self.0.load(Ordering::Acquire);
        // SAFETY: under the lock they stay.
        if number != 0 { for entries in &*ALL_ENTRIES.lock() { unsafe { entries.set(number, 0); } } }
    }
}

impl Nmethod {
    /// Nothing calls it any more that doesn't yet. It isn't entrant.
    pub(crate) fn invalidate_entry(&self) {
        // SAFETY: a method outlives its code.
        if self.osr_bci.is_none() { unsafe { &*self.method }.compilation.from_compiled_entry.clear(); }
    }
}

/// Bytes of the stack for compiled code. What the browser has for the thread's functions is
/// about 500 KB, and no program can ask how much is left: `frame_size` estimates what each takes.
const STACK_SIZE: usize = 340 << 10;
/// What the functions of the VM take of the browser's stack between two groups of compiled frames.
const VM_FRAMES: usize = 2 << 10;
/// In `MachineState::linked`: with the next module.
const WANTED: u32 = 1;
/// What a module costs for each one that the thread has already, in calls of the interpreter.
const COST_PER_MODULE: usize = 8;
/// Of a loop, since the interpreter told the policy about it for the last time.
const LOOP_COST: usize = 64;
/// Compiled code isn't entered with less.
const MIN_ROOM: usize = 24 << 10;

/// What a JavaThread has for its compiled code besides `CompiledState`: its stack, and the
/// functions that it has linked.
pub(crate) struct MachineState {
    /// Null: there is nothing yet.
    pub(crate) entries: *mut u32,
    /// Compiled code doesn't call anything with its frame below this.
    pub(crate) stack_limit: usize,
    stack: Box<[u64]>,
    /// By number of the nmethod: the index of its function for the interpreter, 0, or `WANTED`.
    linked: Vec<u32>,
    /// What the next module will have, and what it has cost so far that it isn't there.
    wanted: Vec<*const Nmethod>,
    missed: usize,
    modules: usize,
    /// The pthread that these are for.
    owner: libc::pthread_t,
}

impl MachineState {
    pub(super) fn new(_world: &WorldLock) -> Self { MachineState { entries: std::ptr::null_mut(), stack_limit: 0, stack: Box::default(), linked: vec![], wanted: vec![], missed: 0, modules: 0, owner: 0 as _ } }

    /// Functions are linked for the pthread.
    #[inline(always)]
    pub(crate) fn enter_stack(&mut self) {
        // SAFETY: no preconditions.
        let owner = unsafe { libc::pthread_self() };
        if self.owner != owner { self.free_entries(); self.linked.clear(); self.wanted.clear(); self.owner = owner; }
    }

    fn free_entries(&mut self) {
        if self.entries.is_null() { return; }
        let entries = std::mem::replace(&mut self.entries, std::ptr::null_mut()).cast::<AtomicU32>();
        ALL_ENTRIES.lock().retain(|e| e.0 != entries);
        // SAFETY: made by `initialize`; nobody else has them any more.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(entries, MAX_ENTRIES)) });
    }

    #[cold]
    fn initialize(&mut self) {
        self.stack = vec![0; STACK_SIZE / 8].into_boxed_slice();
        self.stack_limit = self.stack.as_ptr() as usize + VM_FRAMES;
        let entries: Box<[AtomicU32]> = (0..MAX_ENTRIES).map(|_| AtomicU32::new(0)).collect();
        self.entries = Box::into_raw(entries).cast();
        ALL_ENTRIES.lock().push(Entries(self.entries.cast()));
    }

    /// Where the frames of a new group end.
    #[inline(always)]
    fn stack_end(&self, anchor: *const JavaFrameAnchor) -> usize {
        // SAFETY: an anchor is in a frame that is still active.
        match unsafe { anchor.as_ref() } {
            Some(anchor) => (anchor.last_sp as usize & !7) - VM_FRAMES,
            None => self.stack.as_ptr_range().end as usize,
        }
    }

    #[inline(always)]
    fn has_room(&self, anchor: *const JavaFrameAnchor) -> bool { self.entries.is_null() || self.stack_end(anchor) >= self.stack_limit + MIN_ROOM }

    /// Whether code for on-stack replacement can start: once it is deoptimized, the interpreter
    /// runs above its caller. A loop that does so many times must leave the program enough of
    /// the stack.
    fn has_room_for_osr(&self, anchor: *const JavaFrameAnchor) -> bool { self.entries.is_null() || self.stack_end(anchor) >= self.stack_limit + STACK_SIZE / 2 }

    /// Whether the interpreter can call it: there is room, and it is linked.
    #[inline(always)]
    pub(super) fn can_enter(&mut self, nmethod: &Nmethod, anchor: *const JavaFrameAnchor) -> bool {
        self.has_room(anchor) && (self.is_linked(nmethod) || self.want(nmethod, 1))
    }
    pub(super) fn can_enter_osr(&mut self, nmethod: &Nmethod, anchor: *const JavaFrameAnchor) -> bool {
        self.has_room_for_osr(anchor) && (self.is_linked(nmethod) || self.want(nmethod, LOOP_COST))
    }
    pub(super) fn missed_in_loop(&mut self, nmethod: &Nmethod) { if !self.is_linked(nmethod) { self.want(nmethod, LOOP_COST); } }
    #[inline(always)]
    fn is_linked(&self, nmethod: &Nmethod) -> bool { matches!(self.linked.get(nmethod.number()), Some(&function) if function > WANTED) }

    /// Link it now, or later with others: as soon as the calls in the meantime have cost as much as the
    /// modules before, so that there are never many. `cost`: in calls of the interpreter.
    #[cold]
    #[inline(never)]
    fn want(&mut self, nmethod: &Nmethod, cost: usize) -> bool {
        let number = nmethod.number();
        if self.linked.len() <= number { self.linked.resize(number + 1, 0); }
        if self.linked[number] != WANTED {
            self.linked[number] = WANTED;
            self.wanted.push(nmethod);
        }
        self.missed += cost;
        if !Options::get().batch && self.missed < COST_PER_MODULE * self.modules { return false; }
        self.link_wanted();
        true
    }
    fn link_wanted(&mut self) {
        // SAFETY: nmethods stay.
        let nmethods: Vec<&Nmethod> = std::mem::take(&mut self.wanted).into_iter().map(|n| unsafe { &*n }).collect();
        // SAFETY: the compiler made them.
        let first = unsafe { link(&module_of_methods(&nmethods.iter().map(|n| &n.functions).collect::<Vec<_>>())) };
        self.missed = 0;
        self.modules += 1;
        for (i, nmethod) in nmethods.into_iter().enumerate() {
            self.linked[nmethod.number()] = first + 2 * i as u32 + 1;
            if self.entries.is_null() { self.initialize(); }
            self.set_entry(nmethod);
        }
    }
    /// Compiled code of this thread calls it directly from now on, if it is linked.
    fn set_entry(&mut self, nmethod: &Nmethod) {
        let Some(&function) = self.linked.get(nmethod.number()).filter(|&&f| f > WANTED && nmethod.osr_bci.is_none()) else { return };
        // SAFETY: a method outlives its code.
        let number = unsafe { &*nmethod.method }.compilation.number().expect("the method was compiled");
        // SAFETY: its own.
        if unsafe { *self.entries.add(number as usize) } == function - 1 { return; }
        let _all = ALL_ENTRIES.lock();
        // SAFETY: as above. Whoever makes the code not entrant clears them afterwards.
        if nmethod.is_entrant() { unsafe { Entries(self.entries.cast()).set(number, function - 1); } }
    }
}

impl Drop for MachineState {
    fn drop(&mut self) { self.free_entries(); }
}

impl Nmethod {
    /// Call it from Rust code: the bits of its result. An exception is pending
    /// afterwards.
    ///
    /// # Safety
    /// `args` are the arguments as on the interpreter's stack; for code that replaces an
    /// interpreted frame, the address of the OSR buffer.
    pub(crate) unsafe fn call(&self, args: *const Slot, thread: *mut JavaThread) -> u64 {
        // SAFETY: see above.
        unsafe {
            let state = &mut (*thread).compiled;
            if state.machine.entries.is_null() { state.machine.initialize(); }
            let function = state.machine.linked[self.number()] as usize;
            debug_assert!(function > WANTED as usize, "code that isn't linked");
            let end = state.machine.stack_end(state.frame_anchor) as *mut usize;
            // The caller isn't a compiled method.
            *end.sub(1) = 0;
            let function = std::mem::transmute::<usize, unsafe extern "C" fn(*mut JavaThread, *mut usize, *const Slot) -> u64>(function);
            let result = function(thread, end.sub(2), args);
            if let Some(panic) = (*thread).compiled.unwinding.take() { std::panic::resume_unwind(panic); }
            result
        }
    }
}

/// Of a method that isn't compiled, or isn't linked yet in this thread, or that there is no room for on
/// the stack. `args`: as on the interpreter's stack. `last_sp`: the caller's frame.
pub(crate) unsafe extern "C" fn call_from_compiled_code(thread: *mut JavaThread, last_sp: *mut usize, method: *const MethodInfo, args: *const Slot) -> u64 {
    // SAFETY: called by compiled code. A method stays as long as the VM.
    unsafe {
        enter_vm(thread, last_sp, |thread| {
            let result = thread.call_with_compiled_arguments(&*method, args).unwrap_or_else(|e| {
                thread.set_pending_report(&e);
                0
            });
            thread.deoptimize_a_lot();
            result
        })
    }
}

impl JavaThread {
    fn call_with_compiled_arguments(&mut self, method: &MethodInfo, args: *const Slot) -> Result<u64> {
        // MethodHandles::generate_method_handle_dispatch: the target has the same arguments.
        if method.is_invoke_basic() {
            // SAFETY: the first argument is a MethodHandle.
            let Some(target) = self.invoke_basic_target(unsafe { *args }.0 as ju4)? else { return Ok(0) };
            // SAFETY: a method stays as long as the VM.
            return self.call_with_compiled_arguments(unsafe { &*target }, args);
        }
        // Retiring the code before clears the entry too, maybe after this thread has linked the new one.
        // SAFETY: nmethods stay.
        if let Some(nmethod) = unsafe { method.compilation.code().as_ref() } { self.compiled.machine.set_entry(nmethod); }
        // SAFETY: an entry stays.
        let signature = unsafe { &*(&raw const vm!(self, compile_broker).as_ref().expect("a compiler").adapters().entry(method).signature) };
        let mut slot = 0;
        self.call_method(method, signature.params.iter().map(|&param| {
            // SAFETY: the caller has put it there.
            let value = unsafe { *args.add(slot) };
            slot += param.size();
            (param, value)
        }))
    }
}

/// `last_sp`: the caller's frame.
pub(crate) unsafe extern "C" fn call_vm(thread: *mut JavaThread, last_sp: *mut usize, call: u32, x: u64, y: u64) -> u64 {
    // SAFETY: called by compiled code.
    unsafe { call_vm_with(thread, last_sp, call, [x, y].as_ptr()) }
}

/// The same with the arguments in memory: NewMultiArray has more.
pub(crate) unsafe extern "C" fn call_vm_with(thread: *mut JavaThread, last_sp: *mut usize, call: u32, arguments: *const u64) -> u64 {
    let call = VmCall::ALL[call as usize];
    // SAFETY: called by compiled code.
    unsafe {
        enter_vm(thread, last_sp, |thread| {
            let result = call.run(thread, arguments);
            if !call.is_leaf() || thread.has_pending() { thread.deoptimize_a_lot(); }
            result
        })
    }
}

/// A call to the VM after which the method can't go on. The bits of the method's result.
pub(crate) unsafe extern "C" fn call_vm_and_leave(thread: *mut JavaThread, last_sp: *mut usize, call: u32, x: u64, y: u64) -> u64 {
    // SAFETY: called by compiled code.
    unsafe {
        call_vm(thread, last_sp, call, x, y);
        leave_frame(thread, last_sp)
    }
}

/// For an interface call to an object of a class that doesn't implement it.
pub(crate) unsafe extern "C" fn throw_incompatible_class_change(thread: *mut JavaThread, last_sp: *mut usize, receiver: *const Oop, interface: *const ClassFile) -> u64 {
    // SAFETY: called by compiled code. The receiver is alive, and classes stay.
    unsafe {
        let (class, interface) = ((*receiver).klass.get().expect("the class of an object"), &*interface);
        enter_vm(thread, last_sp, |thread| {
            thread.throw_not_implemented(class.get_name(), interface.get_name());
            thread.deoptimize_a_lot();
            0
        });
        leave_frame(thread, last_sp)
    }
}

/// Where a compiled method leaves its frame as the return address of its call isn't the one that it
/// had: what the code at that address does on x86-64 (`Assembler::frame_exits`). The bits of
/// the method's result.
pub(crate) unsafe extern "C" fn leave_frame(thread: *mut JavaThread, last_sp: *mut usize) -> u64 {
    // SAFETY: called by compiled code, whose frame this is.
    unsafe {
        let pc = *last_sp.sub(1);
        // SAFETY: compiled code stays.
        let nmethod: &'static Nmethod = &*std::ptr::from_ref(vm!(*thread, compile_broker).as_ref().expect("a compiler").find_nmethod(pc).expect("called by compiled code"));
        let is_deoptimized = pc == nmethod.deoptimization_entry();
        if is_deoptimized { (*thread).fetch_unroll_info(last_sp as *const u64); } else { debug_assert_eq!(pc, nmethod.unwind_entry()); }
        enter_vm(thread, last_sp.byte_add(nmethod.frame_size).add(1), |thread| {
            let result = if is_deoptimized { thread.run_unpacked_frame() } else { Ok(0) };
            let result = result.unwrap_or_else(|e| {
                thread.set_pending_report(&e);
                0
            });
            thread.deoptimize_a_lot();
            result
        })
    }
}

/// Bytes from a frame to the result of the call that returned to it, once it is deoptimized.
pub(crate) const RESULT_OFFSET: i32 = -16;
pub(super) fn result_offset(_result: BasicType, _in_vm_result: bool) -> i32 { RESULT_OFFSET }

/// C1_MacroAssembler::allocate_array. 0: the TLAB has no room.
pub(crate) unsafe extern "C" fn allocate_array(thread: *mut JavaThread, klass: *const ClassFile, length: i32) -> u32 {
    // SAFETY: called by compiled code. Classes stay.
    unsafe {
        let (elem, tlab) = ((*klass).array_elem, &mut (*thread).tlab);
        // Negative ones are above it as well.
        if length as u32 as usize > (MAX_TLAB_SLOTS - OBJ_HEADER_SLOTS) * size_of::<Slot>() >> elem.log2_size() { return 0; }
        let slots = (elem.base_offset() + ((length as usize) << elem.log2_size())).div_ceil(size_of::<Slot>());
        let array = tlab.top;
        if slots > tlab.end.offset_from(array) as usize { return 0; }
        tlab.top = array.add(slots);
        // Behind the first word of the header.
        std::ptr::write_bytes(array.add(1), 0, slots - 1);
        *array = Slot(klass as usize as u64);
        (*(array as *mut Oop)).len = length as u32;
        array as usize as u32
    }
}

/// CompilationPolicy::event for a call of `method`, which is inlined in the compiled method with the address
/// `code` or is that itself. It neither waits nor collects.
pub(crate) unsafe extern "C" fn invocation_event(thread: *mut JavaThread, method: *const MethodInfo, code: usize) {
    // SAFETY: called by compiled code. Methods stay.
    let (thread, method) = unsafe { (&*thread, &*method) };
    let broker = vm!(thread, compile_broker).as_ref().expect("a compiler");
    policy::compiled_code_event(broker, broker.find_nmethod(code).expect("compiled code"), method, None);
}

/// ObjectSynchronizer::enter_fast_impl for an object that isn't locked. 0: the VM has to do it.
pub(crate) unsafe extern "C" fn lock_object(thread: *mut JavaThread, obj: ju4) -> i32 {
    // SAFETY: called by compiled code, with a live object.
    let lock_stack = unsafe { &mut (*thread).lock_stack };
    let word = Oop::mark_word(obj);
    let mark = word.load(Ordering::Relaxed);
    let locks = !lock_stack.is_full() && mark & Oop::LOCK_MASK == Oop::UNLOCKED
        && word.compare_exchange(mark, mark | Oop::FAST_LOCKED, Ordering::Acquire, Ordering::Relaxed).is_ok();
    if locks { lock_stack.push(obj); }
    locks as i32
}
/// The same for one that is locked last and once.
pub(crate) unsafe extern "C" fn unlock_object(thread: *mut JavaThread, obj: ju4) -> i32 {
    // SAFETY: as above.
    let lock_stack = unsafe { &mut (*thread).lock_stack };
    let word = Oop::mark_word(obj);
    let mark = word.load(Ordering::Relaxed);
    let unlocks = lock_stack.top_is(obj) && !lock_stack.top_two_are(obj) && mark & Oop::LOCK_MASK == Oop::FAST_LOCKED
        && word.compare_exchange(mark, mark & !Oop::LOCK_MASK, Ordering::Release, Ordering::Relaxed).is_ok();
    if unlocks { lock_stack.pop(); }
    unlocks as i32
}

/// SharedRuntime::drem and frem
pub(crate) extern "C" fn drem(x: f64, y: f64) -> f64 { x % y }
pub(crate) extern "C" fn frem(x: f32, y: f32) -> f32 { x % y }

/// The upper half of the product.
pub(crate) extern "C" fn multiply_high(x: i64, y: i64) -> i64 { ((x as i128 * y as i128) >> 64) as i64 }

/// Where the caller puts an argument: the nth of the function.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ArgLocation(pub(crate) usize);
impl ArgLocation { pub(crate) fn is_on_stack(self) -> bool { false } }
pub(crate) fn java_calling_convention(params: &[BasicType]) -> (Vec<ArgLocation>, usize) { ((0..params.len()).map(ArgLocation).collect(), 0) }

/// Words below a frame for the arguments of a call to the VM besides `lengths` lengths.
pub(crate) fn argument_words(lengths: usize) -> usize { ARGUMENTS + lengths }

pub(crate) struct Stubs;
impl Stubs {
    pub(super) fn new(_cache: &CodeCache) -> Result<Self, Bailout> { Ok(Stubs) }
}

impl Environment {
    /// The address of the word that polls read.
    pub(crate) fn poll_word(&self) -> usize { self.vm.poll_word() }
}
