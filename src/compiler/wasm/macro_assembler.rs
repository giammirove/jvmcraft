//! What the generators of both compilers have in common, as methods of a trait: each knows itself where
//! its values are, and what the interpreter needs of them.

use crate::class_loader::class_file::{CachedMethodCode, CallSiteLink, ClassFile, ResolvedCallSite, PRIMARY_SUPER_LIMIT};
use crate::class_loader::methods::MethodInfo;
use crate::compiler::asm::wasm::{self, Access, Atomic, Callee, Function, Functions, Local, Op, Shared, Simd, Truncate, ValType};
use crate::compiler::ci::call_site::{CallTarget, Linker};
use crate::compiler::ci::signature::{BasicType, Signature};
use crate::compiler::code::cache::{reserve_code, MAX_CALLS};
use crate::compiler::code::nmethod::DebugInfo;
use crate::compiler::runtime::dispatch::{InterfaceMethods, Selector, ITABLE_OFFSET, VTABLE_OFFSET};
use crate::compiler::runtime::frames::CompiledState;
use crate::compiler::runtime::stubs::{self, argument_words, MachineState, RESULT_OFFSET};
use crate::compiler::runtime::vm_calls::VmCall;
use crate::compiler::runtime::Environment;
use crate::compiler::{Bailout, FROM_COMPILED_ENTRY_OFFSET};
use crate::runtime::arena::{Tlab, INSTANCE_HEADER_SLOTS, MAX_TLAB_SLOTS, OBJ_HEADER_SLOTS};
use crate::runtime::cardtable::{byte_map_base, CARD_SHIFT, DIRTY};
use crate::runtime::{compressed_oops, jvm::JavaThread, sync::LockStack};
use crate::runtime::types::{ElemType, FieldRef, Oop, Slot};
use crate::utils::ju4;
use std::mem::{offset_of, size_of};

// The parameters of each function; then the arguments.
pub(crate) const THREAD: Local = 0;
/// Where the caller's frame starts, without its return address.
pub(crate) const CALLER: Local = 1;
pub(crate) const FIRST_ARGUMENT: Local = 2;

pub(crate) const KLASS: u32 = offset_of!(Oop, klass) as u32;
pub(crate) const ARRAY_LENGTH: u32 = offset_of!(Oop, len) as u32;
const SUPER_DEPTH: u32 = offset_of!(ClassFile, super_depth) as u32;
const PRIMARY_SUPERS: u32 = offset_of!(ClassFile, primary_supers) as u32;
const SECONDARY_SUPER_CACHE: u32 = offset_of!(ClassFile, secondary_super_cache) as u32;
const TLAB_TOP: u32 = (offset_of!(JavaThread, tlab) + offset_of!(Tlab, top)) as u32;
const TLAB_END: u32 = (offset_of!(JavaThread, tlab) + offset_of!(Tlab, end)) as u32;
pub(crate) const THREAD_OBJECT: u32 = offset_of!(JavaThread, thread_obj) as u32;
const MACHINE_STATE: usize = offset_of!(JavaThread, compiled) + offset_of!(CompiledState, machine);
const ENTRIES: u32 = (MACHINE_STATE + offset_of!(MachineState, entries)) as u32;
const STACK_LIMIT: u32 = (MACHINE_STATE + offset_of!(MachineState, stack_limit)) as u32;
const INSTANCE_HEADER_BYTES: u32 = (INSTANCE_HEADER_SLOTS * size_of::<Slot>()) as u32;
/// Clear up to this many bytes one word at a time.
const UNROLLED_CLEAR: u32 = 96;

/// Clear an array of up to this many bytes in a loop.
const LOOPED_CLEAR: i32 = 256;

/// The local `frame` is this many bytes below the frame, where the return address of its calls is in
/// the second half.
pub(crate) const RETURN_ADDRESS_WORD: u32 = 8;
pub(crate) const RETURN_ADDRESS: u32 = 4;
/// What the browser needs for a function, and for each local variable of it.
const FUNCTION_BYTES: usize = 64;
const LOCAL_BYTES: usize = 8;
pub(crate) const MAX_FRAME: usize = 12 << 10;
/// Methods with more take too much of the compiler thread's stack.
pub(crate) const MAX_BLOCKS: usize = 1500;

// Addresses in a method's code that aren't those of calls.
pub(crate) const UNWIND: usize = 0;
pub(crate) const DEOPTIMIZATION: usize = 1;
pub(crate) const FIRST_CALL: usize = 2;

/// Of a call that was added.
pub(crate) struct CallPlace<V> {
    pub(crate) return_address: usize,
    /// The other values of the state, and the slot for each once the interpreter goes on.
    pub(crate) values: Vec<(V, usize)>,
    /// The references of the state and those that are alive behind the call.
    pub(crate) references: Vec<V>,
}

/// An argument for the VM.
#[derive(Copy, Clone)]
pub(crate) enum Argument<V> { Value(V), Number(usize) }

/// The code of a method in the making.
pub(crate) struct Code<'a> {
    pub(crate) env: &'a Environment,
    pub(crate) f: Function,
    pub(crate) signature: Signature,
    /// The address of the code.
    pub(crate) begin: usize,
    pub(crate) frame: Local,
    pub(crate) entries: Local,
    pub(crate) temps: [Local; 3],
    pub(crate) long_temp: Local,
    /// Of the frame, so many as are in use so far.
    pub(crate) slots: usize,
    pub(crate) debug_info: Vec<DebugInfo>,
    pub(crate) calls_methods: bool,
    shared: Vec<(Shared, Function)>,
    pub(crate) failure: Option<Bailout>,
}

/// What `CompiledCode` needs.
pub(crate) struct Finished { pub(crate) code: Functions, pub(crate) begin: usize, pub(crate) debug_info: Vec<DebugInfo>, pub(crate) frame_size: usize }

