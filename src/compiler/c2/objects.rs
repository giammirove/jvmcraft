//! The bytecodes that have to do with objects, and calls: share/opto/parse3.cpp,
//! parseHelper.cpp, doCall.cpp, and their part of graphKit.cpp.

use crate::runtime::jvm::link_resolver::FieldAccess;
use super::graph::*;
use super::memory::is_subtype;
use super::parse::{Exit, Map, Parser, Scope, NEVER, STATIC_FREQUENT, UNKNOWN_COUNT};
use super::types::{Kind, Reference, Type};
use crate::class_loader::class_file::ClassFile;
use crate::compiler::ci::call_site::{CallTarget, Linker};
use crate::compiler::ci::objects::FieldValue;
use crate::compiler::ci::signature::{BasicType, Signature};
use crate::compiler::ci::Ci;
use crate::compiler::ci::Unavailable::{self, Unresolved};
use crate::compiler::code::nmethod::{BoxCache, Resume};
use crate::compiler::dependencies::Dependency;
use crate::compiler::runtime::vm_calls::{TrapReason, VmCall};
use crate::compiler::Bailout;
use crate::runtime::types::{Slot, MAX_ARRAY_LENGTH};
use std::mem::offset_of;
use std::sync::atomic::Ordering;

const NONE: NodeId = NodeId::NONE;

/// An object of this class, or null.
pub(super) fn instance_of(class: &ClassFile, is_exact: bool) -> Reference {
    const ACC_FINAL: u16 = 0x10;
    let is_final = !class.is_array_klass && class.get_access_flags() & ACC_FINAL != 0;
    Reference { can_be_null: true, can_be_object: true, class, is_exact: is_exact || is_final, constant: 0 }
}
pub(super) fn not_null(r: Reference) -> Type { Type::Ref(Reference { can_be_null: false, ..r }) }

pub(super) fn object_type(vm: &Ci, address: usize) -> Type {
    let class = vm.klass_of(address).map_or(std::ptr::null(), |c| c as *const _);
    Type::Ref(Reference { can_be_null: false, can_be_object: true, class, is_exact: !class.is_null(), constant: address })
}
pub(super) fn type_of_known(vm: &Ci, value: &FieldValue, cell: Cell) -> Type {
    match value {
        FieldValue::Null => Type::NULL,
        FieldValue::Primitive(value) => Type::of_bits(cell.kind(), value.0),
        FieldValue::Object(object) => object_type(vm, object.address()),
    }
}

impl<'a> Parser<'a> {
    /// What a field, a parameter or a result with this descriptor can be. The verifier doesn't
    /// check interfaces, so they tell nothing.
    pub(super) fn declared_type(&self, descriptor: &str) -> Type { self.declared_type_in(&self.scope.pool, descriptor) }

    /// The same for a descriptor in another class.
    pub(super) fn declared_type_in(&self, pool: &crate::compiler::ci::constant_pool::ConstantPool<'a>, descriptor: &str) -> Type {
        let any = Type::any(Kind::Ref);
        let element = descriptor.trim_start_matches('[');
        let is_primitive = !element.starts_with('L');
        if !is_primitive {
            let name = element.trim_start_matches('L').trim_end_matches(';');
            if pool.class_by_name(name).is_none_or(|c| c.is_interface()) { return any; }
        }
        let name = if descriptor.starts_with('[') { descriptor } else { &element[1..element.len() - 1] };
        // Arrays of numbers have no subclasses.
        pool.class_by_name(name).map_or(any, |c| Type::Ref(instance_of(c, is_primitive && !descriptor.starts_with("[["))))
    }

    fn object_type(&self, address: usize) -> Type { object_type(self.vm, address) }
    pub(super) fn object(&mut self, address: usize) -> NodeId { let ty = self.object_type(address); self.g.con(ty) }
    pub(super) fn class(&mut self, class: *const ClassFile) -> NodeId { self.g.con(Type::Raw(Some(class as u64))) }

    /// Compile::too_many_traps
    pub(super) fn traps_too_often(&self, reason: TrapReason) -> bool {
        self.scope.method.compilation.data().is_some_and(|d| d.has_too_many_traps(self.scope.bci, reason))
    }

    /// GraphKit::builtin_throw: where a check fails, the interpreter throws. If that happens
    /// often, the code does.
    pub(super) fn fail(&mut self, control: NodeId, reason: TrapReason, throw: VmCall, args: &[NodeId]) -> Result<(), Bailout> {
        if !self.traps_too_often(reason) { self.trap(control, reason); return Ok(()); }
        let map = Map { control, ..self.map.clone() };
        let rest = std::mem::replace(&mut self.map, map);
        let result = self.throw_by(throw, args);
        self.map = rest;
        result
    }
    fn throw_by(&mut self, call: VmCall, args: &[NodeId]) -> Result<(), Bailout> {
        self.call(Call { returns: false, ..Call::new(Callee::Vm(call), args, Resume::Throw) }).map(|_| ())
    }

