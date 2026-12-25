//! Calls that become nodes (share/opto/library_call.cpp).

use super::graph::*;
use super::objects::{instance_of, not_null, Call};
use super::parse::{Exit, Parser, NEVER, UNKNOWN_COUNT};
use super::types::{Kind, Type, WIDEN_MAX};
use crate::class_loader::class_file::{ClassFile, STATIC_FIELD_OFFSET_BASE};
use crate::class_loader::methods::MethodInfo;
use crate::compiler::ci::intrinsics::{BitOp, Intrinsic, UnsafeAccess};
use crate::compiler::ci::signature::BasicType;
use crate::compiler::code::nmethod::Resume;
#[cfg(target_arch = "x86_64")]
use crate::compiler::runtime::simd_sort;
use crate::compiler::runtime::vm_calls::{TrapReason, VmCall};
use crate::compiler::Bailout;
use crate::runtime::types::ElemType;
use std::mem::offset_of;

const NONE: NodeId = NodeId::NONE;

/// ArrayCopyLoadStoreMaxElem
const MOST_COPIED: i64 = 8;
/// PROB_FAIR
const FAIR: f32 = 0.5;

/// Where an access of Unsafe goes.
struct UnsafePlace {
    base: NodeId,
    offset: NodeId,
    alias: Alias,
    /// It can be any part of the memory, so nothing may move past it.
    is_anywhere: bool,
}

impl<'a> Parser<'a> {
    /// LibraryCallKit::try_to_inline. The value, or NONE for a method without one. None: it has
    /// to be called.
    pub(super) fn intrinsic(&mut self, method: &'a MethodInfo, args: &[NodeId]) -> Result<Option<NodeId>, Bailout> {
        let Some(intrinsic) = Intrinsic::of(method) else { return Ok(None) };
        let x = args.first().copied().unwrap_or(NONE);
        let moved = |p: &mut Self, from, to| p.g.math(Op::Move(from, to), to, &[x]);
        Ok(Some(match intrinsic {
            Intrinsic::Unsafe(access) => return self.unsafe_access(access, args),
            Intrinsic::Fence { full } => { self.barrier(Bar::Fence { is_full: full }); NONE }
            Intrinsic::Sqrt => self.g.math(Op::Sqrt, Kind::Double, &[x]),
            Intrinsic::Bits { op, is_long } => {
                // Matcher::match_rule_supported
                let is_there = match op {
                    BitOp::LeadingZeros => processor_has!("lzcnt"),
                    BitOp::TrailingZeros => processor_has!("bmi1"),
                    BitOp::Count => processor_has!("popcnt"),
                    BitOp::ReverseBytes => true,
                };
                if !is_there { return Ok(None); }
                let of = if is_long { Kind::Long } else { Kind::Int };
                self.g.math(Op::Bits(op, of), if op == BitOp::ReverseBytes { of } else { Kind::Int }, &[x])
            }
            Intrinsic::ReverseBytes16 { signed } => {
                let (reversed, count) = (self.g.math(Op::Bits(BitOp::ReverseBytes, Kind::Int), Kind::Int, &[x]), self.g.integer(Kind::Int, 16));
                self.g.math(if signed { Op::Shr(Kind::Int) } else { Op::Ushr(Kind::Int) }, Kind::Int, &[reversed, count])
            }
            Intrinsic::Abs(_) => {
                let kind = self.g.ty(x).kind().ok_or("the absolute value of no number")?;
                self.g.math(Op::Abs(kind), kind, &[x])
            }
            Intrinsic::MinMax { is_max, is_long } => {
                let kind = if is_long { Kind::Long } else { Kind::Int };
                self.g.math(if is_max { Op::Max(kind) } else { Op::Min(kind) }, kind, args)
            }
            Intrinsic::Round(mode) => {
                if !processor_has!("sse4.1") { return Ok(None); }
                self.g.math(Op::Round(mode), Kind::Double, &[x])
            }
            Intrinsic::Math(function) => {
                let kind = self.g.ty(x).kind().ok_or("a function of no number")?;
                self.g.math(Op::Math(function), kind, args)
            }
            Intrinsic::Time(function) => self.call_leaf(Callee::Leaf(function), &[], Some(Type::any(Kind::Long)))?,
            Intrinsic::FloatToBits => moved(self, Kind::Float, Kind::Int),
            Intrinsic::BitsToFloat => moved(self, Kind::Int, Kind::Float),
            Intrinsic::DoubleToBits => moved(self, Kind::Double, Kind::Long),
            Intrinsic::BitsToDouble => moved(self, Kind::Long, Kind::Double),
            Intrinsic::ArrayCopy => { self.array_copy(method, args)?; NONE }
            Intrinsic::AllocateInstance => return self.allocate_instance(args[1]),
            Intrinsic::AllocateUninitializedArray => return self.allocate_uninitialized(args[1], args[2]),
            Intrinsic::ArraysEqual { elem, can_be_null } => return self.arrays_equal(args, elem, can_be_null),
            Intrinsic::ArrayHash => return self.array_hash(args),
            Intrinsic::ArraySort | Intrinsic::ArrayPartition => return self.array_sort(args, intrinsic == Intrinsic::ArrayPartition),
            Intrinsic::GetClass => self.class_of(x)?,
            Intrinsic::CurrentThread => {
                let (thread, offset) = (self.g.make(Op::Thread, &[NONE], Type::Raw(None)), self.g.integer(Kind::Long, offset_of!(crate::runtime::jvm::JavaThread, thread_obj) as i64));
                let ty = self.vm.loaded_class("java/lang/Thread").map_or(Type::OBJECT, |c| not_null(instance_of(c, false)));
                self.load(Cell::Wide, Alias::RAW, NONE, thread, offset, ty)
            }
            Intrinsic::IsInstance => return self.is_instance_of_mirror(x, args[1]),
            Intrinsic::ReferenceGet => { let Some((referent, ..)) = self.referent(x) else { return Ok(None) }; referent }
            Intrinsic::ReferenceRefersTo => {
                let Some((referent, ..)) = self.referent(x) else { return Ok(None) };
                self.condition(Op::Cmp(Kind::Ref), Test::Eq, referent, args[1])
            }
            Intrinsic::ReferenceClear => {
                let Some((referent, alias, offset)) = self.referent(x) else { return Ok(None) };
                self.clear_referent(x, referent, alias, offset)?;
                NONE
            }
            Intrinsic::CheckIndex { is_long } => return self.check_index(x, args[1], if is_long { Kind::Long } else { Kind::Int }),
            Intrinsic::GetChar | Intrinsic::PutChar => {
                // The interpreter's exception has the frame of the method.
                if self.g.ty(x).can_be_null() && self.traps_too_often(TrapReason::NullCheck) { return Ok(None); }
                let array = self.null_check(x)?;
                if self.is_stopped() { return Ok(Some(self.g.top)); }
                let (alias, offset) = (self.g.elements(Cell::Byte), self.g.element_offset(args[1], Cell::Char));
                if intrinsic == Intrinsic::PutChar { self.store(Cell::Char, alias, array, offset, args[2]); NONE }
                else { self.load(Cell::Char, alias, self.map.control, array, offset, Cell::Char.ty()) }
            }
        }))
    }

