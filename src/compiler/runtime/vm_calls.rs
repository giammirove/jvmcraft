//! Calls from compiled code to the VM (HotSpot's c1_Runtime1 and
//! SharedRuntime::generate_handler_blob).
//!
//! How compiled code makes them is in `stubs`. An exception goes on as `exceptions` says.

use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use crate::runtime::cardtable::mark_range;
use crate::runtime::compressed_oops::NarrowOop;
use crate::runtime::jvm::JavaThread;
use crate::runtime::types::{ElemType, KlassPtr, Oop};
use crate::runtime::jvm::vm;

/// Words at the bottom of a frame for the arguments. NewMultiArray has more.
pub(crate) const ARGUMENTS: usize = 2;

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
    /// The receiver doesn't implement the interface that the call is for: the interpreter throws.
    ReceiverConstraint,
}

impl TrapReason {
    pub(crate) const ALL: [TrapReason; 13] = {
        use TrapReason::*;
        [Unresolved, NullAssert, NullCheck, NullSeen, RangeCheck, DivisionByZero, ClassCheck, ArrayCheck, Bimorphic, UnstableIf, Predicate, LoopLimit, ReceiverConstraint]
    };
    /// Whether the code stays right, however often it happens (Action_none).
    pub(crate) fn is_harmless(self) -> bool { self == TrapReason::ReceiverConstraint }
    /// Whether the code is wrong from the first time on (Action_reinterpret), and not only if
    /// it happens often (Action_maybe_recompile).
    pub(crate) fn invalidates(self) -> bool { matches!(self, TrapReason::Unresolved | TrapReason::NullAssert | TrapReason::NullSeen | TrapReason::UnstableIf) }
}

impl VmCall {
    pub(crate) const ALL: [VmCall; 21] = {
        use VmCall::*;
        [Safepoint, NewInstance, NewArray, NewMultiArray, CheckCast, CheckReceiver, InstanceOf, StoreCheck, ThrowNullPointer, ThrowRangeCheck,
            ThrowDivisionByZero, Throw, MonitorEnter, MonitorExit, Mirror, RegisterFinalizer, UncommonTrap, PredicateFailed, CounterOverflow, LinkCallSite, FetchUnrollInfo]
    };

    /// JRT_LEAF: unless it throws, no collection happens and the caller isn't deoptimized.
    pub(super) fn is_leaf(self) -> bool { matches!(self, VmCall::CheckCast | VmCall::CheckReceiver | VmCall::InstanceOf | VmCall::StoreCheck | VmCall::MonitorExit) }

    /// The arguments are as the variants say. Those with references among the
    /// arguments don't collect before they are done with them.
    pub(super) fn run(self, thread: &mut JavaThread, arguments: *const u64) -> u64 {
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
                if !matches!(thread.klass_is_subtype_of(sub, klass()), Ok(true)) { thread.uncommon_trap(Some(TrapReason::ReceiverConstraint)); }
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
                if let Some(monitor) = thread.monitor_try_enter(x) { thread.monitor_enter_blocked(&monitor, x); }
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
