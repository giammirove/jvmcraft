//! Range checks that can't fail (c1_RangeCheckElimination).
//!
//! A walk over the dominator tree collects limits of values: from how they are computed,
//! from the conditions that lead to a block, and from the checks that came before. Limits
//! are about whole numbers, not about ints that wrap around: unlike in HotSpot, a sum or a
//! difference keeps only those that hold even if it overflows, and a phi doesn't get what
//! is known about an operand's value in the current iteration of a loop.

use super::dominators::Dominators;
use super::ir::*;
use crate::compiler::ci::signature::BasicType;
use fxhash::FxHashMap as HashMap;

const MIN: i64 = i32::MIN as i64;
const MAX: i64 = i32::MAX as i64;
/// Phis whose operands are phis, and so on.
const MAX_NESTED_PHIS: usize = 3;

/// What a limit is relative to.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
enum Base { Zero, Int(Value), Length(Value) }

#[derive(Copy, Clone, Debug, PartialEq)]
struct Limit { base: Base, offset: i64 }

/// Each base once.
#[derive(Clone, Debug, Default)]
struct Bound { lower: Vec<Limit>, upper: Vec<Limit> }

impl Bound {
    fn exactly(limit: Limit) -> Self { Bound { lower: vec![limit], upper: vec![limit] } }
    fn between(low: i64, high: i64) -> Self {
        Bound { lower: vec![Limit { base: Base::Zero, offset: low }], upper: vec![Limit { base: Base::Zero, offset: high }] }
    }

    /// Both hold.
    fn and(&mut self, other: &Bound) {
        let add = |all: &mut Vec<Limit>, new: &[Limit], tighter: fn(i64, i64) -> i64| for &l in new {
            match all.iter_mut().find(|a| a.base == l.base) {
                Some(a) => a.offset = tighter(a.offset, l.offset),
                None => all.push(l),
            }
        };
        add(&mut self.lower, &other.lower, i64::max);
        add(&mut self.upper, &other.upper, i64::min);
    }
    /// One of them holds.
    fn or(&mut self, other: &Bound) {
        let join = |all: &mut Vec<Limit>, new: &[Limit], looser: fn(i64, i64) -> i64| all.retain_mut(|a| {
            let found = new.iter().find(|l| l.base == a.base);
            if let Some(l) = found { a.offset = looser(a.offset, l.offset); }
            found.is_some()
        });
        join(&mut self.lower, &other.lower, i64::min);
        join(&mut self.upper, &other.upper, i64::max);
    }

    /// The least that the value can be. An array's length isn't negative.
    fn min(&self) -> i64 { self.lower.iter().filter(|l| !matches!(l.base, Base::Int(_))).map(|l| l.offset).max().unwrap_or(MIN).max(MIN) }

    /// Whether adding `n` never overflows.
    fn can_add(&self, n: i64) -> bool {
        if n > 0 {
            // Whatever the base is, it isn't more than MAX.
            self.upper.iter().any(|l| l.offset + n <= if l.base == Base::Zero { MAX } else { 0 })
        } else {
            self.lower.iter().any(|l| l.offset + n >= if matches!(l.base, Base::Int(_)) { 0 } else { MIN }) || n == 0
        }
    }

    /// Of the int sum with `n`. If that overflows it is less than the real sum, or more if
    /// `n` is negative.
    fn plus(&self, n: i64) -> Self {
        let fits = self.can_add(n);
        let shift = |all: &[Limit], holds: bool| all.iter().filter(|_| holds).map(|l| Limit { offset: l.offset + n, ..*l }).collect();
        Bound { lower: shift(&self.lower, fits || n < 0), upper: shift(&self.upper, fits || n > 0) }
    }
}

/// An array access in the current block that has its check, by the parts of its index.
struct Access { array: Value, index: Value, offset: i32, instr: Value }

struct RangeCheckEliminator<'a> {
    ir: &'a mut Ir,
    dominators: &'a Dominators,
    is_optimistic: bool,
    /// By value: its block.
    block_of: Vec<BlockId>,
    /// What conditions and checks say, the last one with all before it. It holds for the
    /// values that the current block sees.
    known: HashMap<Base, Vec<Bound>>,
    /// The bases that `known` got something for, to take it back.
    pushed: Vec<Base>,
}