    /// GraphKit::make_runtime_call with RC_LEAF, and the LoadStore nodes with their barriers:
    /// nothing in it stops, or throws.
    fn call_leaf(&mut self, callee: Callee, args: &[NodeId], result: Option<Type>) -> Result<NodeId, Bailout> {
        let mut ins = vec![self.map.control, self.map.memory];
        ins.extend(args);
        let n = self.g.add(Op::Call, &ins, Type::Control);
        self.g.nodes[n.idx()].extra = Extra::Call(Box::new(CallData { callee, args: 2..ins.len(), state: vec![], handlers: vec![], returns: true }));
        self.map.control = self.g.add(Op::Proj(Out::Control), &[n], Type::Control);
        self.map.memory = self.g.add(Op::Proj(Out::Memory), &[n], Type::Memory(Alias::ALL));
        Ok(result.map_or(NONE, |ty| self.g.add(Op::Proj(Out::Value), &[n], ty)))
    }

    /// LibraryCallKit::inline_reference_get0: the referent, and where it is.
    fn referent(&mut self, reference: NodeId) -> Option<(NodeId, Alias, NodeId)> {
        let field = self.scope.pool.well_known_field("java/lang/ref/Reference", "referent").ok()?;
        let class = self.vm.loaded_class("java/lang/ref/Reference")?;
        let alias = self.g.alias(Place::Field { class, offset: field.offset() as u32 });
        let offset = self.g.integer(Kind::Long, field.offset() as i64);
        let referent = self.load(Cell::Narrow, alias, NONE, reference, offset, Type::any(Kind::Ref));
        // Loads on both sides of a safepoint stay two: the collector can clear it there.
        self.barrier(Bar::Order);
        Some((referent, alias, offset))
    }
    /// LibraryCallKit::inline_reference_clear0
    fn clear_referent(&mut self, reference: NodeId, referent: NodeId, alias: Alias, offset: NodeId) -> Result<(), Bailout> {
        let (object, null) = self.split_null(referent);
        let mut exits = vec![];
        if self.is_reached(null) { exits.push(Exit { control: null, memory: self.map.memory, value: NONE }); }
        if self.is_reached(object) {
            self.map.control = object;
            let null = self.g.con(Type::NULL);
            self.store(Cell::Narrow, alias, reference, offset, null);
            exits.push(Exit { control: object, memory: self.map.memory, value: NONE });
        }
        self.join(exits).map(|_| ())
    }