    /// GraphKit::null_check: the same value, which isn't null from here on.
    pub(super) fn null_check(&mut self, v: NodeId) -> Result<NodeId, Bailout> {
        if !self.g.ty(v).can_be_null() { return Ok(v); }
        let null = self.g.con(Type::NULL);
        let is_object = self.condition(Op::Cmp(Kind::Ref), Test::Ne, v, null);
        let (fine, otherwise) = self.branch(is_object, 1.0 - NEVER, UNKNOWN_COUNT);
        if self.is_reached(otherwise) { self.fail(otherwise, TrapReason::NullCheck, VmCall::ThrowNullPointer, &[])?; }
        self.map.control = fine;
        if !self.is_reached(fine) { return Ok(self.g.top); }
        Ok(self.cast_not_null(v))
    }
    /// GraphKit::cast_not_null
    pub(super) fn cast_not_null(&mut self, v: NodeId) -> NodeId {
        let Some(r) = self.g.ty(v).as_reference() else { return self.g.top };
        self.sharpen(v, not_null(Reference { can_be_object: true, ..r }))
    }
    /// More is known of a value from here on, and so of the locals that have it
    /// (GraphKit::replace_in_map).
    pub(super) fn sharpen(&mut self, v: NodeId, ty: Type) -> NodeId {
        let cast = self.g.make(Op::Cast(ty.kind().expect("a value")), &[self.map.control, v], ty);
        self.map.replace(v, cast);
        cast
    }

    pub(super) fn array_length(&mut self, array: NodeId) -> NodeId {
        if let Some(length) = self.g.ty(array).as_object().and_then(|c| self.vm.array_length(c)) { return self.g.int(length as i32); }
        self.g.make(Op::ArrayLength, &[NONE, array], Type::range(Kind::Int, 0, MAX_ARRAY_LENGTH as i64, 0))
    }

    /// Parse::array_addressing: the array, and the offset of the element.
    fn element(&mut self, array: NodeId, index: NodeId, cell: Cell) -> Result<Option<(NodeId, NodeId)>, Bailout> {
        let array = self.null_check(array)?;
        if self.is_stopped() { return Ok(None); }
        let length = self.array_length(array);
        // The same test as one that checked the index before it got a narrower type.
        let mut tested = index;
        while self.g.op(tested) == Op::Cast(Kind::Int) { tested = self.g.input(tested, 1); }
        let mut is_inside = self.condition(Op::CmpU(Kind::Int), Test::Lt, index, length);
        if !self.g.ty(is_inside).is_constant() { is_inside = self.condition(Op::CmpU(Kind::Int), Test::Lt, tested, length); }
        let (fine, otherwise) = self.branch(is_inside, 1.0 - NEVER, UNKNOWN_COUNT);
        if self.is_reached(otherwise) { self.fail(otherwise, TrapReason::RangeCheck, VmCall::ThrowRangeCheck, &[index, array])?; }
        self.map.control = fine;
        if self.is_stopped() { return Ok(None); }
        Ok(Some((array, self.g.element_offset(index, cell))))
    }

    pub(super) fn load(&mut self, cell: Cell, alias: Alias, control: NodeId, base: NodeId, offset: NodeId, ty: Type) -> NodeId {
        self.g.make(Op::Load(cell, alias), &[control, self.map.memory, base, offset], ty)
    }
    pub(super) fn store(&mut self, cell: Cell, alias: Alias, base: NodeId, offset: NodeId, value: NodeId) {
        let memory = self.g.memory_at(self.map.memory, alias);
        let store = self.g.make(Op::Store(cell, alias), &[self.map.control, memory, base, offset, value], Type::Memory(alias));
        self.map.memory = self.g.with_memory(self.map.memory, alias, store);
    }
    /// GraphKit::insert_mem_bar
    pub(super) fn barrier(&mut self, bar: Bar) {
        let bar = self.g.add(Op::MemBar(bar), &[self.map.control, self.map.memory], Type::Control);
        self.map.control = self.g.add(Op::Proj(Out::Control), &[bar], Type::Control);
        self.map.memory = self.g.add(Op::Proj(Out::Memory), &[bar], Type::Memory(Alias::ALL));
    }

    /// Parse::array_load
    pub(super) fn array_load(&mut self, cell: Cell) -> Result<(), Bailout> {
        let (index, array) = (self.pop()?, self.pop()?);
        let class = self.g.ty(array).as_reference().and_then(|r| r.class());
        let Some((array, offset)) = self.element(array, index, cell)? else { return Ok(()) };
        if let Some(value) = self.stable_element(array, index) { self.push_known(value, cell); return Ok(()); }
        let ty = match class.filter(|c| cell == Cell::Narrow && c.is_array_klass) {
            Some(c) => self.declared_type(&c.get_name()[1..]),
            None => cell.ty(),
        };
        // TypeAryPtr::cast_to_autobox_cache: it has no null.
        let cache = self.g.ty(array).as_reference().and_then(|r| r.constant()).and_then(|c| self.g.box_caches.iter().find(|b| b.array == c));
        // SAFETY: classes stay as long as the VM.
        let ty = cache.map_or(ty, |c| not_null(instance_of(unsafe { &*c.class }, false)));
        let alias = self.g.elements(cell);
        let v = self.load(cell, alias, self.map.control, array, offset, ty);
        self.push_typed(v, cell.kind());
        Ok(())
    }

