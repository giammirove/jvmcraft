//! The rules of nodes that have to do with memory (share/opto/memnode.cpp, and those of
//! cfgnode.cpp for phis of memory).

use super::graph::{Alias, Callee, Cell, Extra, Graph, NodeId, Op, Out, Test};
use super::loops::is_pinned;
use super::types::{Kind, Reference, Type};
use crate::class_loader::class_file::{ClassFile, PRIMARY_SUPER_LIMIT};
use crate::compiler::dependencies::is_subclass;
use fxhash::FxHashMap as HashMap;

const NONE: NodeId = NodeId::NONE;

/// Inputs of a load and a store.
pub(super) const CONTROL: usize = 0;
pub(super) const MEMORY: usize = 1;
pub(super) const BASE: usize = 2;
pub(super) const OFFSET: usize = 3;
pub(super) const VALUE: usize = 4;

/// So many stores to other places a load looks behind (find_previous_store).
const MOST_STORES: usize = 50;

/// SAFETY of the dereference: compiled code only knows addresses of classes, which stay.
fn class_at(address: u64) -> Option<&'static ClassFile> { unsafe { (address as *const ClassFile).as_ref() } }

/// Whether objects of `sub`, or of its subclasses unless it `is_exact`, are instances of `of`
/// (Compile::static_subtype_check).
pub(super) fn is_subtype(sub: &ClassFile, is_exact: bool, of: &ClassFile) -> Option<bool> {
    if std::ptr::eq(sub, of) { return Some(true); }
    if !of.is_interface() && !of.has_parent() { return Some(true); }
    // Arrays and interfaces are left to the check itself.
    let is_plain = |c: &ClassFile| !c.is_interface() && !c.is_array_klass && c.hierarchy.has_joined();
    if !is_plain(sub) || !is_plain(of) { return None; }
    if is_subclass(sub, of) { return Some(true); }
    (is_exact || !is_subclass(of, sub)).then_some(false)
}

impl Graph {
    /// Node::Value for these nodes, whose inputs have values.
    pub(super) fn memory_value(&self, n: NodeId) -> Type {
        let node = self.node(n);
        let input = |i: usize| self.ty(self.input(n, i));
        match node.op {
            Op::LoadKlass => match input(1).as_reference() {
                Some(Reference { is_exact: true, class, .. }) => Type::Raw(Some(class as u64)),
                _ => node.declared,
            },
            Op::IsInstance => {
                let Type::Raw(Some(of)) = input(2) else { return node.declared };
                let known = input(1).as_reference().and_then(|r| is_subtype(r.class()?, r.is_exact, class_at(of)?));
                known.map_or(node.declared, |is| Type::int(is as i32))
            }
            _ => node.declared,
        }
    }

    /// PhaseMacroExpand::expand_subtypecheck_node, where Phase::gen_subtype_check needs no more than
    /// the class at the depth of the other. Until then it is one node, which is easier to know about.
    pub(super) fn expand_subtype_check(&mut self, n: NodeId) -> Option<NodeId> {
        if !self.is_past_loops { return None; }
        let (object, of) = (self.input(n, 1), self.input(n, 2));
        let Type::Raw(Some(class)) = self.ty(of) else { return None };
        // Not for interfaces, and classes that are too deep. What has instances knows its own.
        let depth = class_at(class).filter(|c| !c.is_array_klass)?.super_depth_if_built().filter(|&d| (d as usize) < PRIMARY_SUPER_LIMIT)?;
        // An array doesn't.
        if depth == 0 { return None; }
        let klass = self.make(Op::LoadKlass, &[NONE, object], Type::Raw(None));
        let at_depth = self.make(Op::LoadSuper(depth), &[NONE, klass], Type::Raw(None));
        let cmp = self.make(Op::Cmp(Kind::Raw), &[NONE, at_depth, of], Type::CC);
        Some(self.make(Op::Bool(Test::Eq), &[NONE, cmp], Type::BOOL))
    }