    /// LibraryCallKit::inline_unsafe_allocate, if the class is known.
    fn allocate_instance(&mut self, mirror: NodeId) -> Result<Option<NodeId>, Bailout> {
        let constant = self.g.ty(mirror).as_object().and_then(|c| self.vm.mirror_klass(c));
        let Some(class) = constant.filter(|c| self.can_allocate(c)) else { return Ok(None) };
        self.allocation(Callee::NewInstance(class), &[], not_null(instance_of(class, true))).map(Some)
    }

    /// LibraryCallKit::inline_unsafe_newArray, of a type that is known.
    fn allocate_uninitialized(&mut self, mirror: NodeId, length: NodeId) -> Result<Option<NodeId>, Bailout> {
        let constant = self.g.ty(mirror).as_object().and_then(|c| self.vm.primitive_array(c));
        let Some(class) = constant else { return Ok(None) };
        self.allocation(Callee::NewArray { class, is_zeroed: false }, &[length], not_null(instance_of(class, true))).map(Some)
    }

    /// LibraryCallKit::inline_array_equals. If they can't be null, the interpreter throws for one that is.
    /// With a short constant the loop in Java is better: it is unrolled, and the other array may not
    /// even have to be made.
    fn arrays_equal(&mut self, args: &[NodeId], elem: ElemType, can_be_null: bool) -> Result<Option<NodeId>, Bailout> {
        if !processor_has!("avx2") || !can_be_null && self.traps_too_often(TrapReason::NullCheck) { return Ok(None); }
        let is_short_constant = |v: &NodeId| self.g.ty(*v).as_object().and_then(|c| self.vm.array_length(c)).is_some_and(|n| n <= MOST_COPIED as usize);
        if args.iter().any(is_short_constant) { return Ok(None); }
        let mut arrays = [args[0], args[1]];
        if !can_be_null { for v in &mut arrays { *v = self.null_check(*v)?; if self.is_stopped() { return Ok(Some(self.g.top)); } } }
        let can_be_null = arrays.iter().any(|&v| self.g.ty(v).can_be_null());
        self.call_leaf(Callee::ArraysEqual { log2_size: elem.log2_size() as u8, can_be_null }, &arrays, Some(Type::BOOL)).map(Some)
    }
    /// LibraryCallKit::inline_vectorizedHashCode, of elements whose type is known.
    fn array_hash(&mut self, args: &[NodeId]) -> Result<Option<NodeId>, Bailout> {
        let elem = match self.g.constant(args[4]) {
            Some(4) => ElemType::Boolean,
            Some(5) => ElemType::Char,
            Some(8) => ElemType::Byte,
            Some(9) => ElemType::Short,
            Some(10) => ElemType::Int,
            _ => return Ok(None),
        };
        if !processor_has!("avx2") || self.traps_too_often(TrapReason::NullCheck) { return Ok(None); }
        let array = self.null_check(args[0])?;
        if self.is_stopped() { return Ok(Some(self.g.top)); }
        self.call_leaf(Callee::ArrayHash(elem), &[array, args[1], args[2], args[3]], Some(Type::any(Kind::Int))).map(Some)
    }