pub(crate) fn val_type(ty: BasicType) -> Option<ValType> {
    match ty {
        BasicType::Int | BasicType::Object => Some(ValType::I32),
        BasicType::Long => Some(ValType::I64),
        BasicType::Float => Some(ValType::F32),
        BasicType::Double => Some(ValType::F64),
        BasicType::Void => None,
    }
}

/// The parameters of a compiled method.
fn parameters(signature: &Signature) -> Vec<ValType> { [ValType::I32; 2].into_iter().chain(signature.params.iter().filter_map(|&p| val_type(p))).collect() }

/// From the bits of a slot to a value.
pub(crate) fn from_bits(f: &mut Function, ty: BasicType) {
    f.ops(match ty {
        BasicType::Int | BasicType::Object => &[Op::I32WrapI64],
        BasicType::Long => &[],
        BasicType::Float => &[Op::I32WrapI64, Op::F32ReinterpretI32],
        BasicType::Double => &[Op::F64ReinterpretI64],
        BasicType::Void => &[Op::Drop],
    });
}

pub(crate) fn to_bits(f: &mut Function, ty: BasicType) {
    match ty {
        BasicType::Int | BasicType::Object => f.op(Op::I64ExtendI32U),
        BasicType::Long => {}
        BasicType::Float => f.ops(&[Op::I32ReinterpretF32, Op::I64ExtendI32U]),
        BasicType::Double => f.op(Op::I64ReinterpretF64),
        BasicType::Void => f.i64(0),
    }
}

fn get_frame_address(f: &mut Function, frame: Local) {
    f.get(frame);
    f.i32(RETURN_ADDRESS_WORD as i32);
    f.op(Op::I32Add);
}
pub(crate) fn call_rust(f: &mut Function, function: usize, params: &[ValType], result: Option<ValType>) {
    f.address(function);
    f.call_indirect(wasm::function_type(params, result));
}

pub(crate) fn slot_offset(slot: usize) -> u32 { RETURN_ADDRESS_WORD + 8 * slot as u32 }

impl<'a> Code<'a> {
    pub(crate) fn new(signature: Signature, env: &'a Environment) -> Result<Self, Bailout> {
        let mut f = Function::new(&parameters(&signature), val_type(signature.result));
        let [frame, entries, temp0, temp1, temp2] = std::array::from_fn(|_| f.new_local(ValType::I32));
        let long_temp = f.new_local(ValType::I64);
        Ok(Code { env, f, signature, begin: reserve_code()?, frame, entries, temps: [temp0, temp1, temp2], long_temp, slots: 0, debug_info: vec![],
            calls_methods: false, shared: vec![], failure: None })
    }

    /// The functions. `is_osr`: the caller has made sure that there is room.
    pub(crate) fn finish(mut self, method: &MethodInfo, is_osr: bool) -> Result<Finished, Bailout> {
        self.f.op(Op::Unreachable);
        let frame_size = self.prologue((!is_osr).then_some(method));
        if let Some(reason) = self.failure { return Err(reason); }
        if frame_size > MAX_FRAME { return Err("a frame that is too large"); }
        if self.debug_info.len() > MAX_CALLS - FIRST_CALL { return Err("too many calls"); }
        let entry = self.entry_for_interpreter();
        // SAFETY: the holder outlives its method.
        let name = format!("{}.{}", unsafe { &*method.holder() }.get_name(), method.get_name());
        Ok(Finished { code: Functions { name, body: self.f, entry, shared: self.shared }, begin: self.begin, debug_info: self.debug_info, frame_size })
    }

    /// The frame, once it is known what is in it. `method`: None for on-stack replacement. Bytes from the frame to the return address.
    fn prologue(&mut self, method: Option<&MethodInfo>) -> usize {
        let estimate = (FUNCTION_BYTES + LOCAL_BYTES * self.f.local_count()).div_ceil(8);
        let slots = self.slots.max(estimate);
        let caller = method.filter(|_| self.calls_methods).map(|method| (method, self.caller(&self.signature.clone())));
        let (frame, entries) = (self.frame, self.entries);
        self.f.prepend(|f| {
            if !self.debug_info.is_empty() {
                f.get(CALLER);
                f.i32(8 * slots as i32 + RETURN_ADDRESS_WORD as i32);
                f.op(Op::I32Sub);
                f.set(frame);
            }
            if let Some((method, caller)) = caller {
                f.get(frame);
                f.get(THREAD);
                f.access(Access::I32Load, STACK_LIMIT);
                f.op(Op::I32LtU);
                f.if_rarely();
                for i in 0..FIRST_ARGUMENT + self.signature.params.len() as u32 { f.get(i); }
                f.address(std::ptr::from_ref(method) as usize);
                f.call(caller);
                f.ops(&[Op::Return, Op::End]);
            }
            if self.calls_methods {
                f.get(THREAD);
                f.access(Access::I32Load, ENTRIES);
                f.set(entries);
            }
        });
        8 * slots + RETURN_ADDRESS as usize
    }

    /// The function that Rust code calls, with the arguments in memory: (thread, caller, arguments) -> bits.
    fn entry_for_interpreter(&self) -> Function {
        let mut f = Function::new(&[ValType::I32; 3], Some(ValType::I64));
        f.get(THREAD);
        f.get(CALLER);
        let mut slot = 0;
        for &param in &self.signature.params {
            f.get(FIRST_ARGUMENT);
            f.access(Access::I64Load, 8 * slot);
            from_bits(&mut f, param);
            slot += param.size() as u32;
        }
        f.call(Callee::Body);
        to_bits(&mut f, self.signature.result);
        f
    }