    /// AddPNode::Ideal_base_and_offset, without the base: a node, or none, and a constant.
    pub(super) fn split_offset(&self, offset: NodeId) -> (NodeId, i64) {
        if let Some(c) = self.constant(offset) { return (NONE, c); }
        match self.op(offset) {
            Op::Add(Kind::Long) => match self.constant(self.input(offset, 2)) {
                Some(c) => (self.input(offset, 1), c),
                None => (offset, 0),
            },
            _ => (offset, 0),
        }
    }

    fn is_same_place(&self, x: NodeId, y: NodeId) -> bool {
        self.input(x, BASE) == self.input(y, BASE) && self.input(x, OFFSET) == self.input(y, OFFSET)
    }
    /// Whether two accesses can't overlap: of different objects, or places in the same one.
    fn is_apart(&self, x: NodeId, y: NodeId) -> bool {
        let size = |n: NodeId| match self.op(n) { Op::Load(cell, _) | Op::Store(cell, _) => 1i64 << cell.log2_size(), _ => i64::MAX };
        let (x_base, y_base) = (self.input(x, BASE), self.input(y, BASE));
        if x_base != y_base {
            let allocation = |base: NodeId| if base.is_some() { self.allocation_of(self.uncast(base)) } else { None };
            return allocation(x_base).is_some_and(|a| self.is_not_from(y, a)) || allocation(y_base).is_some_and(|a| self.is_not_from(x, a));
        }
        let ((a, x_at), (b, y_at)) = (self.split_offset(self.input(x, OFFSET)), self.split_offset(self.input(y, OFFSET)));
        a == b && (x_at + size(x) <= y_at || y_at + size(y) <= x_at)
    }

    /// Whether this is the memory behind a leaf call that has only read it.
    fn is_behind_reads(&self, memory: NodeId) -> bool { matches!(&self.node(self.input(memory, 0)).extra, Extra::Call(data) if data.callee.only_reads()) }

    /// The allocation that a memory state or an object comes out of.
    fn allocation_of(&self, n: NodeId) -> Option<NodeId> {
        if !matches!(self.op(n), Op::Proj(_)) { return None; }
        let call = self.input(n, 0);
        matches!(&self.node(call).extra, Extra::Call(data) if matches!(data.callee, Callee::NewInstance(_) | Callee::NewArray { .. })).then_some(call)
    }
    /// MemNode::detect_ptr_independence, where it is sure: whether the object of an access is another one
    /// than that of an allocation. Those that were there when the method began are.
    fn is_not_from(&self, access: NodeId, allocation: NodeId) -> bool {
        let object = self.input(access, BASE);
        if !object.is_some() { return false; }
        let object = self.uncast(object);
        self.allocation_of(object).map_or(matches!(self.op(object), Op::Param(_) | Op::Con), |other| other != allocation)
    }
    /// The memory behind an allocation is the one before it for all other objects.
    fn is_behind_other_allocation(&self, access: NodeId, memory: NodeId) -> bool { self.allocation_of(memory).is_some_and(|a| self.is_not_from(access, a)) }

    /// MemNode::find_previous_store: the memory that `access` sees behind the stores to other
    /// places, which is a store to the same place if there is one.
    fn memory_seen_by(&self, access: NodeId, alias: Alias) -> NodeId {
        let mut memory = self.memory_at(self.input(access, MEMORY), alias);
        for _ in 0..MOST_STORES {
            match self.op(memory) {
                Op::Store(..) if self.is_same_place(access, memory) => break,
                Op::Store(_, of) if !of.overlaps(alias) || self.is_apart(access, memory) => {}
                Op::Proj(Out::Memory) if self.is_behind_reads(memory) || self.is_behind_other_allocation(access, memory) => memory = self.input(memory, 0),
                _ => break,
            }
            let before = self.memory_at(self.input(memory, MEMORY), alias);
            if before == memory || !before.is_some() { break; }
            memory = before;
        }
        memory
    }