    /// LibraryCallKit::inline_array_sort and inline_array_partition, of an array of a type that is known.
    fn array_sort(&mut self, args: &[NodeId], is_partition: bool) -> Result<Option<NodeId>, Bailout> {
        let class = self.g.ty(args[0]).as_object().and_then(|c| self.vm.primitive_array(c));
        let is_array = self.g.ty(args[1]).as_reference().and_then(|r| r.class()).is_some_and(|c| c.is_array_klass);
        let (Some(class), true, Some(offset)) = (class, is_array, self.g.constant(args[2]).and_then(|o| i32::try_from(o).ok())) else { return Ok(None) };
        let elem = class.array_elem;
        let Some(function) = sort_function(elem, is_partition) else { return Ok(None) };
        let Some(pivots) = self.vm.loaded_class("[I") else { return Ok(None) };
        if self.traps_too_often(TrapReason::NullCheck) { return Ok(None); }
        let array = self.null_check(args[1])?;
        if self.is_stopped() { return Ok(Some(self.g.top)); }
        let callee = Callee::Sort { function, elem, offset };
        if !is_partition { return self.call_leaf(callee, &[array, args[3], args[4]], None).map(Some); }
        let length = [self.g.int(2)];
        // Nothing is partitioned yet: from there the interpreter starts over.
        let allocation = Call::new(Callee::NewArray { class: pivots, is_zeroed: true }, &length, Resume::Reexecute);
        let result = self.call(allocation.with_result(not_null(instance_of(pivots, true))))?;
        self.call_leaf(callee, &[array, args[3], args[4], result, args[5], args[6]], None)?;
        Ok(Some(result))
    }

    /// LibraryCallKit::inline_preconditions_checkIndex
    fn check_index(&mut self, index: NodeId, length: NodeId, num: Kind) -> Result<Option<NodeId>, Bailout> {
        if self.traps_too_often(TrapReason::RangeCheck) { return Ok(None); }
        let zero = self.g.integer(num, 0);
        let is_length = self.condition(Op::Cmp(num), Test::Ge, length, zero);
        self.guard(is_length, TrapReason::RangeCheck);
        if self.is_stopped() { return Ok(Some(self.g.top)); }
        let most = self.g.ty(length).as_range().map_or(num.max(), |r| r.hi);
        let ty = Type::range(num, 0, most, WIDEN_MAX);
        let length = self.sharpen(length, ty);
        let is_inside = self.condition(Op::CmpU(num), Test::Lt, index, length);
        self.guard(is_inside, TrapReason::RangeCheck);
        if self.is_stopped() { return Ok(Some(self.g.top)); }
        Ok(Some(self.sharpen(index, ty)))
    }

