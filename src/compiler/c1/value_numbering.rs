//! Global value numbering (c1_ValueMap): an instruction is replaced by an equal one that
//! has run before. With it goes the code motion out of short loops, and what HotSpot's
//! GraphBuilder does with its MemoryBuffer: a load takes the value that was stored.

use super::block_order::BlockOrder;
use super::canonicalizer::{canonicalize, Canonical};
use super::dominators::Dominators;
use super::ir::*;
use crate::compiler::bit_set::BitSet;
use crate::compiler::ci::signature::BasicType;
use crate::runtime::types::{ElemType, FieldRef};
use fxhash::FxHashMap as HashMap;

/// ValueMapMaxLoopSize
const MAX_LOOP_SIZE: usize = 8;

/// The operation and the operands, or whatever else the value depends on.
type Key = [u64; 4];

/// The key of an instruction that has the same value whenever its operands do, and for a
/// load, until something is stored there.
fn key(node: &Node) -> Option<Key> {
    let v = |v: Value| v.0 as u64;
    Some(match *node {
        Node::Const(c) => [1, c.ty() as u64, c.bits(), 0],
        Node::Arith { op, x, y } => [2, op as u64, v(x), v(y)],
        Node::Shift { op, x, count } => [3, op as u64, v(x), v(count)],
        Node::Compare { op, x, y } => [4, op as u64, v(x), v(y)],
        Node::Convert { op, x } => [5, op as u64, v(x), 0],
        Node::Negate(x) => [6, v(x), 0, 0],
        Node::Sqrt(x) => [7, v(x), 0, 0],
        Node::LoadConstant { address } => [8, address as u64, 0, 0],
        Node::ArrayLength(x) => [9, v(x), 0, 0],
        Node::NullCheck(x) => [10, v(x), 0, 0],
        Node::LoadField { obj, field, volatile: false } => [11, v(obj), field.bits() as u64, 0],
        Node::LoadStatic { address, volatile: false } => [12, address as u64, 0, 0],
        Node::LoadIndexed { array, index, elem } => [13, v(array), v(index), elem as u64],
        Node::GetClass(x) => [14, v(x), 0, 0],
        _ => return None,
    })
}

/// What an instruction may change (ValueNumberingVisitor).
#[derive(Copy, Clone, PartialEq)]
enum Store { Field(FieldRef), Static(usize), Elements(ElemType), Anything }

impl Store {
    fn of(node: &Node) -> Option<Store> {
        match *node {
            // What other threads have stored has to be seen after a volatile load.
            Node::StoreField { volatile: true, .. } | Node::StoreStatic { volatile: true, .. } | Node::LoadField { volatile: true, .. }
            | Node::LoadStatic { volatile: true, .. } | Node::Invoke { .. } | Node::MonitorEnter(_) | Node::MonitorExit(_) | Node::RegisterFinalizer(_) | Node::LinkCallSite { .. }
            | Node::ArrayCopy { .. } | Node::UnsafeGet { volatile: true, .. } | Node::UnsafePut { .. } | Node::CompareAndSet { .. }
            | Node::GetAndUpdate { .. } | Node::Fence { .. } => Some(Store::Anything),
            Node::StoreField { field, .. } => Some(Store::Field(field)),
            Node::StoreStatic { address, .. } => Some(Store::Static(address)),
            Node::StoreIndexed { elem, .. } => Some(Store::Elements(elem)),
            _ => None,
        }
    }
    fn changes(self, load: &Node) -> bool {
        match (self, load) {
            (Store::Field(stored), Node::LoadField { field, .. }) => stored == *field,
            (Store::Static(stored), Node::LoadStatic { address, .. }) => stored == *address,
            (Store::Elements(stored), Node::LoadIndexed { elem, .. }) => stored == *elem,
            (Store::Anything, Node::LoadField { .. } | Node::LoadStatic { .. } | Node::LoadIndexed { .. }) => true,
            _ => false,
        }
    }
}

/// The values that are known at some place.
#[derive(Clone)]
struct ValueMap {
    values: HashMap<Key, Value>,
    loads: HashMap<Key, Value>,
    /// Loads that something was stored to since. Blocks behind this one that don't have
    /// its map get to know.
    killed: BitSet,
}