    /// MemNode::can_see_stored_value: the value of `store` that the load `n` gives.
    fn stored_value(&self, n: NodeId, store: NodeId, cell: Cell) -> Option<NodeId> {
        let Op::Store(stored, _) = self.op(store) else { return None };
        let value = self.input(store, VALUE);
        // What a narrow store cuts off, a load doesn't give back.
        (stored == cell && self.is_same_place(n, store) && self.ty(value).is_within(self.node(n).declared)).then_some(value)
    }

    /// LoadNode::Ideal. It goes behind stores to other places only where it finds its value:
    /// the scheduler keeps a load before the stores that follow its own state, and doesn't know
    /// of those that follow a store which the load has skipped.
    pub(super) fn ideal_load(&mut self, n: NodeId, cell: Cell, alias: Alias) -> Option<NodeId> {
        let seen = self.memory_seen_by(n, alias);
        // LoadUBNode::Ideal
        if cell == Cell::UByte && matches!(self.op(seen), Op::Store(Cell::Byte, _)) && self.is_same_place(n, seen) {
            let (value, mask) = (self.input(seen, VALUE), self.int(0xff));
            return Some(self.math(Op::And(Kind::Int), Kind::Int, &[value, mask]));
        }
        let memory = if self.stored_value(n, seen, cell).is_some() { seen } else { self.memory_at(self.input(n, MEMORY), alias) };
        if memory == self.input(n, MEMORY) || self.ty(memory) == Type::Top { return None; }
        self.forget(n);
        self.set_input(n, MEMORY, memory);
        Some(n)
    }
    /// LoadNode::convert_to_unsigned_load, for a value that only an And with this mask uses.
    pub(super) fn unsigned_load(&mut self, n: NodeId, mask: i64) -> Option<NodeId> {
        let Op::Load(cell, alias) = self.op(n) else { return None };
        let cell = match cell { Cell::Byte if mask & !0xff == 0 => Cell::UByte, Cell::Short if mask & !0xffff == 0 => Cell::Char, _ => return None };
        // While the method is parsed others may still come.
        if !self.is_complete || !self.has_one_user(n) || is_pinned(self, n) { return None; }
        let ins = self.node(n).ins.clone();
        Some(self.make(Op::Load(cell, alias), &ins, cell.ty()))
    }
    /// LoadNode::Identity: the value that was stored there.
    pub(super) fn identity_load(&self, n: NodeId, cell: Cell) -> NodeId {
        self.stored_value(n, self.input(n, MEMORY), cell).unwrap_or(n)
    }

    /// LoadRangeNode::Identity: the length that an array was allocated with.
    pub(super) fn allocated_length(&self, mut array: NodeId) -> Option<NodeId> {
        while let Op::Cast(Kind::Ref) = self.op(array) { array = self.input(array, 1); }
        if self.op(array) != Op::Proj(Out::Value) { return None; }
        let call = self.input(array, 0);
        let Extra::Call(data) = &self.node(call).extra else { return None };
        if !matches!(data.callee, Callee::NewArray { .. }) { return None; }
        // Behind the allocation it is known not to be negative; the length itself doesn't say so.
        let length = self.input(call, data.args.start);
        self.ty(length).as_range().is_some_and(|r| r.lo >= 0).then_some(length)
    }