pub(crate) fn eliminate_range_checks(ir: &mut Ir, dominators: &Dominators, is_optimistic: bool) {
    let is_access = |v: &Value| matches!(ir.instr(*v).node, Node::LoadIndexed { .. } | Node::StoreIndexed { .. });
    if !ir.blocks.iter().any(|b| b.instrs.iter().any(is_access)) { return; }
    let mut block_of = vec![Ir::ENTRY; ir.instrs.len()];
    for (i, b) in ir.blocks.iter().enumerate() { for v in b.phis.iter().chain(&b.instrs) { block_of[v.idx()] = BlockId(i as u32); } }
    let mut e = RangeCheckEliminator { ir, dominators, is_optimistic, block_of, known: HashMap::default(), pushed: vec![] };
    // The entry, and handlers of what it does.
    for (b, parent) in dominators.parent.iter().enumerate() { if parent.is_none() { e.block(BlockId(b as u32)); } }
}

impl RangeCheckEliminator<'_> {
    /// RangeCheckEliminator::calc_bounds, with the blocks that this one dominates.
    fn block(&mut self, b: BlockId) {
        let before = self.pushed.len();
        for (base, bound) in self.conditions(b) { self.push(base, bound); }
        for v in self.ir.block(b).instrs.clone() {
            let (Node::LoadIndexed { array, index, .. } | Node::StoreIndexed { array, index, .. }) = self.ir.instr(v).node else { continue };
            if self.is_in_range(array, index) { self.ir.instrs[v.idx()].needs_range_check = false; }
            for (base, bound) in self.after_check(array, index) { self.push(base, bound); }
        }
        self.join_checks(b);
        for next in self.dominators.children[b.idx()].clone() { self.block(next); }
        for base in self.pushed.drain(before..) { self.known.get_mut(&base).expect("pushed").pop(); }
    }

    fn push(&mut self, base: Base, mut bound: Bound) {
        let stack = self.known.entry(base).or_default();
        if let Some(last) = stack.last() { bound.and(last); }
        stack.push(bound);
        self.pushed.push(base);
    }

    fn constant(&self, v: Value) -> Option<i32> { match self.ir.instr(v).node { Node::Const(Const::Int(c)) => Some(c), _ => None } }

    /// The same number.
    fn term(&self, v: Value) -> Limit {
        match self.ir.instr(v).node {
            Node::Const(Const::Int(c)) => Limit { base: Base::Zero, offset: c as i64 },
            Node::ArrayLength(array) => self.length(array),
            _ => Limit { base: Base::Int(v), offset: 0 },
        }
    }
    fn length(&self, array: Value) -> Limit {
        match self.ir.instr(array).node {
            Node::NewArray { length, .. } if !matches!(self.ir.instr(length).node, Node::ArrayLength(_)) => self.term(length),
            _ => Limit { base: Base::Length(array), offset: 0 },
        }
    }

    /// `x + n` for a sum or a difference with a constant.
    fn sum(&self, v: Value) -> Option<(Value, i64)> {
        match self.ir.instr(v).node {
            Node::Arith { op: ArithOp::Add, x, y } => Some((x, self.constant(y)? as i64)),
            Node::Arith { op: ArithOp::Sub, x, y } => Some((x, -(self.constant(y)? as i64))),
            _ => None,
        }
    }

    fn bound(&self, v: Value) -> Bound { self.bound_in(v, &[], &mut HashMap::default()) }

    /// `phis`: the blocks of the phis that `v` is an operand of, or a part of one. What is
    /// known holds for an operand only if it can't have changed since the phi took it. That
    /// is if its block strictly dominates the phi's. `done` has the values that were
    /// asked for before; one that needs itself has no limits.
    fn bound_in(&self, v: Value, phis: &[BlockId], done: &mut HashMap<Value, Bound>) -> Bound {
        if let Some(c) = self.constant(v) { return Bound::between(c as i64, c as i64); }
        if self.ir.instr(v).ty != BasicType::Int { return Bound::default(); }
        if let Some(bound) = done.get(&v) { return bound.clone(); }
        done.insert(v, Bound::default());
        let mut bound = self.computed_bound(v, phis, done);
        let term = self.term(v);
        if phis.iter().all(|&p| self.is_before(v, p)) {
            if let Some(known) = self.known.get(&term.base).and_then(|k| k.last()).filter(|_| term.offset == 0) { bound.and(known); }
        }
        done.insert(v, bound.clone());
        bound
    }

    /// Whether the value stays the same as long as the block isn't left through its
    /// dominators.
    fn is_before(&self, v: Value, b: BlockId) -> bool {
        matches!(self.ir.instr(v).node, Node::Const(_)) || (self.block_of[v.idx()] != b && self.dominators.dominates(self.block_of[v.idx()], b))
    }

    /// RangeCheckEliminator::Visitor
    fn computed_bound(&self, v: Value, phis: &[BlockId], done: &mut HashMap<Value, Bound>) -> Bound {
        if let Some((x, n)) = self.sum(v) {
            let mut bound = self.bound_in(x, phis, done);
            bound.and(&Bound::exactly(self.term(x)));
            return bound.plus(n);
        }
        match self.ir.instr(v).node {
            Node::ArrayLength(array) => {
                let mut bound = Bound::between(0, MAX);
                bound.and(&Bound::exactly(self.length(array)));
                bound
            }
            Node::Arith { op: ArithOp::And, y, .. } if self.constant(y).is_some_and(|c| c >= 0) => Bound::between(0, self.constant(y).unwrap_or(0) as i64),
            Node::Arith { op: ArithOp::Rem, x, y } => {
                let mut bound = self.bound_in(x, phis, done);
                if bound.min() < 0 { return Bound::default(); }
                bound.lower = vec![Limit { base: Base::Zero, offset: 0 }];
                match self.constant(y) {
                    Some(c) => bound.and(&Bound::between(0, (c as i64).abs() - 1)),
                    None => if let Limit { base: base @ Base::Length(_), offset } = self.term(y) {
                        bound.and(&Bound { lower: vec![], upper: vec![Limit { base, offset: offset - 1 }] });
                    },
                }
                bound
            }
            Node::Arith { op: ArithOp::Sub, x, y } => {
                // Neither overflows if y isn't negative and not more than x.
                let (bound, y_term) = (self.bound_in(x, phis, done), self.term(y));
                let Some(least) = bound.lower.iter().find(|l| l.base == y_term.base) else { return Bound::default() };
                let least = least.offset - y_term.offset;
                if least < 0 || self.bound_in(y, phis, done).min() < 0 { return Bound::default(); }
                Bound { lower: vec![Limit { base: Base::Zero, offset: least }], upper: bound.upper }
            }
            Node::IfOp { then, otherwise, .. } => {
                let mut bound = self.bound_in(then, phis, done);
                bound.or(&self.bound_in(otherwise, phis, done));
                bound
            }
            Node::Phi { block, .. } if phis.len() < MAX_NESTED_PHIS => self.phi_bound(v, block, phis),
            _ => Bound::default(),
        }
    }

    fn phi_bound(&self, phi: Value, b: BlockId, phis: &[BlockId]) -> Bound {
        let block = self.ir.block(b);
        if !block.exception_states.is_empty() { return Bound::default(); }
        let phis = [phis, &[b]].concat();
        let (mut goes_up, mut goes_down) = (false, false);
        let mut bound: Option<Bound> = None;
        for &p in &block.preds {
            let v = self.ir.phi_operand(phi, p);
            if v == phi { continue; }
            if let Some((_, n)) = self.sum(v).filter(|s| s.0 == phi) {
                if !self.steps_in_range(phi, n, b, p) { return Bound::default(); }
                if n > 0 { goes_up = true; } else { goes_down = true; }
                continue;
            }
            let mut operand = self.bound_in(v, &phis, &mut HashMap::default());
            operand.and(&Bound::exactly(self.term(v)));
            // Of what they are relative to, there can be another value by now.
            let is_same = |l: &Limit| match l.base { Base::Zero => true, Base::Int(x) | Base::Length(x) => self.is_before(x, b) };
            operand.lower.retain(is_same);
            operand.upper.retain(is_same);
            match &mut bound { Some(bound) => bound.or(&operand), None => bound = Some(operand) }
        }
        let mut bound = bound.unwrap_or_default();
        if goes_up { bound.upper.clear(); }
        if goes_down { bound.lower.clear(); }
        bound
    }

    /// Whether adding `n` to a phi of the loop header `b` never overflows on the way to `p`,
    /// from which the loop starts again.
    fn steps_in_range(&self, phi: Value, n: i64, b: BlockId, p: BlockId) -> bool {
        let mut bound = Bound::default();
        let mut at = p;
        loop {
            for v in &self.ir.block(at).instrs {
                if let Node::LoadIndexed { index, .. } | Node::StoreIndexed { index, .. } = self.ir.instr(*v).node {
                    // It was less than a length.
                    if index == phi { bound.and(&Bound::between(0, MAX - 1)); }
                }
            }
            if at == b { return bound.can_add(n); }
            // Only what the condition says itself: more is known about the current place, which is another one.
            if let Some((x, cond, y)) = self.condition(at) {
                for (x, cond, y) in [(x, cond, y), (y, cond.mirror(), x)] {
                    if x == phi { bound.and(&related(cond, &Bound::exactly(self.term(y)))); }
                }
            }
            let Some(next) = self.dominators.parent[at.idx()] else { return false };
            at = next;
        }
    }

    /// The comparison of two ints that led to the block.
    fn condition(&self, b: BlockId) -> Option<(Value, Cond, Value)> {
        let &[p] = &self.ir.block(b).preds[..] else { return None };
        let End::If { cond, x, y, then, otherwise, .. } = self.ir.block(p).end else { return None };
        if then == otherwise || self.ir.instr(x).ty != BasicType::Int || !self.ir.block(b).exception_states.is_empty() { return None; }
        Some((x, if then == b { cond } else { cond.negate() }, y))
    }

    /// RangeCheckEliminator::process_if
    fn conditions(&self, b: BlockId) -> Vec<(Base, Bound)> {
        let Some((x, cond, y)) = self.condition(b) else { return vec![] };
        [(x, cond, y), (y, cond.mirror(), x)].into_iter().filter_map(|(x, cond, y)| {
            let Limit { base: base @ (Base::Int(_) | Base::Length(_)), offset: 0 } = self.term(x) else { return None };
            let mut other = self.bound(y);
            other.and(&Bound::exactly(self.term(y)));
            Some((base, related(cond, &other)))
        }).collect()
    }

    fn is_in_range(&self, array: Value, index: Value) -> bool {
        let bound = self.bound(index);
        if bound.min() < 0 { return false; }
        let length = self.length(array);
        let min_length = match length.base {
            Base::Zero => length.offset,
            Base::Int(n) => self.bound(n).min(),
            Base::Length(_) => self.known.get(&length.base).and_then(|k| k.last()).map_or(0, Bound::min),
        };
        let is_below = |l: &Limit| if l.base == Base::Zero { l.offset < min_length } else { l.base == length.base && l.offset < length.offset };
        bound.upper.iter().any(|l| is_below(l)
            || matches!(l.base, Base::Int(n) if self.bound(n).upper.iter().any(|m| is_below(&Limit { base: m.base, offset: m.offset + l.offset }))))
    }

    /// What is known once an access has succeeded.
    fn after_check(&self, array: Value, index: Value) -> Vec<(Base, Bound)> {
        let length = self.length(array);
        let below = |n: i64| Bound {
            lower: vec![Limit { base: Base::Zero, offset: -n }],
            upper: vec![Limit { base: length.base, offset: length.offset - 1 - n }],
        };
        if let Some(c) = self.constant(index) {
            return if length.offset == 0 { vec![(length.base, Bound { lower: vec![Limit { base: Base::Zero, offset: c as i64 + 1 }], upper: vec![] })] } else { vec![] };
        }
        let mut all = vec![];
        if let Limit { base, offset: 0 } = self.term(index) { all.push((base, below(0))); }
        // Subtracting n from what isn't negative doesn't overflow.
        if let Some((x, n)) = self.sum(index).filter(|s| s.1 > 0) {
            if let Limit { base, offset: 0 } = self.term(x) { all.push((base, below(n))); }
        }
        all
    }

    /// RangeCheckEliminator::in_block_motion: check the least and the greatest index of
    /// several accesses to an array once, before the first. If that fails, the interpreter
    /// finds out which one is wrong.
    fn join_checks(&mut self, b: BlockId) {
        let accesses: Vec<Access> = self.ir.block(b).instrs.iter().filter_map(|&instr| {
            let (Node::LoadIndexed { array, index, .. } | Node::StoreIndexed { array, index, .. }) = self.ir.instr(instr).node else { return None };
            if !self.ir.instr(instr).needs_range_check { return None; }
            let (mut index, mut offset) = (index, 0i32);
            while let Some((x, n)) = self.sum(index) { (index, offset) = (x, offset.wrapping_add(n as i32)); }
            Some(Access { array, index, offset, instr })
        }).collect();
        let mut groups: Vec<Vec<Access>> = vec![];
        for a in accesses {
            let is_constant = |v| self.constant(v).is_some();
            let same = |g: &&mut Vec<Access>| g[0].array == a.array && (g[0].index == a.index || (is_constant(g[0].index) && is_constant(a.index)));
            match groups.iter_mut().find(same) { Some(g) => g.push(a), None => groups.push(vec![a]) }
        }
        for group in groups {
            let first = group[0].instr;
            if self.constant(group[0].index).is_some() {
                let indices: Vec<_> = group.iter().filter_map(|a| self.constant(a.index)).collect();
                let (least, greatest) = (indices.iter().min(), indices.iter().max().copied().unwrap_or(0));
                if !self.is_optimistic || group.len() < 2 || least.is_none_or(|&l| l < 0) { continue; }
                let mut check = Inserter { e: self, block: b, before: first };
                let (index, length) = (check.int(greatest), check.length(group[0].array));
                check.predicate(Cond::Ge, false, index, length);
            } else {
                let offsets = || group.iter().map(|a| a.offset);
                let (least, greatest) = (offsets().min().unwrap_or(0), offsets().max().unwrap_or(0));
                // Then the least index can't be valid by an overflow if the greatest is. Two
                // comparisons take the place of the others.
                let is_exact = greatest as i64 - least as i64 <= 1 << 31;
                if !self.is_optimistic || group.len() < 3 || !is_exact { continue; }
                let mut check = Inserter { e: self, block: b, before: first };
                let length = check.length(group[0].array);
                let last = check.plus(group[0].index, greatest);
                check.predicate(Cond::Ge, true, last, length);
                let (first_index, zero) = (check.plus(group[0].index, least), check.int(0));
                check.predicate(Cond::Lt, false, first_index, zero);
            }
            for a in &group { self.ir.instrs[a.instr.idx()].needs_range_check = false; }
        }
    }
}

