//! Objects that nothing outside the method sees (share/opto/escape.cpp), and what takes their
//! place: the values of their fields (scalar_replacement and value_from_mem of macro.cpp).
//!
//! HotSpot finds all of them at once, in a graph of what points to what. Here an object is looked
//! at when nothing holds it any more but variables: one that is only in a field of another comes
//! after that one.

use super::graph::*;
use super::memory::{BASE, OFFSET, VALUE};
use super::types::{Kind, Type};
use crate::class_loader::class_file::ClassFile;
use crate::compiler::options::Options;
use crate::compiler::Bailout;
use fxhash::FxHashMap as HashMap;

const NONE: NodeId = NodeId::NONE;
const MEMORY: usize = 1;
/// EliminateAllocationArraySizeLimit
const MOST_ELEMENTS: usize = 64;
/// So many places where ways meet are looked behind for one value.
const MOST_PHIS: usize = 500;

/// Without the allocations that aren't needed (PhaseMacroExpand::eliminate_macro_nodes).
pub(super) fn eliminate_allocations(g: &mut Graph) -> Result<(), Bailout> {
    loop {
        let calls: Vec<_> = (0..g.nodes.len() as u32).map(NodeId).filter(|&n| g.op(n) == Op::Call).collect();
        let mut changed = false;
        for n in calls {
            let Some(object) = Object::find(g, n) else { continue };
            let values = object.values(g);
            if Options::get().print_eliminate_allocations {
                eprintln!("{} {} {n:?}", if values.is_some() { "Scalar" } else { "NotScalar (a field isn't known)" }, class_name(object.shape));
            }
            let Some(values) = values else { continue };
            object.replace(g, values);
            changed = true;
        }
        if !changed { return Ok(()); }
        g.optimize_changed()?;
    }
}

fn class_name(shape: Shape) -> &'static str { shape.class.get_name() }

/// An allocation, and all that uses the object.
struct Object {
    call: NodeId,
    shape: Shape,
    /// The object: the result of the allocation, and casts of it.
    pointers: Vec<NodeId>,
    loads: Vec<(NodeId, Field)>,
    stores: Vec<(NodeId, Field)>,
    compares: Vec<NodeId>,
    lengths: Vec<NodeId>,
    /// Calls that lock or unlock it.
    locks: Vec<NodeId>,
    /// Nodes that have it in the state of the interpreter, or in that of another object there.
    states: Vec<NodeId>,
}

#[derive(Copy, Clone, PartialEq, Eq, Hash)]
struct Field { index: usize, cell: Cell, alias: Alias }

#[derive(Copy, Clone)]
struct Shape { class: &'static ClassFile, length: Option<usize> }

impl Shape {
    /// What an access of `cell` at this offset is of.
    fn field(self, cell: Cell, offset: i64) -> Option<usize> {
        let same = |of: Cell| of == cell;
        let Some(length) = self.length else {
            let entries = &self.class.field_layout_if_built()?.entries;
            return entries.iter().position(|e| e.field.offset() as i64 == offset && same(Cell::of(e.field.ty())));
        };
        // The elements of boolean arrays are bytes.
        let of = match Cell::of(self.class.array_elem) { Cell::Bool => Cell::Byte, of => of };
        let at = offset - self.class.array_elem.base_offset() as i64;
        let index = usize::try_from(at >> of.log2_size()).ok()?;
        (same(of) && at & ((1 << of.log2_size()) - 1) == 0 && index < length).then_some(index)
    }
}

/// What takes the place of the loads, and by node that has a state the fields that aren't 0.
struct Values { loads: Vec<NodeId>, states: HashMap<NodeId, Vec<(usize, NodeId)>> }

impl Object {
    /// ConnectionGraph::add_call_node, and can_eliminate_allocation. None: it is needed.
    fn find(g: &Graph, call: NodeId) -> Option<Self> {
        let data = g.node(call).call();
        // SAFETY: classes stay as long as the VM.
        let class = |c: *const ClassFile| unsafe { &*c };
        let shape = match data.callee {
            Callee::NewInstance(c) => Shape { class: class(c), length: None },
            Callee::NewArray { class: c, .. } => {
                let length = usize::try_from(g.constant(g.input(call, data.args.start))?).ok()?;
                if length > MOST_ELEMENTS { return None; }
                Shape { class: class(c), length: Some(length) }
            }
            _ => return None,
        };
        // The collector and the VM know these.
        if shape.length.is_none() && (shape.class.is_reference_or_thread() || shape.class.has_finalizer()) { return None; }

        let mut o = Object { call, shape, pointers: vec![], loads: vec![], stores: vec![], compares: vec![], lengths: vec![], locks: vec![], states: vec![] };
        o.pointers.extend(g.projection(call, Out::Value));
        let mut next = 0;
        while let Some(&p) = o.pointers.get(next) {
            next += 1;
            for &user in g.outs(p) {
                for i in (0..g.node(user).ins.len()).filter(|&i| g.input(user, i) == p) {
                    if o.add_use(g, user, i).is_none() {
                        if Options::get().print_eliminate_allocations { 
                            let users: Vec<_> = g.outs(user).iter().map(|&o| g.op(o)).collect();
                            eprintln!("NotScalar {} {call:?}: {user:?} {:?}, input {i}, used by {users:?}", class_name(shape), g.op(user));
                        }
                        return None;
                    }
                }
            }
        }
        for uses in [&mut o.compares, &mut o.lengths, &mut o.states] { uses.sort_unstable(); uses.dedup(); }
        Some(o)
    }
    /// None: it escapes.
    fn add_use(&mut self, g: &Graph, user: NodeId, i: usize) -> Option<()> {
        match g.op(user) {
            Op::Cast(_) => if !self.pointers.contains(&user) { self.pointers.push(user); },
            Op::Load(cell, alias) | Op::Store(cell, alias) if i == BASE => {
                let field = Field { index: self.shape.field(cell, g.constant(g.input(user, OFFSET))?)?, cell, alias };
                if matches!(g.op(user), Op::Load(..)) { self.loads.push((user, field)); } else { self.stores.push((user, field)); }
            }
            Op::Cmp(Kind::Ref) => self.compares.push(user),
            Op::ArrayLength => self.lengths.push(user),
            Op::Call if is_lock(g, user) && g.node(user).call().args.contains(&i) => self.locks.push(user),
            Op::Trap | Op::SafePoint | Op::Call => {
                let is_value = |a: &Activation| a.locals.contains(&i) || a.stack.contains(&i) || a.monitors.contains(&i) || a.lock == Some(i);
                if !g.node(user).activations().iter().any(is_value) { return None; }
                self.states.push(user);
            }
            Op::ScalarObject => self.states.push(user),
            _ => return None,
        }
        Some(())
    }