impl ValueMap {
    fn of(&mut self, node: &Node) -> &mut HashMap<Key, Value> {
        if Store::Anything.changes(node) { &mut self.loads } else { &mut self.values }
    }
    fn find(&mut self, key: Key, node: &Node) -> Option<Value> {
        let v = *self.of(node).get(&key)?;
        (!self.killed.contains(v.idx())).then_some(v)
    }
    fn kill(&mut self, store: Store, instrs: &[Instr]) {
        let killed = &mut self.killed;
        self.loads.retain(|_, v| {
            let is_changed = store.changes(&instrs[v.idx()].node);
            if is_changed { killed.insert(v.idx()); }
            !is_changed
        });
    }
}

/// The fields that the current block has stored to (MemoryBuffer).
#[derive(Default)]
struct MemoryBuffer {
    /// By field: the object that was stored to last, and the value.
    stored: HashMap<u32, (Value, Value)>,
    /// New objects that nothing else refers to, with the fields that were stored to.
    new_objects: HashMap<Value, HashMap<u32, Value>>,
}

impl MemoryBuffer {
    fn kill(&mut self) {
        self.stored.clear();
        self.new_objects.clear();
    }
    /// The value can now be reached by another way.
    fn escapes(&mut self, v: Value) { self.new_objects.remove(&v); }
    /// Whether the store is needed.
    fn store(&mut self, obj: Value, field: FieldRef, value: Value, instrs: &[Instr]) -> bool {
        let is_needed = match self.new_objects.get_mut(&obj) {
            Some(fields) => {
                let is_default = matches!(instrs[value.idx()].node, Node::Const(c) if c.bits() == 0);
                let is_needed = !is_default || fields.contains_key(&field.bits());
                if is_needed { fields.insert(field.bits(), value); }
                is_needed
            }
            None => { self.stored.insert(field.bits(), (obj, value)); true }
        };
        self.escapes(value);
        is_needed
    }
    fn load(&self, obj: Value, field: FieldRef) -> Option<Value> {
        match self.new_objects.get(&obj) {
            Some(fields) => fields.get(&field.bits()).copied(),
            None => self.stored.get(&field.bits()).filter(|s| s.0 == obj).map(|s| s.1),
        }
    }
}

struct GlobalValueNumbering<'a> {
    ir: &'a mut Ir,
    order: &'a BlockOrder,
    dominators: &'a Dominators,
    is_optimistic: bool,
    replaced: Substitution,
    /// By block, once it is done.
    maps: Vec<Option<ValueMap>>,
    current: ValueMap,
    memory: MemoryBuffer,
    /// By value: its block.
    block_of: Vec<BlockId>,
}

/// `is_optimistic`: whether loads can be moved to where the bytecodes have none.
pub(crate) fn number_values(ir: &mut Ir, order: &BlockOrder, dominators: &Dominators, is_optimistic: bool) {
    let mut block_of = vec![Ir::ENTRY; ir.instrs.len()];
    for (i, b) in ir.blocks.iter().enumerate() { for v in b.phis.iter().chain(&b.instrs) { block_of[v.idx()] = BlockId(i as u32); } }
    let nothing = ValueMap { values: HashMap::default(), loads: HashMap::default(), killed: BitSet::new(ir.instrs.len()) };
    let mut g = GlobalValueNumbering { replaced: Substitution::new(ir.instrs.len()), maps: vec![None; ir.blocks.len()], current: nothing.clone(),
        memory: MemoryBuffer::default(), block_of, ir, order, dominators, is_optimistic };
    for &b in &order.order {
        g.current = dominators.parent[b.idx()].map_or_else(|| nothing.clone(), |d| g.maps[d.idx()].clone().expect("a dominator comes earlier"));
        g.enter_block(b);
        let mut instrs = std::mem::take(&mut g.ir.blocks[b.idx()].instrs);
        instrs.retain(|&v| g.is_needed(v));
        g.ir.blocks[b.idx()].instrs = instrs;
        g.maps[b.idx()] = Some(g.current.clone());
    }
    let mut replaced = g.replaced;
    ir.substitute(&mut replaced);
}