    /// LibraryCallKit::inline_arraycopy: for arrays of the same known type the checks are here,
    /// and trap.
    fn array_copy(&mut self, method: &'a MethodInfo, args: &[NodeId]) -> Result<(), Bailout> {
        let &[from, from_index, to, to_index, count] = args else { return Err("an arraycopy with other arguments") };
        let element = |p: &Self, v| p.g.ty(v).as_reference().and_then(|r| r.class()).filter(|c| c.is_array_klass).map(|c| Cell::of(c.array_elem));
        let cell = element(self, from).filter(|&c| element(self, to) == Some(c));
        let Some(cell) = cell.filter(|_| !self.traps_too_often(TrapReason::NullCheck) && !self.traps_too_often(TrapReason::RangeCheck)) else { return self.call_array_copy(method, args) };
        let (from, to) = (self.null_check(from)?, self.null_check(to)?);
        // generate_negative_guard
        let zero = self.g.int(0);
        for v in [from_index, to_index, count] { let is = self.condition(Op::Cmp(Kind::Int), Test::Ge, v, zero); self.guard(is, TrapReason::RangeCheck); }
        // generate_limit_guard: the sum of two that aren't negative fits.
        for (array, index) in [(from, from_index), (to, to_index)] {
            if self.is_stopped() { return Ok(()); }
            let (end, length) = (self.g.math(Op::Add(Kind::Int), Kind::Int, &[index, count]), self.array_length(array));
            let is = self.condition(Op::CmpU(Kind::Int), Test::Le, end, length);
            self.guard(is, TrapReason::RangeCheck);
        }
        if self.is_stopped() { return Ok(()); }
        let args = [from, from_index, to, to_index, count];
        let mut exits = vec![];
        if cell == Cell::Narrow {
            // Another class than that of the first has to be looked at.
            let [x, y] = [from, to].map(|array| self.g.make(Op::LoadKlass, &[NONE, array], Type::Raw(None)));
            let is_same = self.condition(Op::Cmp(Kind::Raw), Test::Eq, x, y);
            let (same, other) = self.branch(is_same, 0.9, UNKNOWN_COUNT);
            let memory = self.map.memory;
            self.map.control = other;
            if !self.is_stopped() {
                self.call_array_copy(method, &args)?;
                if !self.is_stopped() { exits.push(Exit { control: self.map.control, memory: self.map.memory, value: NONE }); }
            }
            (self.map.control, self.map.memory) = (same, memory);
        }
        if !self.is_stopped() {
            match self.g.constant(count) {
                Some(count @ 0..=MOST_COPIED) if cell != Cell::Narrow => return self.copy_elements(cell, [from, from_index, to, to_index], count),
                _ => self.call_leaf(Callee::CopyElements(cell), &args, None)?,
            };
            exits.push(Exit { control: self.map.control, memory: self.map.memory, value: NONE });
        }
        self.join(exits).map(|_| ())
    }
    /// ArrayCopyNode::Ideal: a few elements one by one, the last one first if they could be needed
    /// later.
    fn copy_elements(&mut self, cell: Cell, [from, from_index, to, to_index]: [NodeId; 4], count: i64) -> Result<(), Bailout> {
        if count == 0 { return Ok(()); }
        let is_before = self.condition(Op::Cmp(Kind::Int), Test::Lt, from_index, to_index);
        let (backward, forward) = if count > 1 { self.branch(is_before, FAIR, UNKNOWN_COUNT) } else { (self.g.top, self.map.control) };
        let (alias, memory, mut exits) = (self.g.elements(cell), self.map.memory, vec![]);
        let [from_offset, to_offset] = [from_index, to_index].map(|index| self.g.element_offset(index, cell));
        for (control, is_backward) in [(forward, false), (backward, true)] {
            if !self.is_reached(control) { continue; }
            (self.map.control, self.map.memory) = (control, memory);
            for i in 0..count {
                let i = if is_backward { count - 1 - i } else { i };
                let by = self.g.integer(Kind::Long, i << cell.log2_size());
                let [from_offset, to_offset] = [from_offset, to_offset].map(|offset| self.g.math(Op::Add(Kind::Long), Kind::Long, &[offset, by]));
                let v = self.load(cell, alias, control, from, from_offset, cell.ty());
                self.store(cell, alias, to, to_offset, v);
            }
            exits.push(Exit { control, memory: self.map.memory, value: NONE });
        }
        self.join(exits).map(|_| ())
    }
    fn call_array_copy(&mut self, method: &'a MethodInfo, args: &[NodeId]) -> Result<(), Bailout> {
        self.call(Call::new(Callee::ArrayCopy(method), args, Resume::After { result: BasicType::Void, in_vm_result: false })).map(|_| ())
    }
    /// Go back to the interpreter unless the condition holds.
    fn guard(&mut self, condition: NodeId, reason: TrapReason) {
        if self.is_stopped() { return; }
        let (fine, otherwise) = self.branch(condition, 1.0 - NEVER, UNKNOWN_COUNT);
        if self.is_reached(otherwise) { self.trap(otherwise, reason); }
        self.map.control = fine;
    }

    /// LibraryCallKit::inline_native_getClass and load_mirror_from_klass. Unlike in HotSpot the
    /// mirror is made when it is first needed.
    fn class_of(&mut self, obj: NodeId) -> Result<NodeId, Bailout> {
        let klass = self.g.make(Op::LoadKlass, &[NONE, obj], Type::Raw(None));
        let ty = self.vm.loaded_class("java/lang/Class").map_or(Type::OBJECT, |c| not_null(instance_of(c, true)));
        let offset = self.g.integer(Kind::Long, offset_of!(ClassFile, java_mirror) as i64);
        let mirror = self.load(Cell::Wide, Alias::RAW, NONE, klass, offset, Type::any(Kind::Ref));
        let (known, unknown) = self.split_null(mirror);
        let mut exits = vec![];
        if self.is_reached(known) {
            self.map.control = known;
            let value = self.g.make(Op::Cast(Kind::Ref), &[known, mirror], ty);
            exits.push(Exit { control: known, memory: self.map.memory, value });
        }
        self.map.control = unknown;
        if !self.is_stopped() {
            let resume = Resume::After { result: BasicType::Object, in_vm_result: true };
            let value = self.call(Call::new(Callee::Vm(VmCall::Mirror), &[obj], resume).with_result(ty))?;
            if !self.is_stopped() { exits.push(Exit { control: self.map.control, memory: self.map.memory, value }); }
        }
        self.join(exits)
    }