    /// StoreNode::Ideal: without the store before it that nobody has seen.
    pub(super) fn ideal_store(&mut self, n: NodeId, cell: Cell, alias: Alias) -> Option<NodeId> {
        let seen = self.input(n, MEMORY);
        let memory = self.memory_at(seen, alias);
        let before = match self.op(memory) {
            // Behind a merge, whoever else uses that would see it, too.
            Op::Store(other, _) if memory == seen && other.log2_size() <= cell.log2_size() && self.is_same_place(n, memory) && self.has_one_user(memory) => self.input(memory, MEMORY),
            _ => memory,
        };
        if before != seen && self.ty(before) != Type::Top {
            self.forget(n);
            self.set_input(n, MEMORY, before);
            return Some(n);
        }
        // StoreNode::Ideal_masked_input and Ideal_sign_extended_input
        let value = self.input(n, VALUE);
        let kept = match cell { Cell::Byte => 8, Cell::Char | Cell::Short => 16, _ => return None };
        let is_extended = |by: i64| by >= kept;
        let wider = match self.op(value) {
            Op::And(Kind::Int) => self.constant(self.input(value, 2)).is_some_and(|m| m & ((1 << kept) - 1) == (1 << kept) - 1).then(|| self.input(value, 1)),
            Op::Shr(Kind::Int) if self.op(self.input(value, 1)) == Op::Shl(Kind::Int) => {
                let left = self.input(value, 1);
                (self.input(left, 2) == self.input(value, 2) && self.constant(self.input(value, 2)).is_some_and(|c| (0..32).contains(&c) && is_extended(32 - c)))
                    .then(|| self.input(left, 1))
            }
            _ => None,
        }?;
        self.forget(n);
        self.set_input(n, VALUE, wider);
        Some(n)
    }
    /// StoreNode::Identity: the value is there already.
    pub(super) fn identity_store(&self, n: NodeId, cell: Cell, alias: Alias) -> NodeId {
        let (memory, value) = (self.input(n, MEMORY), self.input(n, VALUE));
        let is_there = match (self.op(value), self.op(memory)) {
            (Op::Load(loaded, _), _) if loaded == cell && self.is_same_place(n, value) => self.memory_at(self.input(value, MEMORY), alias) == memory,
            _ => false,
        };
        let is_stored = matches!(self.op(memory), Op::Store(stored, _) if stored == cell) && self.is_same_place(n, memory) && self.input(memory, VALUE) == value;
        if is_there || is_stored { memory } else { n }
    }

    /// MergeMemNode::Ideal
    pub(super) fn ideal_merge(&mut self, n: NodeId) -> Option<NodeId> {
        let base = self.input(n, 1);
        let mut ins = self.node(n).ins.clone();
        if self.op(base) == Op::MergeMem && base != n {
            let inner = self.node(base).ins.clone();
            ins.resize(ins.len().max(inner.len()), NONE);
            ins[1] = inner[1];
            for i in 2..inner.len() { if !ins[i].is_some() { ins[i] = inner[i]; } }
        }
        for i in 2..ins.len() {
            let slice = self.memory_at(ins[i], Alias(i as u32 - 1));
            ins[i] = if slice == ins[1] || slice == n { NONE } else { slice };
        }
        while ins.len() > 2 && !ins[ins.len() - 1].is_some() { ins.pop(); }
        if ins == self.node(n).ins { return None; }
        let memory = self.make(Op::MergeMem, &ins, Type::Memory(Alias::ALL));
        (memory != n).then_some(memory)
    }

    /// PhiNode::Ideal, "split phis on memory merges": a phi for each part of the memory that
    /// something stores to, and one for the rest. For all phis at once, when all stores are
    /// known: one by one, those of nested loops would be split again and again.
    pub(super) fn split_memory_phis(&mut self) {
        let all = || (0..self.nodes.len() as u32).map(NodeId);
        self.stored = all().filter_map(|n| match self.op(n) { Op::Store(_, alias) => Some(alias), _ => None }).collect();
        self.stored.sort_unstable();
        self.stored.dedup();
        let whole: Vec<_> = all().filter(|&n| self.op(n) == Op::Phi && self.node(n).declared == Type::Memory(Alias::ALL)).collect();
        let parts: Vec<Alias> = std::iter::once(Alias::REST).chain(self.stored.iter().copied()).collect();
        // First all phis, as they are made of each other.
        let split: HashMap<NodeId, Vec<NodeId>> = whole.iter().map(|&n| {
            let region = self.input(n, 0);
            (n, parts.iter().map(|&alias| self.add(Op::Phi, &[region], Type::Memory(alias))).collect())
        }).collect();
        for n in whole {
            let ins = self.node(n).ins.clone();
            let mut merged = vec![NONE, split[&n][0]];
            for (part, &alias) in parts.iter().enumerate() {
                let phi = split[&n][part];
                for &i in &ins[1..] {
                    let state = self.memory_at(i, alias);
                    self.add_input(phi, split.get(&state).map_or(state, |phis| phis[part]));
                }
                if part == 0 { continue; }
                merged.resize(merged.len().max(alias.0 as usize + 2), NONE);
                merged[alias.0 as usize + 1] = phi;
            }
            let merged = self.add(Op::MergeMem, &merged, Type::Memory(Alias::ALL));
            self.replace(n, merged);
        }
    }
    /// The part of the memory that `alias` belongs to in phis.
    pub(super) fn part_of(&self, alias: Alias) -> Alias { if self.stored.binary_search(&alias).is_ok() { alias } else { Alias::REST } }