impl GlobalValueNumbering<'_> {
    /// Forget what the blocks between the dominator and this one store to.
    fn enter_block(&mut self, b: BlockId) {
        self.memory.kill();
        let block = self.ir.block(b);
        let is_handler = !block.exception_states.is_empty();
        if block.preds.len() == 1 && !is_handler { return; }
        if self.order.is_loop_header[b.idx()] && !is_handler {
            if !self.optimize_short_loop(b) { self.current.kill(Store::Anything, &self.ir.instrs); }
            return;
        }
        for p in block.preds.iter().chain(&block.exception_preds) {
            match &self.maps[p.idx()] {
                Some(map) => { self.current.killed.union(&map.killed); }
                // It comes later.
                None => return self.current.kill(Store::Anything, &self.ir.instrs),
            }
        }
    }

    fn resolve_operands(&mut self, v: Value) {
        for o in self.ir.instrs[v.idx()].node.operands_mut() { *o = self.replaced.resolve(*o); }
    }

    /// Whether the instruction has to stay. If not, its uses get another value.
    fn is_needed(&mut self, v: Value) -> bool {
        self.resolve_operands(v);
        if !self.update_memory(v) { return false; }
        let node = &self.ir.instrs[v.idx()].node;
        if let Some(store) = Store::of(node) { self.current.kill(store, &self.ir.instrs); }
        self.find_or_insert(v)
    }

    /// GlobalValueNumbering::substitute
    fn find_or_insert(&mut self, v: Value) -> bool {
        let node = &self.ir.instrs[v.idx()].node;
        let Some(key) = key(node) else { return true };
        if let Some(known) = self.current.find(key, node) {
            self.replaced.replace(v, known);
            return false;
        }
        self.current.of(node).insert(key, v);
        true
    }

    /// What GraphBuilder does with its MemoryBuffer. Whether the instruction has to stay.
    fn update_memory(&mut self, v: Value) -> bool {
        let instrs = &self.ir.instrs;
        match instrs[v.idx()].node {
            Node::NewInstance(_) => { self.memory.new_objects.insert(v, HashMap::default()); }
            Node::StoreField { obj, field, value, volatile: false } => return self.memory.store(obj, field, value, instrs),
            Node::LoadField { obj, field, volatile: false } => {
                let Some(value) = self.memory.load(obj, field) else { return true };
                return self.replace_load(v, value, field.ty());
            }
            Node::StoreStatic { value, volatile: false, .. } | Node::StoreIndexed { value, .. } => self.memory.escapes(value),
            // Another value for the same object.
            Node::CheckCast { obj, .. } => self.memory.escapes(obj),
            Node::IfOp { then, otherwise, .. } => { self.memory.escapes(then); self.memory.escapes(otherwise); }
            ref node => if Store::of(node) == Some(Store::Anything) { self.memory.kill(); },
        }
        true
    }

    /// The load gets what was stored, as narrow as the field.
    fn replace_load(&mut self, v: Value, value: Value, ty: ElemType) -> bool {
        let node = match ty {
            ElemType::Boolean => {
                let one = self.ir.add_instr(Instr { node: Node::Const(Const::Int(1)), ..self.ir.instr(v).clone() });
                Node::Arith { op: ArithOp::And, x: value, y: one }
            }
            ElemType::Byte => Node::Convert { op: Conversion::I2b, x: value },
            ElemType::Char => Node::Convert { op: Conversion::I2c, x: value },
            ElemType::Short => Node::Convert { op: Conversion::I2s, x: value },
            _ => { self.replaced.replace(v, value); return false; }
        };
        match canonicalize(&self.ir.instrs, node) {
            Canonical::Value(value) => { self.replaced.replace(v, value); false }
            Canonical::Node(node) => {
                let old = self.ir.instr(v);
                self.ir.instrs[v.idx()] = Instr::new(BasicType::Int, node, old.scope, old.bci);
                true
            }
        }
    }

    /// ShortLoopOptimizer::process: forget what the loop stores to, and move out of it what
    /// doesn't change. False if that is too difficult.
    fn optimize_short_loop(&mut self, header: BlockId) -> bool {
        let mut blocks = vec![header];
        let mut stores = vec![];
        let mut i = 0;
        while let Some(&b) = blocks.get(i) {
            i += 1;
            let block = self.ir.block(b);
            if !block.exception_states.is_empty() { return false; }
            for &p in block.preds.iter().rev() {
                if let Some(map) = &self.maps[p.idx()] { self.current.killed.union(&map.killed); }
                else if !blocks.contains(&p) {
                    if blocks.len() >= MAX_LOOP_SIZE { return false; }
                    blocks.push(p);
                }
            }
            for &v in &block.instrs {
                let Some(store) = Store::of(&self.ir.instr(v).node) else { continue };
                if store == Store::Anything { return false; }
                self.current.kill(store, &self.ir.instrs);
                stores.push(store);
            }
        }
        if self.is_optimistic { self.move_invariants(header, &blocks, &stores); }
        true
    }

    /// LoopInvariantCodeMotion: to the end of the block before the loop. What throws there
    /// deoptimizes instead, and then the loop starts in the interpreter.
    fn move_invariants(&mut self, header: BlockId, blocks: &[BlockId], stores: &[Store]) {
        let mut entries = self.ir.block(header).preds.iter().copied().filter(|p| !blocks.contains(p));
        let (Some(target), None) = (entries.next(), entries.next()) else { return };
        if !matches!(self.ir.block(target).end, End::Goto(_)) { return; }
        let Some(LoopEntry { scope, bci, live_locals }) = self.ir.block(header).loop_entry.clone() else { return };
        let exit = &self.ir.block(target).exit;
        let locals = exit.locals.iter().enumerate().map(|(i, v)| v.filter(|_| live_locals.contains(i))).collect();
        let state = self.ir.add_state(DeoptState { scope, state: State { locals, stack: exit.stack.clone() }, kind: StateKind::Before });

        // Found by going back from the header: this is about the order in which they run.
        for &b in blocks[..1].iter().chain(blocks[1..].iter().rev()) {
            let mut instrs = std::mem::take(&mut self.ir.blocks[b.idx()].instrs);
            instrs.retain(|&v| {
                self.resolve_operands(v);
                if !self.is_invariant(v, target, stores) { return true; }
                if !self.find_or_insert(v) { return false; }
                let can_trap = self.ir.instr(v).can_trap(&self.ir.instrs);
                let instr = &mut self.ir.instrs[v.idx()];
                (instr.scope, instr.bci) = (scope, bci);
                instr.handlers.clear();
                instr.state = can_trap.then_some(state);
                instr.before = instr.state;
                instr.deoptimizes = can_trap;
                self.ir.blocks[target.idx()].instrs.push(v);
                self.block_of[v.idx()] = target;
                false
            });
            self.ir.blocks[b.idx()].instrs = instrs;
        }
    }

    /// Whether the instruction would have the same value at the end of `target`, the block
    /// before a loop with these stores.
    fn is_invariant(&self, v: Value, target: BlockId, stores: &[Store]) -> bool {
        let is_invariant = |v: Value| matches!(self.ir.instr(v).node, Node::Const(_))
            || self.block_of.get(v.idx()).is_some_and(|&b| self.dominators.dominates(b, target));
        let instr = self.ir.instr(v);
        if stores.iter().any(|s| s.changes(&instr.node)) { return false; }
        match instr.node {
            Node::LoadConstant { .. } | Node::LoadStatic { volatile: false, .. } => true,
            Node::Arith { x, y, .. } => !instr.can_trap(&self.ir.instrs) && is_invariant(x) && is_invariant(y),
            Node::Shift { x, count: y, .. } | Node::Compare { x, y, .. } | Node::LoadIndexed { array: x, index: y, .. } => is_invariant(x) && is_invariant(y),
            Node::Negate(x) | Node::Sqrt(x) | Node::Convert { x, .. } | Node::ArrayLength(x)
            | Node::LoadField { obj: x, volatile: false, .. } => is_invariant(x),
            _ => false,
        }
    }
}