    /// LibraryCallKit::inline_native_Class_query of _isInstance
    fn is_instance_of_mirror(&mut self, mirror: NodeId, obj: NodeId) -> Result<Option<NodeId>, Bailout> {
        let constant = self.g.ty(mirror).as_object().and_then(|c| self.vm.mirror_klass(c));
        let mut no = vec![];
        let klass = match constant {
            Some(class) => self.class(class),
            None => {
                let Ok(field) = self.scope.pool.well_known_field("java/lang/Class", "klass") else { return Ok(None) };
                let class = self.vm.loaded_class("java/lang/Class").ok_or("no java.lang.Class")?;
                let alias = self.g.alias(Place::Field { class, offset: field.offset() as u32 });
                let offset = self.g.integer(Kind::Long, field.offset() as i64);
                let klass = self.load(Cell::Raw, alias, NONE, mirror, offset, Type::Raw(None));
                // Primitive types have none, and no instances.
                let none = self.g.con(Type::Raw(Some(0)));
                let is_class = self.condition(Op::Cmp(Kind::Raw), Test::Ne, klass, none);
                let (class, primitive) = self.branch(is_class, 1.0 - NEVER, UNKNOWN_COUNT);
                no.push(primitive);
                self.map.control = class;
                klass
            }
        };
        let (object, null) = if self.g.ty(obj).can_be_null() { self.split_null(obj) } else { (self.map.control, self.g.top) };
        no.push(null);
        let (memory, zero) = (self.map.memory, self.g.int(0));
        let mut exits: Vec<_> = no.into_iter().filter(|&c| self.is_reached(c)).map(|control| Exit { control, memory, value: zero }).collect();
        if self.is_reached(object) {
            let value = self.g.make(Op::IsInstance, &[object, obj, klass], Type::BOOL);
            exits.push(Exit { control: object, memory, value });
        }
        self.join(exits).map(Some)
    }

    /// LibraryCallKit::inline_unsafe_access and inline_unsafe_load_store
    fn unsafe_access(&mut self, access: UnsafeAccess, args: &[NodeId]) -> Result<Option<NodeId>, Bailout> {
        let cell = Cell::of(access.elem());
        let Some(place) = self.unsafe_place(args[1], args[2], cell) else { return Ok(None) };
        if self.is_stopped() { return Ok(Some(self.g.top)); }
        let UnsafePlace { base, offset, alias, is_anywhere } = place;
        let bit = |p: &mut Self, v| if cell == Cell::Bool { let one = p.g.int(1); p.g.math(Op::And(Kind::Int), Kind::Int, &[v, one]) } else { v };
        Ok(Some(match access {
            UnsafeAccess::Get { volatile, .. } => {
                let around = |bar| if volatile { Some(bar) } else { is_anywhere.then_some(Bar::Order) };
                if let Some(bar) = around(Bar::Before) { self.barrier(bar); }
                // A boolean can be any byte there.
                let from = if cell == Cell::Bool { Cell::Byte } else { cell };
                let v = self.load(from, alias, self.map.control, base, offset, from.ty());
                if let Some(bar) = around(Bar::After { is_store: false }) { self.barrier(bar); }
                if cell == Cell::Bool { let zero = self.g.int(0); self.condition(Op::Cmp(Kind::Int), Test::Ne, v, zero) } else { v }
            }
            UnsafeAccess::Put { volatile, .. } => {
                let around = |bar| if volatile { Some(bar) } else { is_anywhere.then_some(Bar::Order) };
                let value = bit(self, args[3]);
                if let Some(bar) = around(Bar::Before) { self.barrier(bar); }
                self.store(cell, alias, base, offset, value);
                if let Some(bar) = around(Bar::After { is_store: true }) { self.barrier(bar); }
                NONE
            }
            UnsafeAccess::CompareAndSet(_) => {
                let base = self.base_or_null(base);
                self.call_leaf(Callee::CompareAndSet(cell), &[base, offset, args[3], args[4]], Some(Type::BOOL))?
            }
            UnsafeAccess::GetAndUpdate(_, update) => {
                let base = self.base_or_null(base);
                self.call_leaf(Callee::GetAndUpdate(cell, update), &[base, offset, args[3]], Some(Type::any(cell.kind())))?
            }
        }))
    }
    fn base_or_null(&mut self, base: NodeId) -> NodeId { if base.is_some() { base } else { self.g.con(Type::NULL) } }