    /// Parse::array_store and array_store_check
    pub(super) fn array_store(&mut self, cell: Cell) -> Result<(), Bailout> {
        let (mut value, index, array) = (self.pop()?, self.pop()?, self.pop()?);
        let Some((array, offset)) = self.element(array, index, cell)? else { return Ok(()) };
        if cell == Cell::Narrow { self.store_check(array, value)?; }
        if self.is_stopped() { return Ok(()); }
        if cell == Cell::Byte { value = self.mask_boolean(array, value); }
        let alias = self.g.elements(cell);
        self.store(cell, alias, array, offset, value);
        Ok(())
    }
    /// bastore is for arrays of booleans, too, which have 0 or 1 only.
    fn mask_boolean(&mut self, array: NodeId, value: NodeId) -> NodeId {
        let Some(booleans) = self.vm.loaded_class("[Z") else { return value };
        let int = Kind::Int;
        let (class, booleans) = (self.g.make(Op::LoadKlass, &[NONE, array], Type::Raw(None)), self.class(booleans));
        let is_boolean = self.condition(Op::Cmp(Kind::Raw), Test::Eq, class, booleans);
        let (all, others) = (self.g.int(0xff), self.g.int(0xfe));
        let cut = self.g.math(Op::Mul(int), int, &[is_boolean, others]);
        let mask = self.g.math(Op::Sub(int), int, &[all, cut]);
        self.g.math(Op::And(int), int, &[value, mask])
    }
    fn store_check(&mut self, array: NodeId, value: NodeId) -> Result<(), Bailout> {
        if self.g.ty(value) == Type::NULL { return Ok(()); }
        let (of, what) = (self.g.ty(array).as_reference(), self.g.ty(value).as_reference());
        let is_exact = of.is_some_and(|r| r.is_exact || self.is_of_declared_class(array, r));
        // Only of an exact class is it known what its elements can be.
        if let (Some(of), Some(what)) = (of.filter(|_| is_exact).and_then(|r| r.class()), what) {
            // SAFETY: null, or a class, which stays as long as the VM.
            let element = unsafe { of.element_klass.load(Ordering::Acquire).as_ref() };
            if element.zip(what.class()).and_then(|(e, c)| is_subtype(c, what.is_exact, e)) == Some(true) { return Ok(()); }
        }
        self.call(Call::new(Callee::StoreCheck, &[array, value], Resume::Throw)).map(|_| ())
    }

    /// MonomorphicArrayCheck: most arrays are of the class that is declared. Goes on where that is so.
    fn is_of_declared_class(&mut self, array: NodeId, r: Reference) -> bool {
        let Some(class) = r.class().filter(|c| c.is_array_klass) else { return false };
        if self.traps_too_often(TrapReason::ArrayCheck) { return false; }
        let (klass, declared) = (self.g.make(Op::LoadKlass, &[NONE, array], Type::Raw(None)), self.class(class));
        let is_same = self.condition(Op::Cmp(Kind::Raw), Test::Eq, klass, declared);
        let (same, other) = self.branch(is_same, 1.0 - NEVER, UNKNOWN_COUNT);
        if !self.is_reached(same) { return false; }
        if self.is_reached(other) { self.trap(other, TrapReason::ArrayCheck); }
        self.map.control = same;
        true
    }

    /// ciField::is_autobox_cache
    fn find_box_cache(&mut self, holder: &ClassFile, array: usize) {
        if !super::boxes::is_cache_holder(holder) || self.g.box_caches.iter().any(|c| c.array == array) { return; }
        if let Some((class, low)) = self.vm.first_boxed(array) { self.g.box_caches.push(BoxCache { array, class, low }); }
    }

    pub(super) fn get_static(&mut self, index: usize) -> Result<(), Unavailable> {
        let e = self.scope.pool.static_field(FieldAccess::GET_STATIC, index, self.scope.method)?;
        let holder = e.holder_class();
        let address = holder.static_field_addr(e.index as usize);
        let kind = Kind::of(BasicType::of_state(e.tos_state)).ok_or("field without a type")?;
        if self.scope.pool.is_constant_static(index, holder) && (kind != Kind::Ref || self.vm.is_embedded_at(address as usize)) {
            // SAFETY: the field is there as long as the VM.
            let value = Slot(unsafe { &*address }.load(Ordering::Acquire));
            let ty = match kind {
                Kind::Ref if value.as_ref() != 0 => {
                    self.find_box_cache(holder, address as usize);
                    let dimensions = self.scope.pool.stable_dimensions(index, holder);
                    if dimensions > 0 { self.g.stable_arrays.push((address as usize, dimensions)); }
                    self.object_type(address as usize)
                }
                _ => Type::of_bits(kind, value.0),
            };
            self.constant(ty);
            return Ok(());
        }
        let cell = static_cell(kind);
        let ty = if kind == Kind::Ref {
            let (_, _, descriptor) = self.scope.pool.holder.resolve_field_ref(index as u16).map_err(|_| Unresolved)?;
            self.declared_type(&descriptor)
        } else { cell.ty() };
        let (alias, at) = (self.g.alias(Place::Static(address as usize)), self.g.integer(Kind::Long, address as i64));
        if e.is_volatile { self.barrier(Bar::Before); }
        let v = self.load(cell, alias, if e.is_volatile { self.map.control } else { NONE }, NONE, at, ty);
        if e.is_volatile { self.barrier(Bar::After { is_store: false }); }
        self.push_typed(v, kind);
        Ok(())
    }
    pub(super) fn put_static(&mut self, index: usize) -> Result<(), Unavailable> {
        let e = self.scope.pool.static_field(FieldAccess::PUT_STATIC, index, self.scope.method)?;
        let holder = e.holder_class();
        let address = holder.static_field_addr(e.index as usize) as usize;
        let kind = Kind::of(BasicType::of_state(e.tos_state)).ok_or("field without a type")?;
        let value = self.pop()?;
        let (alias, at) = (self.g.alias(Place::Static(address)), self.g.integer(Kind::Long, address as i64));
        if e.is_volatile { self.barrier(Bar::Before); }
        self.store(static_cell(kind), alias, NONE, at, value);
        if kind == Kind::Ref {
            let (flag, one) = (self.g.integer(Kind::Long, holder.modified_oops.as_ptr() as i64), self.g.int(1));
            self.store(Cell::Byte, Alias::RAW, NONE, flag, one);
        }
        if e.is_volatile { self.barrier(Bar::After { is_store: true }); }
        Ok(())
    }