    /// The values of the fields wherever they are needed. None: one isn't known.
    fn values(&self, g: &mut Graph) -> Option<Values> {
        let mut memory = Memory { object: self, known: HashMap::default() };
        let loads = self.loads.iter().map(|&(load, field)| memory.value(g, g.input(load, MEMORY), field)).collect::<Option<_>>()?;
        // Without a store it is 0.
        let mut fields: Vec<Field> = self.stores.iter().map(|&(_, field)| field).collect();
        fields.sort_unstable_by_key(|f| f.index);
        fields.dedup();
        let states = self.states.iter().map(|&n| {
            let at = Self::owner(g, n)?;
            let mut values = vec![];
            for &field in &fields {
                let v = memory.value(g, g.input(at, MEMORY), field)?;
                if g.ty(v).constant_bits() != Some(0) { values.push((field.index, v)); }
            }
            Some((at, values))
        }).collect::<Option<_>>()?;
        Some(Values { loads, states })
    }
    /// The node with the state that `n` is in, or has: an object is only in that of one.
    fn owner(g: &Graph, mut n: NodeId) -> Option<NodeId> {
        while !g.op(n).is_cfg() { let (&user, others) = g.outs(n).split_first()?; if others.iter().any(|&o| o != user) { return None; } n = user; }
        Some(n)
    }