    /// A phi of one part needs only that of a merge.
    pub(super) fn ideal_memory_phi(&mut self, n: NodeId) -> Option<NodeId> {
        let Type::Memory(alias) = self.node(n).declared else { return None };
        let ins = self.node(n).ins.clone();
        if alias == Alias::ALL || !ins[1..].iter().any(|&i| self.op(i) == Op::MergeMem) { return None; }
        self.forget(n);
        for i in 1..ins.len() { let state = self.memory_at(ins[i], alias); self.set_input(n, i, state); }
        Some(n)
    }

    /// ProjNode::Identity and MemBarNode::Identity, of those that a dead node leaves.
    pub(super) fn projection_value(&self, n: NodeId, out: Out) -> Type {
        let node = self.node(n);
        if self.ty(self.input(n, 0)) == Type::Top { return Type::Top; }
        match out { Out::Control | Out::Handler(_) => Type::Control, Out::Memory | Out::HandlerMemory(_) | Out::Value => node.declared }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::graph::Place;

    struct Accesses { g: Graph, object: NodeId, alias: Alias }

    impl Accesses {
        fn new() -> Self {
            let mut g = Graph::new();
            let start = g.start;
            let object = g.make(Op::Param(0), &[start], Type::OBJECT);
            let alias = g.alias(Place::Elements(Cell::Int));
            Accesses { g, object, alias }
        }
        fn memory(&mut self) -> NodeId { let start = self.g.start; self.g.make(Op::Proj(Out::Memory), &[start], Type::Memory(Alias::ALL)) }
        fn store(&mut self, memory: NodeId, offset: i64, v: NodeId) -> NodeId {
            let (start, at) = (self.g.start, self.g.integer(Kind::Long, offset));
            self.g.make(Op::Store(Cell::Int, self.alias), &[start, memory, self.object, at, v], Type::Memory(self.alias))
        }
        fn load(&mut self, memory: NodeId, offset: i64) -> NodeId {
            let at = self.g.integer(Kind::Long, offset);
            self.g.make(Op::Load(Cell::Int, self.alias), &[NONE, memory, self.object, at], Type::INT)
        }
    }

    #[test]
    fn loads_see_stores() {
        let mut a = Accesses::new();
        let start = a.g.start;
        let (x, y) = (a.g.make(Op::Param(1), &[start], Type::INT), a.g.make(Op::Param(2), &[start], Type::INT));
        let first = a.memory();
        let one = a.store(first, 16, x);
        let two = a.store(one, 20, y);
        assert_eq!((a.load(two, 16), a.load(two, 20)), (x, y));
        // Another one, which nobody has stored, stays behind both of them.
        let other = a.load(two, 24);
        assert_eq!(a.g.input(other, MEMORY), two);
        // The same value again.
        assert_eq!(a.store(two, 20, y), two);
        assert_eq!(a.store(two, 24, other), two);
    }

    #[test]
    fn merges_have_the_state_of_each_part() {
        let mut a = Accesses::new();
        let first = a.memory();
        let one = a.g.int(1);
        let stored = a.store(first, 16, one);
        let other = a.g.alias(Place::Raw);
        let merged = a.g.make(Op::MergeMem, &[NONE, first, NONE, stored], Type::Memory(Alias::ALL));
        assert_eq!((a.g.memory_at(merged, a.alias), a.g.memory_at(merged, other)), (stored, first));
        assert_eq!(a.load(merged, 16), one);
        assert_eq!(a.g.make(Op::MergeMem, &[NONE, first, NONE, first], Type::Memory(Alias::ALL)), first);
    }
}