    /// Where an instance field is: its alias, and its offset.
    fn field(&mut self, index: usize) -> Result<(Alias, NodeId, &'a str), Unavailable> {
        let entry = self.scope.pool.field_entry(index)?;
        let class = self.vm.loaded_class(&entry.declaring_class).ok_or(Unresolved)?;
        let offset = entry.field.offset();
        Ok((self.g.alias(Place::Field { class, offset: offset as u32 }), self.g.integer(Kind::Long, offset as i64), &entry.descriptor))
    }

    fn push_known(&mut self, value: FieldValue, cell: Cell) {
        let ty = type_of_known(self.vm, &value, cell);
        if let FieldValue::Object(object) = value { self.objects.push(object); }
        self.constant(ty);
    }
    /// Type::make_constant_from_array_element. None: it isn't known, or 0.
    fn stable_element(&mut self, array: NodeId, index: NodeId) -> Option<FieldValue> {
        let array = self.g.ty(array).as_object()?;
        let &(_, dimensions) = self.g.stable_arrays.iter().find(|a| a.0 == array)?;
        let value = self.vm.array_element(array, usize::try_from(self.g.constant(index)?).ok()?).filter(|v| !v.is_default())?;
        if let FieldValue::Object(element) = &value { if dimensions > 1 { self.g.stable_arrays.push((element.address(), dimensions - 1)); } }
        Some(value)
    }

    /// Parse::do_get_xxx
    pub(super) fn get_field(&mut self, index: usize) -> Result<(), Unavailable> {
        let e = self.scope.pool.field(FieldAccess::GET_FIELD, index, self.scope.method)?;
        let (alias, offset, descriptor) = self.field(index)?;
        let cell = Cell::of(e.field.ty());
        let obj = self.pop()?;
        let constant = match self.g.ty(obj).as_object() {
            Some(site) if self.scope.pool.is_call_site_target(index) => self.vm.call_site_target(site, e.field).map(|(target, dependency)| {
                self.depend_on(dependency);
                FieldValue::Object(target)
            }),
            Some(object) => self.scope.pool.constant_field(index, object).map(|(value, dimensions)| {
                if let FieldValue::Object(array) = &value { if dimensions > 0 { self.g.stable_arrays.push((array.address(), dimensions)); } }
                value
            }),
            None => None,
        };
        if let Some(value) = constant { self.push_known(value, cell); return Ok(()); }
        let obj = self.null_check(obj)?;
        if self.is_stopped() { return Ok(()); }
        let ty = if cell == Cell::Narrow { self.declared_type(descriptor) } else { cell.ty() };
        if e.is_volatile { self.barrier(Bar::Before); }
        let v = self.load(cell, alias, if e.is_volatile { self.map.control } else { NONE }, obj, offset, ty);
        if e.is_volatile { self.barrier(Bar::After { is_store: false }); }
        self.push_typed(v, cell.kind());
        Ok(())
    }
    /// Parse::do_put_xxx
    pub(super) fn put_field(&mut self, index: usize) -> Result<(), Unavailable> {
        let e = self.scope.pool.field(FieldAccess::PUT_FIELD, index, self.scope.method)?;
        let (alias, offset, _) = self.field(index)?;
        let cell = Cell::of(e.field.ty());
        let (mut value, obj) = (self.pop()?, self.pop()?);
        let obj = self.null_check(obj)?;
        if self.is_stopped() { return Ok(()); }
        if cell == Cell::Bool { let one = self.g.int(1); value = self.g.math(Op::And(Kind::Int), Kind::Int, &[value, one]); }
        if e.is_volatile { self.barrier(Bar::Before); }
        self.store(cell, alias, obj, offset, value);
        if e.is_volatile { self.barrier(Bar::After { is_store: true }); }
        Ok(())
    }

    /// GraphKit::gen_subtype_check: whether `obj`, which isn't null, is an instance.
    pub(super) fn is_instance(&mut self, obj: NodeId, class: &ClassFile) -> NodeId {
        let known = self.class(class);
        // Compile::SSC_easy_test
        if instance_of(class, false).is_exact {
            let klass = self.g.make(Op::LoadKlass, &[NONE, obj], Type::Raw(None));
            return self.condition(Op::Cmp(Kind::Raw), Test::Eq, klass, known);
        }
        self.g.make(Op::IsInstance, &[NONE, obj, known], Type::BOOL)
    }
    /// GraphKit::seems_never_null, for the type check in progress.
    fn seems_never_null(&self) -> bool {
        if self.is_type_flow || self.traps_too_often(TrapReason::NullSeen) { return false; }
        !self.profile_here().is_some_and(|p| p.null_seen())
    }
    /// The same as `not_null_object`, for a type check. Null goes back to the interpreter if it
    /// never came.
    fn object_to_check(&mut self, obj: NodeId, r: Reference) -> (NodeId, NodeId) {
        let (object, mut null) = self.not_null_object(obj, r);
        if self.is_reached(null) && !self.is_stopped() && self.seems_never_null() {
            self.trap(null, TrapReason::NullSeen);
            null = self.g.top;
        }
        if !self.is_reached(null) && !self.is_stopped() { self.map.replace(obj, object); }
        (object, null)
    }
    /// Goes on where `obj` isn't null, as what it is there. Also gives the way where it is null.
    fn not_null_object(&mut self, obj: NodeId, r: Reference) -> (NodeId, NodeId) {
        if !r.can_be_null { return (obj, self.g.top); }
        let (object, null) = self.split_null(obj);
        self.map.control = object;
        if !self.is_reached(object) { return (self.g.top, null); }
        (self.g.make(Op::Cast(Kind::Ref), &[object, obj], not_null(r)), null)
    }
    /// GraphKit::null_check_oop: where it isn't null, and where it is.
    pub(super) fn split_null(&mut self, obj: NodeId) -> (NodeId, NodeId) {
        let null = self.g.con(Type::NULL);
        let is_object = self.condition(Op::Cmp(Kind::Ref), Test::Ne, obj, null);
        self.branch(is_object, 0.9, UNKNOWN_COUNT)
    }