/// The limits of an int that is related to one with `other`.
fn related(cond: Cond, other: &Bound) -> Bound {
    let shift = |all: &[Limit], n: i64| all.iter().map(|l| Limit { offset: l.offset + n, ..*l }).collect();
    match cond {
        Cond::Eq => other.clone(),
        Cond::Ne => Bound::default(),
        Cond::Lt => Bound { lower: vec![], upper: shift(&other.upper, -1) },
        Cond::Le => Bound { lower: vec![], upper: shift(&other.upper, 0) },
        Cond::Gt => Bound { lower: shift(&other.lower, 1), upper: vec![] },
        Cond::Ge => Bound { lower: shift(&other.lower, 0), upper: vec![] },
    }
}

/// New instructions in front of an array access, with the state before it.
struct Inserter<'a, 'b> { e: &'a mut RangeCheckEliminator<'b>, block: BlockId, before: Value }

impl Inserter<'_, '_> {
    fn insert(&mut self, ty: BasicType, node: Node) -> Value {
        let ir = &mut *self.e.ir;
        let access = ir.instr(self.before);
        let state = access.before.expect("the state before an array access");
        let instr = Instr { state: Some(state), before: Some(state), deoptimizes: true, ..Instr::new(ty, node, access.scope, access.bci) };
        let v = ir.add_instr(instr);
        self.e.block_of.push(self.block);
        let instrs = &mut ir.blocks[self.block.idx()].instrs;
        let at = instrs.iter().position(|&i| i == self.before).expect("an instruction of the block");
        instrs.insert(at, v);
        v
    }
    fn int(&mut self, n: i32) -> Value { self.insert(BasicType::Int, Node::Const(Const::Int(n))) }
    fn plus(&mut self, x: Value, n: i32) -> Value {
        if n == 0 { return x; }
        let y = self.int(n);
        self.insert(BasicType::Int, Node::Arith { op: ArithOp::Add, x, y })
    }
    fn length(&mut self, array: Value) -> Value { self.insert(BasicType::Int, Node::ArrayLength(array)) }
    fn predicate(&mut self, cond: Cond, unsigned: bool, x: Value, y: Value) {
        self.insert(BasicType::Void, Node::RangeCheckPredicate { cond, unsigned, x, y });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_overflow() {
        let n = Base::Int(Value(0));
        // 0 <= x < n: x + 1 can't overflow, x + 2 can, and then it is negative.
        let x = Bound { lower: vec![Limit { base: Base::Zero, offset: 0 }], upper: vec![Limit { base: n, offset: -1 }] };
        assert_eq!((x.plus(1).min(), x.plus(2).min(), x.plus(-3).min()), (1, MIN, -3));
        assert_eq!(x.plus(2).upper, [Limit { base: n, offset: 1 }]);
        // x > n: x - 1 can't overflow, x - 2 can, and then it is very large.
        let x = Bound { lower: vec![Limit { base: n, offset: 1 }], upper: vec![Limit { base: Base::Zero, offset: 7 }] };
        assert_eq!((x.plus(-1).upper.len(), x.plus(-2).upper.len(), x.plus(-2).lower.len()), (1, 0, 1));
    }
}
