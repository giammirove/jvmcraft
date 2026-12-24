//! Calls from compiled code to the VM (HotSpot's c1_Runtime1 and
//! SharedRuntime::generate_handler_blob).
//!
//! A call goes through a stub that saves all registers, so that compiled code can
//! make it with anything in them. The arguments are in the first words of the frame;
//! the result comes back in `RESULT`. An exception goes on as `exceptions` says.

use super::adapters::THREAD;
use super::exceptions;
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use crate::compiler::asm::x86_64::{Alu, Assembler, Mem, Reg, Xmm};
use crate::runtime::cardtable::mark_range;
use crate::runtime::compressed_oops::NarrowOop;
use crate::runtime::jvm::JavaThread;
use crate::runtime::types::{ElemType, KlassPtr, Oop};
use crate::vm;

/// Words at the bottom of a frame for the arguments. NewMultiArray has more.
pub(crate) const ARGUMENTS: usize = 2;
/// A stub changes this register only.
pub(crate) const RESULT: Reg = Reg::R10;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum VmCall {
    Safepoint,
    /// (klass) -> object
    NewInstance,
    /// (array klass, length) -> array
    NewArray,
    /// (array klass, number of lengths, lengths) -> array
    NewMultiArray,
    /// (klass, object that isn't null), or throw
    CheckCast,
    /// (klass, object that isn't null), or go on in the interpreter
    CheckReceiver,
    /// (klass, object that isn't null) -> 0 or 1
    InstanceOf,
    /// (array, value that isn't null), or throw
    StoreCheck,
    ThrowNullPointer,
    /// (index, array)
    ThrowRangeCheck,
    ThrowDivisionByZero,
    /// (exception)
    Throw,
    /// (object that isn't null)
    MonitorEnter,
    /// (object that isn't null), or throw
    MonitorExit,
    /// (object that isn't null) -> its java.lang.Class
    Mirror,
    /// (object whose class has a finalizer)
    RegisterFinalizer,
    /// (`TrapReason`): go on in the interpreter.
    UncommonTrap,
    /// The same, as a check failed that was moved.
    PredicateFailed,
    /// (method, bci of the loop + 1, or 0 for a call): tell the policy.
    CounterOverflow,
    /// (class, index of an invokedynamic) -> its CallSiteLink, linked, or throw
    LinkCallSite,
    /// In a deoptimization handler: read the frame.
    FetchUnrollInfo,
}

/// Why compiled code goes back to the interpreter (Deoptimization::DeoptReason).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum TrapReason {
    /// Something the interpreter has to resolve or initialize first.
    Unresolved,
    /// Something isn't null where only null was seen.
    NullAssert,
    NullCheck,
    /// Null, where a type check has never seen it.
    NullSeen,
    RangeCheck,
    DivisionByZero,
    ClassCheck,
    /// An array is of a class below the one that is declared.
    ArrayCheck,
    /// Another class than the two that were seen.
    Bimorphic,
    /// A branch goes where it never went.
    UnstableIf,
    /// A check of a loop that is done before it.
    Predicate,
    /// The number that a loop counts could overflow.
    LoopLimit,
}

impl TrapReason {
    pub(crate) const ALL: [TrapReason; 12] = {
        use TrapReason::*;
        [Unresolved, NullAssert, NullCheck, NullSeen, RangeCheck, DivisionByZero, ClassCheck, ArrayCheck, Bimorphic, UnstableIf, Predicate, LoopLimit]
    };
    /// Whether the code is wrong from the first time on (Action_reinterpret), and not only if
    /// it happens often (Action_maybe_recompile).
    pub(crate) fn invalidates(self) -> bool { matches!(self, TrapReason::Unresolved | TrapReason::NullAssert | TrapReason::NullSeen | TrapReason::UnstableIf) }
}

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