    /// What isn't loaded has no instances: the value can only be null
    /// (GraphKit::null_assert).
    fn null_assert(&mut self, obj: NodeId) {
        let (object, null) = self.split_null(obj);
        if self.is_reached(object) { self.trap(object, TrapReason::NullAssert); }
        self.map.control = null;
    }

    /// Parse::check_interpreter_type: an object of another class goes back to the interpreter.
    pub(super) fn check_interpreter_type(&mut self, obj: NodeId, class: &ClassFile) -> NodeId {
        let r = self.g.ty(obj).as_reference().expect("a reference");
        let (object, null) = self.not_null_object(obj, r);
        let mut fine = self.map.control;
        if self.is_reached(fine) {
            let is = self.is_instance(object, class);
            let otherwise;
            (fine, otherwise) = self.branch(is, 1.0 - NEVER, UNKNOWN_COUNT);
            if self.is_reached(otherwise) { self.trap(otherwise, TrapReason::ClassCheck); }
        }
        self.map.control = self.join_paths(fine, null);
        self.g.make(Op::Cast(Kind::Ref), &[self.map.control, obj], Type::Ref(instance_of(class, false)))
    }

    /// GraphKit::gen_checkcast
    pub(super) fn check_cast(&mut self, index: usize) -> Result<(), Unavailable> {
        let class = self.scope.pool.klass(index);
        let obj = self.pop()?;
        if matches!(class, Err(Unresolved)) { self.null_assert(obj); self.constant(Type::NULL); return Ok(()); }
        let class = class?;
        let Some(r) = self.g.ty(obj).as_reference() else { return Err("a checkcast of no reference".into()) };
        let is_known = !r.can_be_object || r.class().and_then(|c| is_subtype(c, r.is_exact, class)) == Some(true)
            || r.constant().is_some_and(|o| self.vm.is_instance(o, class));
        if is_known { self.map.stack.push(obj); return Ok(()); }

        let (object, null) = self.object_to_check(obj, r);
        let mut fine = self.map.control;
        let mut known = self.g.top;
        if self.is_reached(fine) {
            let is = self.is_instance(object, class);
            let otherwise;
            (fine, otherwise) = self.branch(is, 1.0 - NEVER, UNKNOWN_COUNT);
            let klass = self.class(class);
            if self.is_reached(otherwise) { self.fail(otherwise, TrapReason::ClassCheck, VmCall::CheckCast, &[klass, obj])?; }
            // The verifier doesn't check interfaces, so types don't tell them.
            if self.is_reached(fine) { known = if class.is_interface() { object } else { self.g.make(Op::Cast(Kind::Ref), &[fine, object], not_null(instance_of(class, false))) }; }
        }
        self.map.control = self.join_paths(fine, null);
        if self.is_stopped() { return Ok(()); }
        if self.is_reached(null) {
            let nothing = self.g.con(Type::NULL);
            known = if self.is_reached(fine) {
                let ty = self.g.ty(known).meet(Type::NULL);
                self.g.make(Op::Phi, &[self.map.control, known, nothing], ty)
            } else { nothing };
        }
        self.map.replace(obj, known);
        self.map.stack.push(known);
        Ok(())
    }
    /// Without values that differ.
    pub(super) fn join_paths(&mut self, x: NodeId, y: NodeId) -> NodeId {
        match (self.is_reached(x), self.is_reached(y)) {
            (true, true) => self.g.add(Op::Region, &[NONE, x, y], Type::Control),
            (true, false) => x,
            _ => y,
        }
    }

    /// GraphKit::gen_instanceof
    pub(super) fn instance_of(&mut self, index: usize) -> Result<(), Unavailable> {
        let class = self.scope.pool.klass(index);
        let obj = self.pop()?;
        if matches!(class, Err(Unresolved)) { self.null_assert(obj); self.constant(Type::int(0)); return Ok(()); }
        let class = class?;
        let Some(r) = self.g.ty(obj).as_reference() else { return Err("an instanceof of no reference".into()) };
        if !r.can_be_object { self.constant(Type::int(0)); return Ok(()); }
        let (object, null) = self.object_to_check(obj, r);
        let (mut yes, mut no) = (self.g.top, self.g.top);
        if !self.is_stopped() {
            let is = self.is_instance(object, class);
            (yes, no) = self.branch(is, STATIC_FREQUENT, UNKNOWN_COUNT);
        }
        // A test of the result goes away with these constants (split_if).
        let (memory, one, zero) = (self.map.memory, self.g.int(1), self.g.int(0));
        let exits = [(yes, one), (no, zero), (null, zero)].into_iter().filter(|&(c, _)| self.is_reached(c)).map(|(control, value)| Exit { control, memory, value }).collect();
        let v = self.join(exits)?;
        self.push_typed(v, Kind::Int);
        Ok(())
    }