    /// PhaseMacroExpand::scalar_replacement and process_users_of_allocation
    fn replace(self, g: &mut Graph, values: Values) {
        // One for each state, wherever it is in there: the interpreter compares them.
        let objects: HashMap<NodeId, NodeId> = values.states.into_iter().map(|(at, fields)| {
            let ins: Vec<_> = std::iter::once(NONE).chain(fields.iter().map(|&(_, v)| v)).collect();
            let object = g.add(Op::ScalarObject, &ins, g.node(self.pointers[0]).declared);
            let data = ScalarObject { class: self.shape.class, length: self.shape.length, fields: fields.into_iter().map(|(index, _)| index).collect(), cache: None };
            g.nodes[object.idx()].extra = Extra::Object(Box::new(data));
            (at, object)
        }).collect();
        let owners: Vec<_> = self.states.iter().map(|&n| Self::owner(g, n).expect("as before")).collect();
        for (&n, at) in self.states.iter().zip(owners) {
            let object = objects[&at];
            for i in 0..g.node(n).ins.len() { if self.pointers.contains(&g.input(n, i)) { g.set_input(n, i, object); } }
            g.enqueue(n);
        }
        for &cmp in &self.compares {
            let is_same = [1, 2].iter().all(|&i| self.pointers.contains(&g.input(cmp, i)));
            let result = g.int(!is_same as i32);
            g.replace(cmp, result);
        }
        for &length in &self.lengths {
            let known = g.int(self.shape.length.expect("the length of an array") as i32);
            g.replace(length, known);
        }
        // The value of one load can be another.
        let mut replaced: HashMap<NodeId, NodeId> = HashMap::default();
        for (&(load, _), value) in self.loads.iter().zip(values.loads) {
            let mut v = value;
            while let Some(&by) = replaced.get(&v) { v = by; }
            let declared = g.node(load).declared;
            // The verifier lets references be of other classes than fields declare.
            if g.ty(v).kind() == Some(Kind::Ref) && !g.ty(v).is_within(declared) { v = g.make(Op::Cast(Kind::Ref), &[NONE, v], declared); }
            if v == load { v = g.top; }
            replaced.insert(load, v);
            g.replace(load, v);
        }
        for &(store, field) in &self.stores {
            let before = g.memory_at(g.input(store, MEMORY), field.alias);
            g.replace(store, before);
        }
        // eliminate_locking_node: nobody else can lock it.
        for lock in self.locks { remove_call(g, lock); }
        remove_call(g, self.call);
    }
}

/// Of a call that has no effect and whose result nobody needs.
pub(super) fn remove_call(g: &mut Graph, call: NodeId) {
    for out in g.outs(call).to_vec() {
        // One that was removed before this one can have changed them.
        let by = match g.op(out) { Op::Proj(Out::Control) => g.input(call, 0), Op::Proj(Out::Memory) => g.input(call, MEMORY), Op::Proj(_) => g.top, _ => continue };
        g.replace(out, by);
    }
    let root = g.root;
    // It keeps those that are reached.
    if let Some(at) = g.node(root).ins.iter().position(|&i| i == call) { g.delete_input(root, at); }
}
pub(super) fn is_lock(g: &Graph, n: NodeId) -> bool { g.op(n) == Op::Call && matches!(g.node(n).call().callee, Callee::MonitorEnter | Callee::MonitorExit) }

/// Of the memory, what is in the object (PhaseMacroExpand::value_from_mem).
struct Memory<'a> {
    object: &'a Object,
    /// By phi of the memory: that of the field.
    known: HashMap<(NodeId, Field), NodeId>,
}

impl Memory<'_> {
    fn value(&mut self, g: &mut Graph, mut state: NodeId, field: Field) -> Option<NodeId> {
        loop {
            state = g.memory_at(state, field.alias);
            if g.ty(state) == Type::Top { return Some(g.top); }
            match g.op(state) {
                Op::Store(..) => {
                    if let Some(&(_, of)) = self.object.stores.iter().find(|s| s.0 == state) {
                        if of.index == field.index { return Some(loaded(g, g.input(state, VALUE), field.cell)); }
                    }
                    // Nothing else stores there.
                    state = g.input(state, MEMORY);
                }
                Op::Proj(Out::Memory | Out::HandlerMemory(_)) => {
                    let maker = g.input(state, 0);
                    if maker == self.object.call { return Some(g.con(Type::of_bits(field.cell.kind(), 0))); }
                    if !matches!(g.op(maker), Op::Call | Op::MemBar { .. }) { return None; }
                    state = g.input(maker, MEMORY);
                }
                Op::Phi => return self.phi(g, state, field),
                _ => return None,
            }
        }
    }
    /// value_from_mem_phi
    fn phi(&mut self, g: &mut Graph, state: NodeId, field: Field) -> Option<NodeId> {
        if let Some(&known) = self.known.get(&(state, field)) { return Some(known); }
        if self.known.len() >= MOST_PHIS { return None; }
        let phi = g.add(Op::Phi, &[g.input(state, 0)], Type::any(field.cell.kind()));
        self.known.insert((state, field), phi);
        for i in 1..g.node(state).ins.len() {
            let v = self.value(g, g.input(state, i), field)?;
            g.add_input(phi, v);
        }
        g.enqueue(phi);
        Some(phi)
    }
}

/// What a load gives of a stored value.
pub(super) fn loaded(g: &mut Graph, value: NodeId, cell: Cell) -> NodeId {
    let int = Kind::Int;
    match cell {
        Cell::Bool | Cell::Char => { let mask = g.int(if cell == Cell::Bool { 1 } else { 0xffff }); g.math(Op::And(int), int, &[value, mask]) }
        Cell::Byte | Cell::Short => {
            let by = g.int(if cell == Cell::Byte { 24 } else { 16 });
            let high = g.math(Op::Shl(int), int, &[value, by]);
            g.math(Op::Shr(int), int, &[high, by])
        }
        _ => value,
    }
}