    /// Call a function that the methods share, with its arguments on the stack. `make` writes its code.
    pub(crate) fn call_shared(&mut self, kind: Shared, params: &[ValType], result: Option<ValType>, make: impl FnOnce(&mut Function)) {
        let callee = self.shared(kind, params, result, make);
        self.f.call(callee);
    }
    fn shared(&mut self, kind: Shared, params: &[ValType], result: Option<ValType>, make: impl FnOnce(&mut Function)) -> Callee {
        let mut f = Function::new(params, result);
        let ty = f.ty();
        if self.shared.iter().all(|s| (s.0, s.1.ty()) != (kind, ty)) {
            make(&mut f);
            self.shared.push((kind, f));
        }
        Callee::Shared(kind, ty)
    }

    /// The function that calls a method without linked code.
    pub(crate) fn caller(&mut self, signature: &Signature) -> Callee {
        let mut params = parameters(signature);
        params.push(ValType::I32);
        self.shared(Shared::Caller, &params, val_type(signature.result), |f| {
            let args = f.new_local(ValType::I32);
            f.get(CALLER);
            f.i32(8 * signature.params.iter().map(|p| p.size() as i32).sum::<i32>());
            f.op(Op::I32Sub);
            f.set(args);
            let mut slot = 0;
            for (i, &param) in signature.params.iter().enumerate() {
                f.get(args);
                f.get(FIRST_ARGUMENT + i as u32);
                to_bits(f, param);
                f.access(Access::I64Store, 8 * slot);
                slot += param.size() as u32;
            }
            f.get(THREAD);
            get_frame_address(f, CALLER);
            f.get(params.len() as u32 - 1);
            f.get(args);
            call_rust(f, stubs::call_from_compiled_code as usize, &[ValType::I32; 4], Some(ValType::I64));
            from_bits(f, signature.result);
        })
    }

    /// ObjectSynchronizer::enter_fast_impl for an object that isn't locked (`locks`), or its counterpart for one that
    /// is locked last and once: (thread, object) are on the stack. 0: the VM has to do it.
    pub(crate) fn lock_or_unlock(&mut self, locks: bool) {
        let kind = if locks { Shared::Lock } else { Shared::Unlock };
        self.call_shared(kind, &[ValType::I32; 2], Some(ValType::I32), |f| {
            const ELEMENT: usize = size_of::<ju4>();
            const LOCK_STACK: usize = offset_of!(JavaThread, lock_stack) + offset_of!(LockStack, elems);
            const LOCK_STACK_TOP: u32 = (offset_of!(JavaThread, lock_stack) + offset_of!(LockStack, top)) as u32;
            const MARK: u32 = offset_of!(Oop, hash) as u32;
            let (object, top, place, mark) = (1, f.new_local(ValType::I32), f.new_local(ValType::I32), f.new_local(ValType::I32));
            // If the condition on the stack holds.
            let give_up = |f: &mut Function| {
                f.if_rarely();
                f.i32(0);
                f.ops(&[Op::Return, Op::End]);
            };
            f.get(THREAD);
            f.access(Access::I32Load, LOCK_STACK_TOP);
            f.tee(top);
            if locks { f.i32(LockStack::CAPACITY as i32); f.op(Op::I32Eq); } else { f.op(Op::I32Eqz); }
            give_up(f);
            // Of the next element.
            f.get(THREAD);
            f.get(top);
            f.i32(ELEMENT as i32);
            f.ops(&[Op::I32Mul, Op::I32Add]);
            f.set(place);
            if !locks {
                f.get(place);
                f.access(Access::I32Load, (LOCK_STACK - ELEMENT) as u32);
                f.get(object);
                f.op(Op::I32Ne);
                give_up(f);
                // If there is only one, this compares something else: whatever it is, the VM knows better.
                f.get(place);
                f.access(Access::I32Load, (LOCK_STACK - 2 * ELEMENT) as u32);
                f.get(object);
                f.op(Op::I32Eq);
                give_up(f);
            }
            f.get(object);
            f.access(Access::I32Load, MARK);
            f.tee(mark);
            f.i32(Oop::LOCK_MASK as i32);
            f.op(Op::I32And);
            f.i32(if locks { Oop::UNLOCKED } else { Oop::FAST_LOCKED } as i32);
            f.op(Op::I32Ne);
            give_up(f);
            f.get(object);
            f.get(mark);
            f.get(mark);
            if locks { f.i32(Oop::FAST_LOCKED as i32); f.op(Op::I32Or); } else { f.i32(!Oop::LOCK_MASK as i32); f.op(Op::I32And); }
            f.atomic(Atomic::I32Cmpxchg, MARK);
            f.get(mark);
            f.op(Op::I32Ne);
            give_up(f);
            if locks {
                f.get(place);
                f.get(object);
                f.op(Op::I64ExtendI32U);
                f.access(Access::I64Store, LOCK_STACK as u32);
            }
            f.get(THREAD);
            f.get(top);
            f.i32(1);
            f.op(if locks { Op::I32Add } else { Op::I32Sub });
            f.access(Access::I32Store, LOCK_STACK_TOP);
            f.i32(1);
        });
    }

    /// Call the VM: (thread, frame, return address, call, x, y) are on the stack. `leaves`: and leave the frame.
    fn call_vm(&mut self, leaves: bool) {
        let ty = self.signature.result;
        let (kind, result) = if leaves { (Shared::LeaveByVm, val_type(ty)) } else { (Shared::CallVm, Some(ValType::I64)) };
        self.call_shared(kind, &[ValType::I32, ValType::I32, ValType::I32, ValType::I32, ValType::I64, ValType::I64], result, |f| {
            f.get(1);
            f.get(2);
            f.access(Access::I32Store, RETURN_ADDRESS);
            f.get(THREAD);
            get_frame_address(f, 1);
            for i in 3..6 { f.get(i); }
            let function = if leaves { stubs::call_vm_and_leave as usize } else { stubs::call_vm as usize };
            call_rust(f, function, &[ValType::I32, ValType::I32, ValType::I32, ValType::I64, ValType::I64], Some(ValType::I64));
            if leaves { from_bits(f, ty); }
        });
        if leaves { self.f.op(Op::Return); }
    }
    /// Return from the frame for the interpreter, or with an exception.
    fn leave_frame(&mut self) {
        let ty = self.signature.result;
        self.f.get(THREAD);
        self.f.get(self.frame);
        self.call_shared(Shared::LeaveFrame, &[ValType::I32; 2], val_type(ty), |f| {
            f.get(THREAD);
            get_frame_address(f, 1);
            call_rust(f, stubs::leave_frame as usize, &[ValType::I32; 2], Some(ValType::I64));
            from_bits(f, ty);
        });
        self.f.op(Op::Return);
    }