    pub(super) fn can_allocate(&self, class: &ClassFile) -> bool {
        self.vm.is_initialized(class) && !class.is_interface() && !class.is_abstract_class() && !class.is_array_klass && class.size_if_known().is_some()
    }
    pub(super) fn new_instance(&mut self, index: usize) -> Result<(), Unavailable> {
        let class = self.scope.pool.klass(index)?;
        if !self.can_allocate(class) { return Err(Unresolved); }
        self.allocate(Callee::NewInstance(class), &[], not_null(instance_of(class, true)))
    }
    pub(super) fn new_array(&mut self, class: &'a ClassFile) -> Result<(), Unavailable> {
        let length = self.pop()?;
        self.allocate(Callee::NewArray { class, is_zeroed: true }, &[length], not_null(instance_of(class, true)))
    }
    pub(super) fn new_multi_array(&mut self, index: usize, rank: usize) -> Result<(), Unavailable> {
        let class = self.scope.pool.klass(index)?;
        let mut args = vec![self.class(class), self.g.integer(Kind::Long, rank as i64)];
        let lengths = self.pop_all(rank)?;
        args.extend(lengths);
        self.allocate(Callee::Vm(VmCall::NewMultiArray), &args, not_null(instance_of(class, true)))
    }
    fn allocate(&mut self, callee: Callee, args: &[NodeId], ty: Type) -> Result<(), Unavailable> {
        let v = self.allocation(callee, args, ty)?;
        self.push_typed(v, Kind::Ref);
        Ok(())
    }
    pub(super) fn allocation(&mut self, callee: Callee, args: &[NodeId], ty: Type) -> Result<NodeId, Bailout> {
        self.call(Call { result: Some(ty), ..Call::new(callee, args, Resume::After { result: BasicType::Object, in_vm_result: true }) })
    }

    /// Parse::call_register_finalizer
    pub(super) fn register_finalizer(&mut self) -> Result<(), Bailout> {
        let receiver = self.map.locals[0];
        let known = self.g.ty(receiver).as_reference();
        if let Some(class) = known.and_then(|r| r.class()) {
            if known.is_some_and(|r| r.is_exact) {
                if !class.has_finalizer() { return Ok(()); }
            } else if let Some(dependency) = Dependency::no_finalizable_subclasses(class) {
                self.depend_on(dependency);
                return Ok(());
            }
        }
        let klass = self.g.make(Op::LoadKlass, &[NONE, receiver], Type::Raw(None));
        let offset = self.g.integer(Kind::Long, offset_of!(ClassFile, has_finalizer) as i64);
        let flag = self.load(Cell::Bool, Alias::RAW, NONE, klass, offset, Type::BOOL);
        let zero = self.g.int(0);
        let is_set = self.condition(Op::Cmp(Kind::Int), Test::Ne, flag, zero);
        let (with, without) = self.branch(is_set, NEVER, UNKNOWN_COUNT);
        let mut exits = vec![];
        if self.is_reached(without) { exits.push(Exit { control: without, memory: self.map.memory, value: NONE }); }
        self.map.control = with;
        if !self.is_stopped() {
            self.call(Call::new(Callee::Vm(VmCall::RegisterFinalizer), &[receiver], Resume::Return))?;
            if !self.is_stopped() { exits.push(Exit { control: self.map.control, memory: self.map.memory, value: NONE }); }
        }
        self.join(exits).map(|_| ())
    }

    /// Parse::do_monitor_enter
    pub(super) fn monitor(&mut self, is_enter: bool) -> Result<(), Bailout> {
        let obj = self.pop()?;
        if is_enter {
            let obj = self.null_check(obj)?;
            if self.is_stopped() { return Ok(()); }
            self.lock_or_unlock(Callee::MonitorEnter, obj, Resume::After { result: BasicType::Void, in_vm_result: true })?;
            self.map.monitors.push(obj);
            return Ok(());
        }
        // As they are balanced it is that one.
        let obj = self.map.monitors.pop().ok_or("monitorexit without a monitor")?;
        self.lock_or_unlock(Callee::MonitorExit, obj, Resume::Throw)
    }
    /// GraphKit::shared_lock and shared_unlock. Neither throws an exception.
    fn lock_or_unlock(&mut self, callee: Callee, object: NodeId, resume: Resume) -> Result<(), Bailout> {
        self.call(Call { throws: false, ..Call::new(callee, &[object], resume) }).map(|_| ())
    }
    /// At the start of a synchronized method: Parse::do_method_entry and GraphKit::shared_lock.
    pub(super) fn lock_method(&mut self) -> Result<(), Bailout> {
        let object = if self.scope.method.is_static() {
            let mirror = &self.scope.pool.holder.java_mirror;
            if mirror.load(Ordering::Acquire) == 0 { return Err("class without a mirror"); }
            self.object(mirror.as_ptr() as usize)
        } else {
            self.map.locals[0]
        };
        self.scope.lock = Some(object);
        // Then the interpreter begins with the first bytecode.
        self.lock_or_unlock(Callee::MonitorEnter, object, Resume::Reexecute)
    }
    /// Before it returns.
    pub(super) fn unlock_method(&mut self) -> Result<(), Bailout> {
        let Some(object) = self.scope.lock else { return Ok(()) };
        self.lock_or_unlock(Callee::MonitorExit, object, Resume::Throw)
    }