pub(crate) fn gen_stub(call: VmCall) -> Vec<u8> {
    let mut a = Assembler::default();
    for r in SAVED { a.push(r); }
    a.alu_imm(true, Alu::Sub, Reg::Rsp, XMM_BYTES);
    for x in 0..16 { a.store_fp(true, Mem::new(Reg::Rsp, 8 * x as i32), Xmm(x)); }
    a.mov(true, Reg::Rdi, THREAD);
    a.lea(Reg::Rsi, Mem::new(Reg::Rsp, BELOW_SP));
    a.mov_imm(Reg::Rdx, call as usize as i64);
    a.mov_imm(Reg::Rax, enter_vm as usize as i64);
    a.call(Reg::Rax);
    a.store(true, Mem::new(Reg::Rsp, BELOW_SP + saved_register_offset(RESULT)), Reg::Rax);
    for x in 0..16 { a.load_fp(true, Xmm(x), Mem::new(Reg::Rsp, 8 * x as i32)); }
    a.alu_imm(true, Alu::Add, Reg::Rsp, XMM_BYTES);
    for r in SAVED.into_iter().rev() { a.pop(r); }
    a.ret();
    a.finish()
}

/// `last_sp`: the stack pointer of the compiled frame. The return address is below.
unsafe extern "C" fn enter_vm(thread: *mut JavaThread, last_sp: *mut usize, call: VmCall) -> u64 {
    // SAFETY: called by a stub, on the thread itself, with its frame.
    unsafe {
        if call == VmCall::FetchUnrollInfo {
            (*thread).fetch_unroll_info(last_sp as *const u64);
            return 0;
        }
        exceptions::enter_vm(thread, last_sp, |thread| {
            let result = call.run(thread, last_sp as *const u64);
            if !call.is_leaf() || thread.has_pending() { thread.deoptimize_a_lot(); }
            result
        })
    }
}

impl VmCall {
    pub(crate) const ALL: [VmCall; 21] = {
        use VmCall::*;
        [Safepoint, NewInstance, NewArray, NewMultiArray, CheckCast, CheckReceiver, InstanceOf, StoreCheck, ThrowNullPointer, ThrowRangeCheck,
            ThrowDivisionByZero, Throw, MonitorEnter, MonitorExit, Mirror, RegisterFinalizer, UncommonTrap, PredicateFailed, CounterOverflow, LinkCallSite, FetchUnrollInfo]
    };

    /// JRT_LEAF: unless it throws, no collection happens and the caller isn't deoptimized.
    fn is_leaf(self) -> bool { matches!(self, VmCall::CheckCast | VmCall::CheckReceiver | VmCall::InstanceOf | VmCall::StoreCheck | VmCall::MonitorExit) }