    /// LibraryCallKit::classify_unsafe_addr, make_unsafe_address and Compile::alias_type.
    /// None: the call stays.
    fn unsafe_place(&mut self, obj: NodeId, offset: NodeId, cell: Cell) -> Option<UnsafePlace> {
        let r = self.g.ty(obj).as_reference()?;
        // An address outside of the heap, where no references are.
        if !r.can_be_object { return (cell != Cell::Narrow).then_some(UnsafePlace { base: NONE, offset, alias: Alias::RAW, is_anywhere: false }); }

        // Unlike in HotSpot the static fields of a class aren't in its mirror.
        let known_offset = self.g.constant(offset);
        let has_fields = known_offset.is_some_and(|o| o < STATIC_FIELD_OFFSET_BASE);
        let (class, mirror) = (r.class(), self.vm.loaded_class("java/lang/Class")?);
        let is_no_mirror = class.is_some_and(|c| (c.has_parent() || c.is_array_klass) && !std::ptr::eq(c, mirror));
        if !has_fields && !is_no_mirror && !self.guard_against_static_field(obj, offset, mirror) { return None; }

        let anywhere = UnsafePlace { base: obj, offset, alias: Alias::RAW, is_anywhere: true };
        let Some(class) = class.filter(|_| !r.can_be_null) else { return Some(anywhere) };
        if class.is_array_klass {
            let element = Cell::of(class.array_elem);
            // One of the two is a mismatched access.
            if (element == Cell::Narrow) != (cell == Cell::Narrow) { return (cell != Cell::Narrow).then_some(anywhere); }
            return Some(UnsafePlace { alias: self.g.elements(element), is_anywhere: false, ..anywhere });
        }
        let field = known_offset.and_then(|o| class.field_layout_if_built()?.entries.iter().find(|e| e.field.offset() as i64 == o));
        let Some(field) = field.filter(|f| Cell::of(f.field.ty()) == cell) else { return Some(anywhere) };
        let declaring = self.vm.loaded_class(&field.declaring_class)?;
        let alias = self.g.alias(Place::Field { class: declaring, offset: field.field.offset() as u32 });
        Some(UnsafePlace { alias, is_anywhere: false, ..anywhere })
    }

    /// Go back to the interpreter for a static field. False: that happens too often.
    fn guard_against_static_field(&mut self, obj: NodeId, offset: NodeId, mirror: &ClassFile) -> bool {
        if self.traps_too_often(TrapReason::ClassCheck) { return false; }
        let base = self.g.integer(Kind::Long, STATIC_FIELD_OFFSET_BASE);
        let is_field = self.condition(Op::Cmp(Kind::Long), Test::Lt, offset, base);
        let (field, other) = self.branch(is_field, 0.9, UNKNOWN_COUNT);
        self.map.control = other;
        let (object, null) = if self.g.ty(obj).can_be_null() { self.split_null(obj) } else { (other, self.g.top) };
        let mut fine = self.join_paths(field, null);
        if self.is_reached(object) {
            // It is loaded where there is one.
            let known = self.g.make(Op::Cast(Kind::Ref), &[object, obj], Type::OBJECT);
            let (klass, class) = (self.g.make(Op::LoadKlass, &[NONE, known], Type::Raw(None)), self.class(mirror));
            self.map.control = object;
            let is_other = self.condition(Op::Cmp(Kind::Raw), Test::Ne, klass, class);
            let (yes, no) = self.branch(is_other, 1.0 - NEVER, UNKNOWN_COUNT);
            if self.is_reached(no) { self.trap(no, TrapReason::ClassCheck); }
            fine = self.join_paths(fine, yes);
        }
        self.map.control = fine;
        true
    }
}

#[cfg(target_arch = "x86_64")]
fn sort_function(elem: ElemType, is_partition: bool) -> Option<usize> { if is_partition { simd_sort::array_partition(elem) } else { simd_sort::array_sort(elem) } }
/// WebAssembly has no vectors of the size that it needs.
#[cfg(target_family = "wasm")]
fn sort_function(_elem: ElemType, _is_partition: bool) -> Option<usize> { None }