    /// Parse::do_athrow, with catch_inline_exceptions: to the handler, if it is one of these
    /// methods'. Without one, or if a method on the way has to be unlocked, or a class isn't
    /// loaded yet, the runtime goes on.
    pub(super) fn throw(&mut self) -> Result<(), Bailout> {
        let exception = self.pop()?;
        let exception = self.null_check(exception)?;
        if self.is_stopped() { return Ok(()); }
        let Some(handlers) = self.handlers_for(exception) else { return self.throw_by(VmCall::Throw, &[exception]) };
        for (depth, bci, class) in handlers {
            let (is, otherwise) = match class {
                None => (self.map.control, self.g.top),
                Some(class) => { let is = self.is_instance(exception, class); self.branch(is, 0.5, UNKNOWN_COUNT) }
            };
            self.go_to_handler(depth, is, self.map.memory, exception, bci)?;
            self.map.control = otherwise;
            if self.is_stopped() { return Ok(()); }
        }
        self.throw_by(VmCall::Throw, &[exception])
    }
    /// The handlers that an exception can go to, up to one that surely takes it: how many methods
    /// it leaves, the bci, and the class to test for. None: see `throw`.
    fn handlers_for(&self, exception: NodeId) -> Option<Vec<(usize, usize, Option<&'a ClassFile>)>> {
        let thrown = self.g.ty(exception).as_reference()?;
        let mut found = vec![];
        for (depth, scope) in std::iter::once(&self.scope).chain(self.callers.iter().rev().map(|c| &c.scope)).enumerate() {
            for (bci, catch_type) in scope.handlers.covering_with_types(scope.bci) {
                let class = match catch_type { None => None, Some(name) => Some(scope.pool.class_by_name(name)?) };
                match class.map_or(Some(true), |c| is_subtype(thrown.class()?, thrown.is_exact, c)) {
                    Some(true) => { found.push((depth, bci, None)); return Some(found); }
                    Some(false) => {}
                    None => found.push((depth, bci, class)),
                }
            }
            if scope.lock.is_some() { return None; }
        }
        (!found.is_empty()).then_some(found)
    }

    pub(super) fn depend_on(&mut self, dependency: Dependency) {
        if !self.dependencies.contains(&dependency) { self.dependencies.push(dependency); }
    }

    /// Parse::do_call
    pub(super) fn invoke(&mut self, op: u8, index: usize) -> Result<(), Unavailable> {
        let site = self.scope.pool.call_site(op, index)?;
        let mut args = self.pop_all_typed(&site.signature.params)?;
        if let Some(address) = site.appendix {
            let appendix = self.object(address);
            args.push(appendix);
        }
        let (mut target, mut has_receiver, mut dependency) = (site.target, site.has_receiver, site.dependency);
        if let Some((known, d)) = self.method_handle_target(target, site.signature.result, &args) {
            has_receiver = matches!(target, CallTarget::LinkTo { linker, .. } if linker != Linker::Static);
            if matches!(target, CallTarget::LinkTo { .. }) { args.pop(); }
            (target, dependency) = (known, d);
        }
        let selects = |t: CallTarget| matches!(t, CallTarget::LinkTo { linker, .. } if linker != Linker::Static);
        if has_receiver || selects(target) { args[0] = self.null_check(args[0])?; }
        if self.is_stopped() { return Ok(()); }
        // SAFETY: classes stay as long as the VM.
        if let Some(interface) = site.receiver_constraint { self.check_receiver(args[0], unsafe { &*interface }); }
        if self.is_stopped() { return Ok(()); }
        if let Some(d) = dependency { self.depend_on(d); }
        let result = site.signature.result;
        let v = self.call_target(target, args, result)?;
        if self.is_stopped() { return Ok(()); }
        if let Some(kind) = Kind::of(result) { self.push_typed(v, kind); }
        Ok(())
    }

    /// The check of `receiver_constraint` in Parse::do_call.
    fn check_receiver(&mut self, receiver: NodeId, interface: &ClassFile) {
        let known = self.g.ty(receiver).as_reference().and_then(|r| is_subtype(r.class()?, r.is_exact, interface));
        if known == Some(true) { return; }
        let is = self.is_instance(receiver, interface);
        let (fine, otherwise) = self.branch(is, 1.0 - NEVER, UNKNOWN_COUNT);
        if self.is_reached(otherwise) { self.trap(otherwise, TrapReason::ReceiverConstraint); }
        self.map.control = fine;
    }

    /// CallGenerator::for_method_handle_inline: what a call through a MethodHandle or a
    /// MemberName calls, if that is a constant. A MemberName isn't an argument then.
    fn method_handle_target(&self, target: CallTarget, result: BasicType, args: &[NodeId]) -> Option<(CallTarget, Option<Dependency>)> {
        let known_object = |v: NodeId| self.g.ty(v).as_object();
        let (method, known, args) = match target {
            CallTarget::InvokeBasic { form, vmentry, vmtarget } => {
                let method = self.vm.vmtarget(known_object(args[0])?, &[form, vmentry], vmtarget)?;
                (method, (CallTarget::Method(method), None), args)
            }
            CallTarget::LinkTo { linker, vmtarget, .. } => {
                let (&member, args) = args.split_last()?;
                let method = self.vm.vmtarget(known_object(member)?, &[], vmtarget)?;
                let known = match linker {
                    Linker::Static | Linker::Special => (CallTarget::Method(method), None),
                    Linker::Virtual | Linker::Interface => self.scope.pool.selected_target(method).ok()?,
                };
                (method, known, args)
            }
            _ => return None,
        };
        // ciMethod::is_consistent_info. The result can be ignored.
        let expected = Signature::of(method);
        let is_consistent = expected.params.iter().map(|&t| Kind::of(t)).eq(args.iter().map(|&v| self.g.ty(v).kind()))
            && (expected.result == result || result == BasicType::Void);
        is_consistent.then_some(known)
    }