    /// The arguments are as the variants say. Those with references among the
    /// arguments don't collect before they are done with them.
    fn run(self, thread: &mut JavaThread, arguments: *const u64) -> u64 {
        // SAFETY: a frame has at least these.
        let [x, y] = unsafe { *(arguments as *const [u64; ARGUMENTS]) };
        // SAFETY: compiled code passes the address of a class, which stays.
        let klass = || unsafe { &*(x as *const ClassFile) };
        match self {
            VmCall::Safepoint => {
                thread.safepoint_in_compiled_code();
                thread.take_async_exception();
                0
            }
            VmCall::NewInstance => {
                let slots = klass().size_if_known().expect("a class that can have instances");
                thread.safepoint_in_compiled_code();
                if !thread.ensure_heap_capacity_in_call(JavaThread::bytes_of_slots(slots)) { return 0; }
                thread.alloc_obj_fast(KlassPtr::from_ref(klass()), slots)
            }
            VmCall::NewArray => {
                if !thread.check_array_allocation_length(y as i32) { return 0; }
                let length = y as i32 as usize;
                thread.safepoint_in_compiled_code();
                if !thread.ensure_heap_capacity_in_call(JavaThread::bytes_of_slots(klass().array_elem.array_slots(length))) { return 0; }
                let array = thread.tlab_alloc_array(KlassPtr::from_ref(klass()), length);
                // on_slowpath_allocation_exit: compiled code marks no cards for the first stores,
                // and a very large array is in the old generation.
                if klass().array_elem == ElemType::Ref { mark_range(Oop::elements(array, ElemType::Ref) as *const NarrowOop, length); }
                array
            }
            VmCall::NewMultiArray => {
                // SAFETY: the compiler puts them there.
                let lengths = unsafe { std::slice::from_raw_parts(arguments.add(ARGUMENTS), y as usize) };
                let lengths: Vec<i32> = lengths.iter().map(|&l| l as i32).collect();
                thread.safepoint_in_compiled_code();
                match thread.new_multi_array(klass().get_name(), &lengths) {
                    Ok(array) => array,
                    Err(e) => { thread.set_pending_report(&e); 0 }
                }
            }
            VmCall::CheckCast => { thread.check_cast(klass(), y); 0 }
            VmCall::CheckReceiver => {
                let sub = vm!(thread, heap).obj_klass(y);
                if !matches!(thread.klass_is_subtype_of(sub, klass()), Ok(true)) { thread.uncommon_trap(None); }
                0
            }
            VmCall::InstanceOf => {
                let sub = vm!(thread, heap).obj_klass(y);
                match thread.klass_is_subtype_of(sub, klass()) {
                    Ok(is) => is as u64,
                    Err(e) => { thread.set_pending_report(&e); 0 }
                }
            }
            VmCall::StoreCheck => {
                match thread.aastore_type_ok(x, y) {
                    Ok(true) => {}
                    Ok(false) => {
                        let name = vm!(thread, heap).classname_of(y).replace('/', ".");
                        thread.throw("java/lang/ArrayStoreException", Some(&name));
                    }
                    Err(e) => thread.set_pending_report(&e),
                }
                0
            }
            VmCall::ThrowNullPointer => thread.throw("java/lang/NullPointerException", None),
            VmCall::ThrowRangeCheck => {
                // SAFETY: a live array.
                let length = unsafe { (*(y as *const Oop)).len };
                let message = format!("Index {} out of bounds for length {length}", x as i32);
                thread.throw("java/lang/ArrayIndexOutOfBoundsException", Some(&message))
            }
            VmCall::ThrowDivisionByZero => thread.throw("java/lang/ArithmeticException", Some("/ by zero")),
            VmCall::Throw if x == 0 => thread.throw("java/lang/NullPointerException", None),
            VmCall::Throw => { thread.pending_exception = Some(x); 0 }
            VmCall::MonitorEnter => {
                if let Some(monitor) = thread.monitor_try_enter(x) { thread.monitor_enter_blocked(&monitor); }
                0
            }
            VmCall::MonitorExit if thread.monitor_exit(x) => 0,
            VmCall::Mirror => {
                let klass = vm!(thread, heap).oop(x).klass;
                match thread.mirror_of(klass.get().expect("the class of an object")) {
                    Ok(mirror) => mirror,
                    Err(e) => { thread.set_pending_report(&e); 0 }
                }
            }
            VmCall::RegisterFinalizer => {
                if let Err(e) = thread.register_finalizer(x) { thread.set_pending_report(&e); }
                0
            }
            VmCall::UncommonTrap => { thread.uncommon_trap(Some(TrapReason::ALL[x as usize])); 0 }
            VmCall::PredicateFailed => { thread.uncommon_trap(None); 0 }
            VmCall::CounterOverflow => {
                // SAFETY: compiled code passes the address of a method, which stays.
                thread.counter_overflow(unsafe { &*(x as *const MethodInfo) }, (y as usize).checked_sub(1));
                0
            }
            VmCall::LinkCallSite => match thread.call_site_link(klass(), y as usize) {
                Ok(link) => std::ptr::from_ref(link) as u64,
                Err(e) => { thread.set_pending_report(&e); 0 }
            },
            VmCall::FetchUnrollInfo => unreachable!("no VM call: the frame is on its way out"),
            VmCall::MonitorExit => thread.throw("java/lang/IllegalMonitorStateException", None),
        }
    }
}