    pub(crate) fn get_frame(&mut self) { self.f.get(self.frame); }
    fn get_entries(&mut self) { self.f.get(self.entries); }
    /// The bits that the VM has given.
    pub(crate) fn get_result(&mut self) { self.f.get(self.long_temp); }
    fn set_result(&mut self) { self.f.set(self.long_temp); }
    pub(crate) fn set_return_address(&mut self, address: usize) {
        self.f.get(self.frame);
        self.f.address(address);
        self.f.access(Access::I32Store, RETURN_ADDRESS);
    }
    /// The address of the frame, as the VM knows it.
    pub(crate) fn push_frame(&mut self) { get_frame_address(&mut self.f, self.frame); }
    /// Call a function of the VM: its arguments are on the stack.
    pub(crate) fn call_rust(&mut self, function: usize, params: &[ValType], result: Option<ValType>) { call_rust(&mut self.f, function, params, result); }
    /// Return with the bits on the stack.
    pub(crate) fn return_bits(&mut self) {
        from_bits(&mut self.f, self.signature.result);
        self.f.op(Op::Return);
    }

    /// SharedRuntime::d2i and its like, of the value on the stack. For ints as on x86-64: with a
    /// fast instruction, if its result isn't the one for what doesn't fit. Browsers round first for the others.
    pub(crate) fn float_to_int(&mut self, truncate: Truncate) {
        let (ty, splat, convert) = match truncate {
            Truncate::I32F32 => (ValType::F32, Simd::F32x4Splat, Simd::I32x4RelaxedTruncF32x4S),
            Truncate::I32F64 => (ValType::F64, Simd::F64x2Splat, Simd::I32x4RelaxedTruncF64x2SZero),
            _ => return self.f.truncate(truncate),
        };
        if !wasm::has_relaxed_simd() { return self.f.truncate(truncate); }
        let (value, result) = (self.f.new_local(ty), self.temps[0]);
        self.f.tee(value);
        self.f.simd(splat);
        self.f.simd(convert);
        self.f.first_lane(ValType::I32);
        self.f.tee(result);
        self.f.i32(i32::MIN);
        self.f.op(Op::I32Eq);
        self.f.if_rarely();
        self.f.get(value);
        self.f.truncate(truncate);
        self.f.set(result);
        self.f.op(Op::End);
        self.f.get(result);
    }

    // Memory. The address is on the stack.

    pub(crate) fn compress(&mut self) { if compressed_oops::SHIFT == 0 { return; } self.f.i32(compressed_oops::SHIFT as i32); self.f.op(Op::I32ShrU); }
    pub(crate) fn decompress(&mut self) { if compressed_oops::SHIFT == 0 { return; } self.f.i32(compressed_oops::SHIFT as i32); self.f.op(Op::I32Shl); }
    pub(crate) fn load(&mut self, elem: ElemType, offset: u32, volatile: bool) {
        let access = match elem {
            ElemType::Boolean | ElemType::Byte => Access::I32Load8S,
            ElemType::Char => Access::I32Load16U,
            ElemType::Short => Access::I32Load16S,
            ElemType::Int | ElemType::Ref => Access::I32Load,
            ElemType::Long => Access::I64Load,
            ElemType::Float => Access::F32Load,
            ElemType::Double => Access::F64Load,
        };
        if volatile { self.f.atomic_load(access, offset); } else { self.f.access(access, offset); }
        if elem == ElemType::Ref { self.decompress(); }
    }
    /// The value is above the address.
    pub(crate) fn store(&mut self, elem: ElemType, offset: u32, volatile: bool) {
        match elem {
            ElemType::Ref => self.compress(),
            ElemType::Boolean => { self.f.i32(1); self.f.op(Op::I32And); }
            _ => {}
        }
        let access = match elem {
            ElemType::Boolean | ElemType::Byte => Access::I32Store8,
            ElemType::Char | ElemType::Short => Access::I32Store16,
            ElemType::Int | ElemType::Ref => Access::I32Store,
            ElemType::Long => Access::I64Store,
            ElemType::Float => Access::F32Store,
            ElemType::Double => Access::F64Store,
        };
        if volatile { self.f.atomic_store(access, offset); } else { self.f.access(access, offset); }
    }
    /// CardTableBarrierSetAssembler::store_check: a reference was stored `offset` bytes from there.
    pub(crate) fn mark_card(&mut self, offset: u32) {
        if offset != 0 { self.f.i32(offset as i32); self.f.op(Op::I32Add); }
        self.f.i32(CARD_SHIFT as i32);
        self.f.op(Op::I32ShrU);
        self.f.address(byte_map_base());
        self.f.op(Op::I32Add);
        self.f.i32(DIRTY as i32);
        self.f.access(Access::I32Store8, 0);
    }
    /// Whether a class in a local is `klass` or below it, as far as its first fields tell, on the stack.
    pub(crate) fn is_known_subtype(&mut self, sub: Local, klass: *const ClassFile) {
        // SAFETY: classes stay.
        let sup = unsafe { &*klass };
        self.f.get(sub);
        self.f.address(klass as usize);
        self.f.op(Op::I32Eq);
        if sup.is_array_klass { return; }
        self.f.get(sub);
        self.f.access(Access::I32Load, match sup.super_depth_if_built() {
            Some(depth) if (depth as usize) < PRIMARY_SUPER_LIMIT => PRIMARY_SUPERS + (size_of::<usize>() * depth as usize) as u32,
            _ => SECONDARY_SUPER_CACHE,
        });
        self.f.address(klass as usize);
        self.f.ops(&[Op::I32Eq, Op::I32Or]);
    }
    pub(crate) fn primary_super(&mut self, sub: Local, depth: Local) {
        self.f.get(sub);
        self.f.get(depth);
        self.f.i32(size_of::<usize>().ilog2() as i32);
        self.f.ops(&[Op::I32Shl, Op::I32Add]);
        self.f.access(Access::I32Load, PRIMARY_SUPERS);
    }
}