    /// GraphKit::set_edges_for_java_call, set_results_for_java_call and
    /// Parse::catch_call_exceptions. The value of the result, or top.
    pub(super) fn call(&mut self, call: Call) -> Result<NodeId, Bailout> {
        let mut ins = vec![self.map.control, self.map.memory];
        ins.extend(call.args);
        let args = 2..ins.len();
        let stack = if call.resume == Resume::Reexecute { self.scope.stack_before.clone() } else { self.map.stack.clone() };
        // Of this method, and of those that it is inlined in.
        let covering = |s: &Scope| s.handlers.covering(s.bci);
        let scopes = std::iter::once(&self.scope).chain(self.callers.iter().rev().map(|c| &c.scope)).filter(|_| call.throws);
        let handlers: Vec<(usize, usize)> = scopes.enumerate().flat_map(|(i, s)| covering(s).into_iter().map(move |bci| (i, bci))).collect();
        let state = self.add_state(&mut ins, &stack, call.resume, !handlers.is_empty());
        let n = self.g.add(Op::Call, &ins, Type::Control);
        let data = CallData { callee: call.callee, args, state, handlers: handlers.clone(), returns: call.returns };
        self.g.nodes[n.idx()].extra = Extra::Call(Box::new(data));
        let root = self.g.root;
        self.g.add_input(root, n);
        let ways = self.g.node(n).call().ways_to_handlers();
        for (i, (depth, bci)) in handlers.into_iter().take(ways).enumerate() {
            let control = self.g.add(Op::Proj(Out::Handler(i as u32)), &[n], Type::Control);
            let memory = self.g.add(Op::Proj(Out::HandlerMemory(i as u32)), &[n], Type::Memory(Alias::ALL));
            let exception = self.g.add(Op::CaughtException, &[control], Type::OBJECT);
            self.go_to_handler(depth, control, memory, exception, bci)?;
        }
        if !call.returns { self.map.control = self.g.top; return Ok(self.g.top); }
        self.map.control = self.g.add(Op::Proj(Out::Control), &[n], Type::Control);
        self.map.memory = self.g.add(Op::Proj(Out::Memory), &[n], Type::Memory(Alias::ALL));
        Ok(call.result.map_or(self.g.top, |ty| self.g.add(Op::Proj(Out::Value), &[n], ty)))
    }

    /// Of a method. The result has this type.
    pub(super) fn call_java(&mut self, target: CallTarget, args: &[NodeId], result: Option<Type>, resume: Resume) -> Result<NodeId, Bailout> {
        self.call(Call { result, ..Call::new(Callee::Java(target), args, resume) })
    }

    fn go_to_handler(&mut self, depth: usize, control: NodeId, memory: NodeId, exception: NodeId, bci: usize) -> Result<(), Bailout> {
        let Map { locals, monitors, .. } = if depth == 0 { &self.map } else { &self.callers[self.callers.len() - depth].map };
        let map = Map { control, memory, locals: locals.clone(), stack: vec![exception], monitors: monitors.clone() };
        self.jump_out(depth, map, bci)
    }

    /// Parse::do_ldc
    pub(super) fn load_constant(&mut self, index: usize) -> Result<(), Unavailable> {
        let holder = self.scope.pool.holder;
        let bits = holder.constant_pool.values[index];
        let kind = match holder.constant_pool.tags[index] {
            3 => Kind::Int,
            4 => Kind::Float,
            5 => Kind::Long,
            6 => Kind::Double,
            tag => {
                let address = if tag == 7 { self.scope.pool.klass(index)?.java_mirror.as_ptr() as *const u64 } else { self.scope.pool.resolved_reference(index)? };
                // SAFETY: it stays, and no other thread changes it back to null.
                let is_null = unsafe { address.read_volatile() } == 0;
                // A dynamic constant can be null.
                if is_null && tag == 7 { return Err(Unresolved); }
                let ty = if is_null { Type::NULL } else { self.object_type(address as usize) };
                self.constant(ty);
                return Ok(());
            }
        };
        self.constant(Type::of_bits(kind, bits));
        Ok(())
    }

    /// Of an array of numbers: `newarray` has their code.
    pub(super) fn array_class_of(&self, code: u8) -> Result<&'a ClassFile, Unavailable> {
        let name = *["[Z", "[C", "[F", "[D", "[B", "[S", "[I", "[J"].get((code as usize).wrapping_sub(4)).ok_or("newarray of no type")?;
        self.vm.loaded_class(name).ok_or(Unresolved)
    }

    /// Whether two references are the same, if both are constants.
    pub(super) fn compare_objects(&self, x: NodeId, y: NodeId) -> Option<bool> {
        let object = |v: NodeId| self.g.ty(v).as_object();
        Some(self.vm.is_same_object(object(x)?, Some(object(y)?)))
    }
}

/// Static fields have a slot each, and references there aren't compressed.
fn static_cell(kind: Kind) -> Cell {
    match kind { Kind::Int => Cell::Int, Kind::Float => Cell::Float, Kind::Long => Cell::Long, Kind::Double => Cell::Double, _ => Cell::Wide }
}

/// Of a call that is to be made.
pub(super) struct Call<'b> {
    callee: Callee,
    args: &'b [NodeId],
    resume: Resume,
    result: Option<Type>,
    returns: bool,
    throws: bool,
}

impl<'b> Call<'b> {
    pub(super) fn new(callee: Callee, args: &'b [NodeId], resume: Resume) -> Self { Call { callee, args, resume, result: None, returns: true, throws: true } }
    pub(super) fn with_result(self, ty: Type) -> Self { Call { result: Some(ty), ..self } }
}