/// A generator, whose methods here make code that calls the VM or methods.
pub(crate) trait Generator<'a> {
    type Value: Copy;
    /// A place that calls something.
    type Site;

    fn code(&mut self) -> &mut Code<'a>;
    fn ty(&self, v: Self::Value) -> BasicType;
    /// Put it on the stack.
    fn get(&mut self, v: Self::Value);
    /// LIR_Assembler::add_call_info
    fn add_call(&mut self, info: &Self::Site) -> CallPlace<Self::Value>;
    /// Whether all checks there mean that one failed which was moved.
    fn is_predicate(info: &Self::Site) -> bool;
    /// Those that aren't in their slots anyway.
    fn store_references(&mut self, call: &CallPlace<Self::Value>);
    fn store_values(&mut self, call: &CallPlace<Self::Value>);
    /// The collector may have moved them.
    fn load_references(&mut self, info: &Self::Site);

    fn argument(&mut self, argument: Argument<Self::Value>) {
        match argument {
            Argument::Number(n) => self.code().f.i64(n as i64),
            Argument::Value(v) => { self.get(v); let ty = self.ty(v); to_bits(&mut self.code().f, ty); }
        }
    }
    fn arguments_for_vm(&mut self, return_address: usize, call: VmCall, arguments: [Argument<Self::Value>; 2]) {
        self.code().f.get(THREAD);
        self.code().get_frame();
        self.code().f.address(return_address);
        self.code().f.i32(call as i32);
        for a in arguments { self.argument(a); }
    }
    /// Call the VM and never go on here.
    fn leave(&mut self, call: VmCall, arguments: [Argument<Self::Value>; 2], info: &Self::Site) {
        let (call, arguments) = if Self::is_predicate(info) { (VmCall::PredicateFailed, [Argument::Number(0); 2]) } else { (call, arguments) };
        let place = self.add_call(info);
        self.store_references(&place);
        self.store_values(&place);
        self.arguments_for_vm(place.return_address, call, arguments);
        self.code().call_vm(true);
    }
    /// Leave if the condition on the stack holds.
    fn leave_if(&mut self, call: VmCall, arguments: [Argument<Self::Value>; 2], info: &Self::Site) {
        self.code().f.if_rarely();
        self.leave(call, arguments, info);
        self.code().f.op(Op::End);
    }
    fn null_check(&mut self, v: Self::Value, info: &Self::Site) {
        self.get(v);
        self.code().f.op(Op::I32Eqz);
        self.leave_if(VmCall::ThrowNullPointer, [Argument::Number(0); 2], info);
    }

    /// Behind a call: leave the frame if there is another return address. `result`: that of the
    /// call, in a local.
    fn check_return_address(&mut self, place: &CallPlace<Self::Value>, result: Option<(BasicType, Local)>) {
        self.code().get_frame();
        self.code().f.access(Access::I32Load, RETURN_ADDRESS);
        self.code().f.address(place.return_address);
        self.code().f.op(Op::I32Ne);
        self.code().f.if_rarely();
        // Without a state only an exception comes back so.
        if !self.code().debug_info.last().expect("just added").states.is_empty() {
            self.store_values(place);
            if let Some((ty, local)) = result {
                self.code().get_frame();
                self.code().f.i32(-(RESULT_OFFSET + RETURN_ADDRESS_WORD as i32));
                self.code().f.op(Op::I32Sub);
                self.code().f.get(local);
                to_bits(&mut self.code().f, ty);
                self.code().f.access(Access::I64Store, 0);
            }
        }
        self.code().leave_frame();
        self.code().f.op(Op::End);
    }
    /// Call the VM in the rare case, inside an `if`. The bits of the result are in `long_temp`.
    fn call_vm(&mut self, call: VmCall, arguments: [Argument<Self::Value>; 2], info: &Self::Site) {
        self.call_vm_with(info, |g, return_address| {
            g.arguments_for_vm(return_address, call, arguments);
            g.code().call_vm(false);
        });
    }
    fn call_vm_with(&mut self, info: &Self::Site, call: impl FnOnce(&mut Self, usize)) {
        let place = self.add_call(info);
        self.store_references(&place);
        call(self, place.return_address);
        self.code().set_result();
        let result = self.code().long_temp;
        self.check_return_address(&place, Some((BasicType::Long, result)));
        self.load_references(info);
    }

    /// The same with any number of arguments, which are in memory below the frame.
    fn call_vm_with_more(&mut self, call: VmCall, arguments: &[Argument<Self::Value>], info: &Self::Site) {
        self.call_vm_with(info, |g, return_address| {
            g.code().set_return_address(return_address);
            let temp = g.code().temps[0];
            g.code().get_frame();
            g.code().f.i32(8 * argument_words(arguments.len()) as i32);
            g.code().f.op(Op::I32Sub);
            g.code().f.set(temp);
            for (i, &a) in arguments.iter().enumerate() {
                g.code().f.get(temp);
                g.argument(a);
                g.code().f.access(Access::I64Store, 8 * i as u32);
            }
            g.code().f.get(THREAD);
            g.code().push_frame();
            g.code().f.i32(call as i32);
            g.code().f.get(temp);
            g.code().call_rust(stubs::call_vm_with as usize, &[ValType::I32; 4], Some(ValType::I64));
        });
    }

    /// The method for a call is found in this local, if it isn't always the same one.
    fn find_method(&mut self, target: CallTarget, args: &[Self::Value], info: &Self::Site) -> Result<*const MethodInfo, Local> {
        let [method, temp, _] = self.code().temps;
        let receiver = |g: &mut Self| g.get(args[0]);
        let member = |g: &mut Self| g.get(*args.last().expect("a MemberName"));
        let load = |g: &mut Self, offset: usize| g.code().f.access(Access::I32Load, offset as u32);
        match target {
            CallTarget::Method(m) => return Ok(m),
            CallTarget::Selected(Selector::Virtual { index, .. }) => {
                receiver(self);
                load(self, KLASS as usize);
                load(self, VTABLE_OFFSET as usize);
                load(self, index * size_of::<usize>());
            }
            CallTarget::Selected(Selector::Interface { interface, index }) => {
                self.code().f.address(interface as usize);
                self.code().f.set(temp);
                self.find_interface(args[0], temp, info);
                load(self, index * size_of::<usize>());
            }
            // MethodHandles::generate_method_handle_dispatch
            CallTarget::InvokeBasic { form, vmentry, vmtarget } => {
                receiver(self);
                self.code().load(ElemType::Ref, form.offset() as u32, false);
                self.code().load(ElemType::Ref, vmentry.offset() as u32, false);
                load(self, vmtarget.offset());
            }
            CallTarget::Adapter => {
                member(self);
                self.code().f.op(Op::I32WrapI64);
                load(self, CallSiteLink::LINKED_OFFSET + offset_of!(ResolvedCallSite, code) + offset_of!(CachedMethodCode, method_ptr));
            }
            CallTarget::LinkTo { linker, vmtarget, vmindex } => match linker {
                Linker::Static | Linker::Special => { member(self); load(self, vmtarget.offset()); }
                Linker::Virtual => {
                    receiver(self);
                    load(self, KLASS as usize);
                    load(self, VTABLE_OFFSET as usize);
                    self.add_index(*args.last().expect("a MemberName"), vmindex);
                    load(self, 0);
                }
                Linker::Interface => {
                    member(self);
                    load(self, vmtarget.offset());
                    load(self, MethodInfo::HOLDER_OFFSET);
                    self.code().f.set(temp);
                    self.find_interface(args[0], temp, info);
                    self.add_index(*args.last().expect("a MemberName"), vmindex);
                    load(self, 0);
                }
            },
        }
        self.code().f.set(method);
        Err(method)
    }
    /// To the address of a table on the stack.
    fn add_index(&mut self, member: Self::Value, vmindex: FieldRef) {
        self.get(member);
        self.code().f.access(Access::I32Load, vmindex.offset() as u32);
        self.code().f.i32(size_of::<usize>().ilog2() as i32);
        self.code().f.ops(&[Op::I32Shl, Op::I32Add]);
    }
    /// VtableStubs::create_itable_stub: the methods of the receiver's class for the interface in a
    /// local, on the stack.
    fn find_interface(&mut self, receiver: Self::Value, interface: Local, info: &Self::Site) {
        let entry = self.code().temps[0];
        self.get(receiver);
        self.code().f.access(Access::I32Load, KLASS);
        self.code().f.access(Access::I32Load, ITABLE_OFFSET as u32);
        self.code().f.set(entry);
        self.code().f.block();
        self.code().f.loop_();
        self.code().f.get(entry);
        self.code().f.access(Access::I32Load, offset_of!(InterfaceMethods, interface) as u32);
        self.code().f.get(interface);
        self.code().f.op(Op::I32Eq);
        self.code().f.br_if(1);
        self.code().f.get(entry);
        self.code().f.access(Access::I32Load, offset_of!(InterfaceMethods, interface) as u32);
        self.code().f.op(Op::I32Eqz);
        self.code().f.if_rarely();
        // Nobody uses the references any more but for a state.
        let place = self.add_call(info);
        self.store_references(&place);
        self.store_values(&place);
        self.code().set_return_address(place.return_address);
        self.code().f.get(THREAD);
        self.code().push_frame();
        self.get(receiver);
        self.code().f.get(interface);
        self.code().call_rust(stubs::throw_incompatible_class_change as usize, &[ValType::I32; 4], Some(ValType::I64));
        self.code().return_bits();
        self.code().f.op(Op::End);
        self.code().f.get(entry);
        self.code().f.i32(size_of::<InterfaceMethods>() as i32);
        self.code().f.op(Op::I32Add);
        self.code().f.set(entry);
        self.code().f.br(0);
        self.code().f.ops(&[Op::End, Op::End]);
        self.code().f.get(entry);
        self.code().f.access(Access::I32Load, offset_of!(InterfaceMethods, methods) as u32);
    }
    /// Call a method. `result`: the local for it.
    fn call_method(&mut self, target: CallTarget, args: &[Self::Value], ty: BasicType, result: Option<Local>, info: &Self::Site) {
        self.code().calls_methods = true;
        let method = self.find_method(target, args, info);
        // What finds the method isn't passed on.
        let args = if matches!(target, CallTarget::Adapter | CallTarget::LinkTo { .. }) { &args[..args.len() - 1] } else { args };
        let signature = Signature { params: args.iter().map(|&a| self.ty(a)).collect(), result: ty };
        let function = self.code().temps[1];
        let place = self.add_call(info);
        self.store_references(&place);
        self.code().set_return_address(place.return_address);
        self.code().get_entries();
        match method {
            // SAFETY: a method stays as long as the VM.
            Ok(method) => match unsafe { &*method }.compilation.number() {
                Ok(number) => self.code().f.access(Access::I32Load, number * 4),
                Err(reason) => { self.code().failure = Some(reason); }
            },
            Err(local) => {
                self.code().f.get(local);
                self.code().f.access(Access::I32Load, FROM_COMPILED_ENTRY_OFFSET as u32);
                self.code().f.i32(2);
                self.code().f.ops(&[Op::I32Shl, Op::I32Add]);
                self.code().f.access(Access::I32Load, 0);
            }
        }
        self.code().f.tee(function);
        self.code().f.hint(true);
        match val_type(ty) { Some(ty) => self.code().f.if_with(ty), None => self.code().f.if_() }
        let push = |g: &mut Self| {
            g.code().f.get(THREAD);
            g.code().get_frame();
            for &a in args { g.get(a); }
        };
        push(self);
        self.code().f.get(function);
        let of_method = wasm::function_type(&parameters(&signature), val_type(signature.result));
        self.code().f.call_indirect(of_method);
        self.code().f.op(Op::Else);
        push(self);
        match method { Ok(method) => self.code().f.address(method as usize), Err(local) => self.code().f.get(local) }
        let caller = self.code().caller(&signature);
        self.code().f.call(caller);
        self.code().f.op(Op::End);
        if let Some(local) = result { self.code().f.set(local); }
        self.check_return_address(&place, result.map(|local| (ty, local)));
    }

    fn new_instance(&mut self, klass: *const ClassFile, info: &Self::Site) {
        // SAFETY: classes stay.
        let slots = unsafe { &*klass }.size_if_known().expect("a class that can have instances");
        let size = JavaThread::bytes_of_slots(slots) as u32;
        let temp = self.code().temps[0];
        if self.code().env.fast_allocation {
            self.code().f.get(THREAD);
            self.code().f.access(Access::I32Load, TLAB_END);
            self.code().f.get(THREAD);
            self.code().f.access(Access::I32Load, TLAB_TOP);
            self.code().f.tee(temp);
            self.code().f.op(Op::I32Sub);
            self.code().f.i32(size as i32);
            self.code().f.op(Op::I32LtU);
        } else {
            self.code().f.i32(1);
        }
        self.code().f.if_rarely();
        self.call_vm(VmCall::NewInstance, [Argument::Number(klass as usize), Argument::Number(0)], info);
        self.code().get_result();
        self.code().f.op(Op::I32WrapI64);
        self.code().f.set(temp);
        self.code().f.op(Op::Else);
        self.code().f.get(THREAD);
        self.code().f.get(temp);
        self.code().f.i32(size as i32);
        self.code().f.op(Op::I32Add);
        self.code().f.access(Access::I32Store, TLAB_TOP);
        if size <= UNROLLED_CLEAR {
            for at in (INSTANCE_HEADER_BYTES..size).step_by(8) {
                self.code().f.get(temp);
                self.code().f.i64(0);
                self.code().f.access(Access::I64Store, at);
            }
        } else {
            self.code().f.get(temp);
            self.code().f.i32(INSTANCE_HEADER_BYTES as i32);
            self.code().f.op(Op::I32Add);
            self.code().f.i32(0);
            self.code().f.i32((size - INSTANCE_HEADER_BYTES) as i32);
            self.code().f.fill_memory();
        }
        // The class, and Oop::PROTOTYPE in the half after it.
        self.code().f.get(temp);
        self.code().f.i64(klass as usize as i64);
        self.code().f.access(Access::I64Store, KLASS);
        self.code().f.op(Op::End);
        self.code().f.get(temp);
    }
    /// Gives it on the stack.
    fn new_array(&mut self, klass: *const ClassFile, length: Self::Value, is_zeroed: bool, info: &Self::Site) {
        let temp = self.code().temps[0];
        self.code().f.block();
        if self.code().env.fast_allocation {
            self.code().f.block();
            self.allocate_array(klass, length, is_zeroed);
            self.code().f.br(1);
            self.code().f.op(Op::End);
        }
        self.call_vm(VmCall::NewArray, [Argument::Number(klass as usize), Argument::Value(length)], info);
        self.code().get_result();
        self.code().f.op(Op::I32WrapI64);
        self.code().f.set(temp);
        self.code().f.op(Op::End);
        self.code().f.get(temp);
    }

    /// C1_MacroAssembler::allocate_array: in `temps[0]`. Leaves the block around it if the TLAB has no room.
    fn allocate_array(&mut self, klass: *const ClassFile, length: Self::Value, is_zeroed: bool) {
        // SAFETY: classes stay.
        let elem = unsafe { &*klass }.array_elem;
        let [array, size, at] = self.code().temps;
        self.get(length);
        self.get(length);
        let f = &mut self.code().f;
        // Negative ones are above it as well.
        f.i32((((MAX_TLAB_SLOTS - OBJ_HEADER_SLOTS) * size_of::<Slot>()) >> elem.log2_size()) as i32);
        f.op(Op::I32GtU);
        f.hint(false);
        f.br_if(0);
        if elem.log2_size() > 0 { f.i32(elem.log2_size() as i32); f.op(Op::I32Shl); }
        f.i32(elem.base_offset() as i32 + 7);
        f.op(Op::I32Add);
        f.i32(-8);
        f.op(Op::I32And);
        f.set(size);
        f.get(THREAD);
        f.access(Access::I32Load, TLAB_END);
        f.get(THREAD);
        f.access(Access::I32Load, TLAB_TOP);
        f.tee(array);
        f.op(Op::I32Sub);
        f.get(size);
        f.op(Op::I32LtU);
        f.hint(false);
        f.br_if(0);
        f.get(THREAD);
        f.get(array);
        f.get(size);
        f.op(Op::I32Add);
        f.access(Access::I32Store, TLAB_TOP);
        if is_zeroed {
            f.get(size);
            f.i32(LOOPED_CLEAR);
            f.op(Op::I32GtU);
            f.if_();
            f.get(array);
            f.i32(0);
            f.get(size);
            f.fill_memory();
            f.op(Op::Else);
            // 16 bytes at a time from the start, and the last 8.
            f.get(array);
            f.tee(at);
            f.get(size);
            f.op(Op::I32Add);
            f.i32(8);
            f.op(Op::I32Sub);
            f.tee(size);
            f.i64(0);
            f.access(Access::I64Store, 0);
            f.loop_();
            f.get(at);
            f.v128([0; 16]);
            f.store_vector(16, 0);
            f.get(at);
            f.i32(16);
            f.op(Op::I32Add);
            f.tee(at);
            f.get(size);
            f.op(Op::I32LtU);
            f.br_if(0);
            f.ops(&[Op::End, Op::End]);
        }
        // The class, and Oop::PROTOTYPE in the half after it.
        f.get(array);
        f.i64(klass as usize as i64);
        f.access(Access::I64Store, KLASS);
        f.get(array);
        self.get(length);
        self.code().f.access(Access::I32Store, ARRAY_LENGTH);
    }

    /// MacroAssembler::check_klass_subtype_fast_path
    fn check_cast(&mut self, obj: Self::Value, klass: *const ClassFile, call: VmCall, info: &Self::Site) {
        let sub = self.code().temps[0];
        self.get(obj);
        self.code().f.if_();
        self.get(obj);
        self.code().f.access(Access::I32Load, KLASS);
        self.code().f.set(sub);
        self.code().is_known_subtype(sub, klass);
        self.code().f.op(Op::I32Eqz);
        self.code().f.if_rarely();
        self.call_vm(call, [Argument::Number(klass as usize), Argument::Value(obj)], info);
        self.code().f.ops(&[Op::End, Op::End]);
    }
    /// The same for a class in a local, which the VM gets as `argument`. `klass`: if it is known. A
    /// class of 0 has no instances.
    fn is_instance(&mut self, result: Local, sup: Local, obj: Self::Value, klass: Option<*const ClassFile>, argument: Argument<Self::Value>, info: &Self::Site) {
        let [sub, _, depth] = self.code().temps;
        self.code().f.block();
        self.code().f.i32(0);
        self.code().f.set(result);
        self.get(obj);
        self.code().f.op(Op::I32Eqz);
        self.code().f.br_if(0);
        if klass.is_none() {
            self.code().f.get(sup);
            self.code().f.op(Op::I32Eqz);
            self.code().f.br_if(0);
        }
        self.get(obj);
        self.code().f.access(Access::I32Load, KLASS);
        self.code().f.set(sub);
        // It is one:
        match klass { Some(klass) => self.code().is_known_subtype(sub, klass), None => { self.code().f.get(sub); self.code().f.get(sup); self.code().f.op(Op::I32Eq); } }
        self.code().f.tee(result);
        self.code().f.br_if(0);
        // It isn't, if both have their place among the first supers.
        let built = |g: &mut Self| {
            g.code().f.get(sub);
            g.code().f.access(Access::I32Load8U, SUPER_DEPTH);
            g.code().f.i32(PRIMARY_SUPER_LIMIT as i32);
            g.code().f.op(Op::I32LeU);
        };
        match klass {
            // SAFETY: classes stay.
            Some(klass) => {
                let sup = unsafe { &*klass };
                if !sup.is_array_klass && sup.super_depth_if_built().is_some_and(|depth| (depth as usize) < PRIMARY_SUPER_LIMIT) {
                    built(self);
                    self.code().f.br_if(0);
                }
            }
            None => {
                self.code().f.get(sup);
                self.code().f.access(Access::I32Load8U, SUPER_DEPTH);
                self.code().f.tee(depth);
                self.code().f.i32(PRIMARY_SUPER_LIMIT as i32);
                self.code().f.op(Op::I32LtU);
                self.code().f.get(sup);
                self.code().f.access(Access::I32Load8U, offset_of!(ClassFile, is_array_klass) as u32);
                self.code().f.ops(&[Op::I32Eqz, Op::I32And]);
                built(self);
                self.code().f.op(Op::I32And);
                self.code().f.if_();
                self.code().primary_super(sub, depth);
                self.code().f.get(sup);
                self.code().f.op(Op::I32Eq);
                self.code().f.set(result);
                self.code().f.br(1);
                self.code().f.op(Op::End);
            }
        }
        self.call_vm(VmCall::InstanceOf, [argument, Argument::Value(obj)], info);
        self.code().get_result();
        self.code().f.op(Op::I32WrapI64);
        self.code().f.set(result);
        self.code().f.op(Op::End);
    }
    /// Whether a value can be an element of an array: if not, the VM throws.
    fn store_check(&mut self, array: Self::Value, value: Self::Value, info: &Self::Site) {
        let [sub, sup, depth] = self.code().temps;
        self.code().f.block();
        self.get(value);
        self.code().f.op(Op::I32Eqz);
        self.code().f.br_if(0);
        self.get(value);
        self.code().f.access(Access::I32Load, KLASS);
        self.code().f.set(sub);
        self.get(array);
        self.code().f.access(Access::I32Load, KLASS);
        self.code().f.access(Access::I32Load, offset_of!(ClassFile, element_klass) as u32);
        self.code().f.tee(sup);
        self.code().f.if_();
        self.code().f.get(sub);
        self.code().f.get(sup);
        self.code().f.op(Op::I32Eq);
        self.code().f.br_if(1);
        self.code().f.get(sup);
        self.code().f.access(Access::I32Load8U, SUPER_DEPTH);
        self.code().f.tee(depth);
        self.code().f.i32(PRIMARY_SUPER_LIMIT as i32);
        self.code().f.op(Op::I32LtU);
        self.code().f.if_();
        self.code().primary_super(sub, depth);
        self.code().f.get(sup);
        self.code().f.op(Op::I32Eq);
        self.code().f.br_if(2);
        self.code().f.ops(&[Op::End, Op::End]);
        self.call_vm(VmCall::StoreCheck, [Argument::Value(array), Argument::Value(value)], info);
        self.code().f.op(Op::End);
    }
}
