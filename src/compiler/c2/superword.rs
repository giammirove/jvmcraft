//! Loops that work on whole vectors (share/opto/superword.cpp).
//!
//! HotSpot unrolls a loop as often as a vector has elements, and then looks for operations of the
//! copies that go together. The copies of `unroll` are always the same operations, so here a main
//! loop with one iteration takes the vector operations at once. The conditions are the same:
//! accesses that are next to each other, and none that would have to see another one of the
//! same vector.
//!
//! HotSpot leaves loops with branches alone. Here both ways of one that only chooses values are done,
//! and each element takes its own (if-conversion: Allen, Kennedy, Porterfield and Warren, "Conversion
//! of control dependence to data dependence", POPL 1983).

use super::graph::{Alias, Cell, Extra, Graph, NodeId, Op, Test, VectorOp};
use super::loops::*;
use super::memory::{BASE, CONTROL, MEMORY, OFFSET, VALUE};
use super::types::{Kind, Lane, Type};
use super::unroll::{main_limit, set_limit, Body};
use crate::compiler::ci::Ci;
use fxhash::{FxHashMap as HashMap, FxHashSet as HashSet};

const NONE: NodeId = NodeId::NONE;

/// MaxVectorSize, with AVX2 or in WebAssembly.
const VECTOR_BYTES: u32 = if cfg!(target_family = "wasm") { 16 } else { 32 };

/// How the elements of a value are made.
#[derive(Copy, Clone, Debug)]
enum Step {
    /// It is the same in each iteration.
    Same,
    /// So is what a load gives, if no store in the loop changes it.
    SameLoad,
    /// The number that the loop counts.
    Counter,
    /// What the phi of a reduction has.
    Accumulator,
    Load(Cell),
    /// The operand itself.
    Cast,
    Unary(VectorOp),
    /// Of longs, which AVX2 has no instruction for.
    ShiftRight(u8),
    Binary(VectorOp),
    /// Of the first operand's elements, which are of another kind.
    Convert { from: Lane, signed: bool },
    /// One of two, by a comparison with elements of `mask`.
    Select { condition: NodeId, mask: Lane, no: NodeId, yes: NodeId },
}

/// A value that adds up over the iterations.
struct Reduction {
    phi: NodeId,
    op: VectorOp,
    /// The same as an operation on single values.
    scalar: Op,
    kind: Kind,
    /// The values from the phi to what goes back to it.
    chain: Vec<NodeId>,
}

pub(super) struct Plan {
    /// Elements in each vector.
    count: u8,
    steps: HashMap<(NodeId, Lane), Step>,
    /// The stores, and what kind of elements they store.
    stores: Vec<(NodeId, Lane)>,
    reductions: Vec<Reduction>,
    /// The branches in the loop, which vectors don't need, and their ways.
    branches: Vec<NodeId>,
    ways: HashSet<NodeId>,
}

/// Where the ways of a branch meet: that, and the input of the region that comes from its true way.
type Diamonds = HashMap<NodeId, (NodeId, usize)>;

/// The branches between `from` and the end of the loop, if all of them only choose between values.
fn diamonds(g: &Graph, body: &Body, from: NodeId, end: NodeId) -> Option<Diamonds> {
    /// The branch at the start of the way that `at` is the end of, and which one it is.
    fn start(g: &Graph, body: &Body, mut at: NodeId, found: &mut Diamonds) -> Option<(NodeId, bool)> {
        loop {
            if !body.is_inside.contains(&at) { return None; }
            match g.op(at) { Op::IfProj(which) => return Some((g.input(at, 0), which)), Op::Region => at = diamond(g, body, at, found)?, _ => return None }
        }
    }
    /// The control before the branch whose ways meet in `region`.
    fn diamond(g: &Graph, body: &Body, region: NodeId, found: &mut Diamonds) -> Option<NodeId> {
        let &[_, x, y] = &g.node(region).ins[..] else { return None };
        let ((x, x_is_yes), (y, y_is_yes)) = (start(g, body, x, found)?, start(g, body, y, found)?);
        if x != y || x_is_yes == y_is_yes || g.op(x) != Op::If { return None; }
        found.insert(region, (x, if x_is_yes { 1 } else { 2 }));
        Some(g.input(x, 0))
    }
    let mut found = HashMap::default();
    let mut at = g.input(end, 0);
    while at != from { at = if g.op(at) == Op::Region { diamond(g, body, at, &mut found)? } else { return None }; }
    // The branch, its ways, and the region; the head, the end, and the way back.
    (body.nodes.iter().filter(|&&n| g.op(n).is_cfg()).count() == 4 * found.len() + 3).then_some(found)
}

/// `scale * i + constant` and each of the terms so many times.
#[derive(Clone, Debug, PartialEq)]
struct Linear { scale: i64, constant: i64, terms: Vec<(NodeId, i64)> }

impl Linear {
    fn times(mut self, by: i64) -> Self {
        self.scale = self.scale.wrapping_mul(by);
        self.constant = self.constant.wrapping_mul(by);
        for t in &mut self.terms { t.1 = t.1.wrapping_mul(by); }
        self
    }
    fn plus(mut self, other: Self) -> Self {
        self.scale = self.scale.wrapping_add(other.scale);
        self.constant = self.constant.wrapping_add(other.constant);
        for (n, by) in other.terms {
            match self.terms.iter_mut().find(|t| t.0 == n) { Some(t) => t.1 = t.1.wrapping_add(by), None => self.terms.push((n, by)) }
        }
        self.terms.retain(|t| t.1 != 0);
        self.terms.sort_unstable();
        self
    }
}

/// The elements of an array as they are stored, and whether a load keeps their sign.
fn lane_of(cell: Cell) -> Option<(Lane, bool)> {
    Some(match cell {
        Cell::Byte => (Lane::Byte, true), Cell::Bool | Cell::UByte => (Lane::Byte, false),
        Cell::Short => (Lane::Short, true), Cell::Char => (Lane::Short, false),
        Cell::Int => (Lane::Int, true), Cell::Long => (Lane::Long, true), Cell::Float => (Lane::Float, true), Cell::Double => (Lane::Double, true),
        _ => return None,
    })
}

struct Finder<'a> { g: &'a Graph, body: &'a Body, c: &'a Counter, steps: HashMap<(NodeId, Lane), Step>, accumulators: HashSet<NodeId>, diamonds: Diamonds }

impl Finder<'_> {
    fn is_inside(&self, n: NodeId) -> bool { self.body.is_inside.contains(&n) }
    fn is_counter(&self, n: NodeId) -> bool { n == self.c.phi || matches!(self.g.op(n), Op::Cast(Kind::Int)) && self.is_counter(self.g.input(n, 1)) }

    /// VPointer: an int or a long as a sum. None if it isn't one that the loop counts.
    fn linear(&self, n: NodeId) -> Option<Linear> {
        let g = self.g;
        if self.is_counter(n) { return Some(Linear { scale: 1, constant: 0, terms: vec![] }); }
        if let Some(c) = g.constant(n) { return Some(Linear { scale: 0, constant: c, terms: vec![] }); }
        let (x, y) = (g.input(n, 1), g.input(n, 2));
        match g.op(n) {
            Op::Add(num) if num.is_integer() => Some(self.linear(x)?.plus(self.linear(y)?)),
            Op::Sub(num) if num.is_integer() => Some(self.linear(x)?.plus(self.linear(y)?.times(-1))),
            Op::Shl(num) if g.constant(y).is_some_and(|c| (0..num.bits() as i64).contains(&c)) => Some(self.linear(x)?.times(1 << g.constant(y)?)),
            Op::Mul(num) if num.is_integer() && g.constant(y).is_some() => Some(self.linear(x)?.times(g.constant(y)?)),
            // The sum of ints can overflow, but both of two that aren't negative have the
            // difference that they seem to have.
            Op::Convert(Kind::Int, Kind::Long) if self.is_inside(n) && (self.is_counter(x) || g.ty(n).as_range().is_some_and(|r| r.lo >= 0) && !self.is_told_by_branch(x)) => self.linear(x),
            // What a branch in the loop has told isn't so for all elements.
            Op::Cast(Kind::Int | Kind::Long) if self.is_inside(n) => if self.is_in_branch(n) { None } else { self.linear(x) },
            _ if self.is_inside(n) => None,
            _ => Some(Linear { scale: 0, constant: 0, terms: vec![(n, 1)] }),
        }
    }
    /// Whether the type of an index comes from a branch in the loop.
    fn is_told_by_branch(&self, n: NodeId) -> bool {
        if !self.is_inside(n) || self.diamonds.is_empty() { return false; }
        match self.g.op(n) {
            Op::Cast(_) => self.is_in_branch(n) || self.is_told_by_branch(self.g.input(n, 1)),
            Op::Add(_) | Op::Sub(_) | Op::Mul(_) | Op::Shl(_) => [1, 2].iter().any(|&i| self.is_told_by_branch(self.g.input(n, i))),
            Op::Phi => n != self.c.phi,
            _ => true,
        }
    }
    fn is_in_branch(&self, n: NodeId) -> bool {
        let control = self.g.input(n, CONTROL);
        control.is_some() && self.is_inside(control) && control != self.body.head
    }
    /// Whether a load in the loop, that each iteration does, has the same address in all of them.
    fn is_same_place_always(&self, n: NodeId) -> bool {
        let (g, control) = (self.g, self.g.input(n, CONTROL));
        if control.is_some() && self.is_inside(control) && control != self.body.head { return false; }
        let base = g.input(n, BASE);
        base.is_some() && !self.is_inside(base) && self.linear(g.input(n, OFFSET)).is_some_and(|at| at.scale == 0)
    }
    /// Whether each iteration does the load `n` or the same one in the other way of a branch: then no
    /// element is read whose check wouldn't be passed.
    fn is_always_done(&self, n: NodeId, at: &Linear) -> bool {
        let (g, way) = (self.g, self.g.input(n, CONTROL));
        if way == self.body.head { return true; }
        let Op::IfProj(which) = g.op(way) else { return false };
        let branch = g.input(way, 0);
        let mut control = g.input(g.input(g.input(self.body.head, BACK), 0), 0);
        loop {
            let Some(&(other, _)) = self.diamonds.get(&control) else { return false };
            if other == branch { break; }
            control = g.input(other, 0);
        }
        let Op::Load(cell, _) = g.op(n) else { return false };
        g.projection_of_branch(branch, !which).is_some_and(|other| g.outs(other).iter().any(|&o| {
            g.op(o) == g.op(n) && g.input(o, CONTROL) == other && g.input(o, BASE) == g.input(n, BASE) && self.adjacent(o, 1 << cell.log2_size()).as_ref() == Some(at)
        }))
    }
    /// Of a phi where ways meet, or a CMove: the condition, and the values if it is false and true.
    fn choice(&self, n: NodeId) -> Option<[NodeId; 3]> {
        let g = self.g;
        match g.op(n) {
            Op::CMove(_) => Some([g.input(n, 1), g.input(n, 2), g.input(n, 3)]),
            Op::Phi => self.diamonds.get(&g.input(n, 0)).map(|&(branch, yes)| [g.input(branch, 1), g.input(n, 3 - yes), g.input(n, yes)]),
            _ => None,
        }
    }
    /// The comparison of a choice between elements of `lane`.
    fn find_condition(&mut self, condition: NodeId, lane: Lane) -> Option<Lane> {
        let g = self.g;
        if !matches!(g.op(condition), Op::Bool(_)) { return None; }
        let cmp = g.input(condition, 1);
        let mask = match g.op(cmp) { Op::Cmp(Kind::Int) => Lane::Int, Op::Cmp(Kind::Long) => Lane::Long, _ => return None };
        if mask.log2_size() > lane.log2_size() { return None; }
        self.find(g.input(cmp, 1), mask)?;
        self.find(g.input(cmp, 2), mask)?;
        Some(mask)
    }
    /// Where a load or a store is, if each iteration goes on where the last one stopped.
    fn adjacent(&self, access: NodeId, bytes: i64) -> Option<Linear> {
        let g = self.g;
        // Its check is done before the loop.
        if self.is_inside(g.input(access, BASE)) || !g.input(access, BASE).is_some() { return None; }
        self.linear(g.input(access, OFFSET)).filter(|at| at.scale.checked_mul(self.c.stride) == Some(bytes))
    }

    /// How `n` is made with elements of this kind, and all that it needs (SuperWord::implemented,
    /// and compute_vector_element_type).
    fn find(&mut self, n: NodeId, lane: Lane) -> Option<()> {
        if self.steps.contains_key(&(n, lane)) { return Some(()); }
        let g = self.g;
        if g.ty(n).kind()? != lane.kind() { return None; }
        let input = |i: usize| if i < g.node(n).ins.len() { g.input(n, i) } else { NONE };
        let (x, y) = (input(1), input(2));
        let is_narrow = matches!(lane, Lane::Byte | Lane::Short);
        let is_int = matches!(lane, Lane::Int | Lane::Long);
        let count = |most: i64| g.constant(y).filter(|c| (0..most).contains(c)).map(|c| c as u8);
        let bits = 8 << lane.log2_size();
        let step = match g.op(n) {
            _ if !self.is_inside(n) => Step::Same,
            _ if self.accumulators.contains(&n) => Step::Accumulator,
            _ if self.is_counter(n) => if lane == Lane::Int && self.c.stride.unsigned_abs() <= 15 { Step::Counter } else { return None },
            Op::Phi | Op::CMove(_) => {
                let [condition, no, yes] = self.choice(n)?;
                let mask = self.find_condition(condition, lane)?;
                self.find(no, lane)?;
                self.find(yes, lane)?;
                Step::Select { condition, mask, no, yes }
            }
            // What a check has told of it.
            Op::Cast(k) if g.ty(x).kind() == Some(k) => { self.find(x, lane)?; Step::Cast }
            Op::Load(cell, alias) if alias != Alias::RAW => {
                let (stored, signed) = lane_of(cell)?;
                if stored == lane && self.is_same_place_always(n) { self.steps.insert((n, lane), Step::SameLoad); return Some(()); }
                let at = self.adjacent(n, 1 << stored.log2_size())?;
                if g.input(n, CONTROL).is_some() && self.is_inside(g.input(n, CONTROL)) && !self.is_always_done(n, &at) { return None; }
                if stored == lane { Step::Load(cell) } else {
                    if lane != Lane::Int { return None; }
                    self.steps.insert((n, stored), Step::Load(cell));
                    Step::Convert { from: stored, signed }
                }
            }
            Op::Add(_) => Step::Binary(VectorOp::Add),
            Op::Sub(_) => Step::Binary(VectorOp::Sub),
            Op::Mul(_) if !matches!(lane, Lane::Byte | Lane::Long) => Step::Binary(VectorOp::Mul),
            Op::Div(_) if lane.kind().is_float() => Step::Binary(VectorOp::Div),
            Op::And(_) => Step::Binary(VectorOp::And),
            Op::Or(_) => Step::Binary(VectorOp::Or),
            Op::Xor(_) => Step::Binary(VectorOp::Xor),
            Op::Min(_) if lane == Lane::Int => Step::Binary(VectorOp::Min),
            Op::Max(_) if lane == Lane::Int => Step::Binary(VectorOp::Max),
            // What comes from above isn't there in narrow elements.
            Op::Shl(_) if is_int => Step::Unary(VectorOp::Shl(count(bits)?)),
            Op::Shr(_) if lane == Lane::Int => Step::Unary(VectorOp::Shr(count(bits)?)),
            Op::Shr(_) if lane == Lane::Long => Step::ShiftRight(count(bits)?),
            Op::Ushr(_) if is_int => Step::Unary(VectorOp::Ushr(count(bits)?)),
            Op::Sqrt => Step::Unary(VectorOp::Sqrt),
            Op::Convert(Kind::Int, _) if !is_narrow => { self.find(x, Lane::Int)?; Step::Convert { from: Lane::Int, signed: true } }
            Op::Convert(Kind::Float, Kind::Double) => { self.find(x, Lane::Float)?; Step::Convert { from: Lane::Float, signed: true } }
            _ => return None,
        };
        if let Step::Unary(_) | Step::Binary(_) | Step::ShiftRight(_) = step { self.find(x, lane)?; }
        if let Step::Binary(_) = step { self.find(y, lane)?; }
        self.steps.insert((n, lane), step);
        Some(())
    }

    /// Whether `n` is what the phi of a reduction has, after some more of `op` or as it was, and
    /// the values from there to `n` (PhaseIdealLoop::mark_reductions). An element of a vector that
    /// takes no part keeps what it has.
    fn accumulates(&self, n: NodeId, phi: NodeId, op: Op, chain: &mut Vec<NodeId>) -> bool {
        if n == phi || chain.contains(&n) { return true; }
        if !self.is_inside(n) { return false; }
        let known = chain.len();
        chain.push(n);
        let is_part = if let Some([_, no, yes]) = self.choice(n) {
            self.accumulates(no, phi, op, chain) && self.accumulates(yes, phi, op, chain)
        } else {
            let of = self.g.op(n);
            let is_less = matches!((op, of), (Op::Add(k), Op::Sub(of)) if k == of);
            (of == op || is_less) && (self.accumulates(self.g.input(n, 1), phi, op, chain) || !is_less && self.accumulates(self.g.input(n, 2), phi, op, chain))
        };
        if !is_part { chain.truncate(known); }
        is_part
    }
    /// The first operation of a sum.
    fn first_operation(&self, mut n: NodeId, phi: NodeId) -> Option<Op> {
        while let Some([_, no, yes]) = self.choice(n) { n = if no == phi { yes } else { no }; }
        Some(match self.g.op(n) { Op::Sub(k) => Op::Add(k), op => op })
    }
    fn reduction(&self, phi: NodeId) -> Option<Reduction> {
        let g = self.g;
        let last = g.input(phi, BACK);
        let scalar = self.first_operation(last, phi)?;
        // The order matters for floating-point values.
        let (op, kind) = match scalar {
            Op::Add(k) if k.is_integer() => (VectorOp::Add, k),
            Op::And(k) => (VectorOp::And, k),
            Op::Or(k) => (VectorOp::Or, k),
            Op::Xor(k) => (VectorOp::Xor, k),
            Op::Mul(Kind::Int) => (VectorOp::Mul, Kind::Int),
            Op::Min(Kind::Int) => (VectorOp::Min, Kind::Int),
            Op::Max(Kind::Int) => (VectorOp::Max, Kind::Int),
            _ => return None,
        };
        // Nothing else in the loop sees what it has in between.
        let mut chain = vec![];
        if last == phi || !self.accumulates(last, phi, scalar, &mut chain) { return None; }
        let is_part = |n: NodeId, user: NodeId| chain.contains(&user) || n == last && (user == phi || !self.is_inside(user));
        if !chain.iter().chain([&phi]).all(|&n| g.outs(n).iter().all(|&o| is_part(n, o))) { return None; }
        // A sum isn't what is added to itself.
        let is_once = |n: NodeId| self.choice(n).is_some() || [1, 2].iter().filter(|&&i| { let x = g.input(n, i); x == phi || chain.contains(&x) }).count() == 1;
        let is_sum = chain.iter().all(|&n| is_once(n));
        is_sum.then_some(Reduction { phi, op, scalar, kind, chain })
    }
}

/// None: something in the loop has to be done one by one.
pub(super) fn plan(g: &Graph, l: &Loops, body: &Body, c: &Counter, vm: &Ci) -> Option<Plan> {
    if c.stride <= 0 || !(cfg!(target_family = "wasm") || processor_has!("avx2")) { return None; }
    let end = g.input(g.input(body.head, BACK), 0);
    let diamonds = diamonds(g, body, body.head, end)?;
    let branches: Vec<_> = diamonds.values().map(|d| d.0).collect();
    let ways = branches.iter().flat_map(|&b| g.outs(b)).chain(diamonds.keys()).copied().collect();

    let mut f = Finder { g, body, c, steps: HashMap::default(), accumulators: HashSet::default(), diamonds };
    let (mut reductions, mut order) = (vec![], HashMap::default());
    let mut last_values = vec![g.input(c.phi, BACK)];
    for &phi in body.phis.iter().filter(|&&p| p != c.phi) {
        last_values.push(g.input(phi, BACK));
        let Type::Memory(alias) = g.node(phi).declared else {
            let r = f.reduction(phi)?;
            f.accumulators.insert(phi);
            reductions.push(r);
            continue;
        };
        // The stores to this part of the memory, by their order.
        let (mut states, mut state) = (vec![], g.memory_at(g.input(phi, BACK), alias));
        while state != phi {
            if !matches!(g.op(state), Op::Store(..)) || !f.is_inside(state) { return None; }
            states.push(state);
            state = g.memory_at(g.input(state, MEMORY), alias);
        }
        order.insert(phi, 0);
        for (i, &s) in states.iter().rev().enumerate() { order.insert(s, i + 1); }
    }
    // Behind the loop only what the last iteration leaves is known.
    if body.uses_outside(g, l).iter().any(|&(user, i, _)| !g.op(g.input(user, i)).is_cfg() && !last_values.contains(&g.input(user, i))) { return None; }

    let mut stores = vec![];
    for &n in &body.nodes {
        let Op::Store(cell, alias) = g.op(n) else { continue };
        let (lane, _) = lane_of(cell)?;
        if alias == Alias::RAW || !order.contains_key(&n) { return None; }
        f.adjacent(n, 1 << lane.log2_size())?;
        f.find(g.input(n, VALUE), lane)?;
        stores.push((n, lane));
    }
    for r in &reductions { f.find(g.input(r.phi, BACK), if r.kind == Kind::Long { Lane::Long } else { Lane::Int })?; }
    if stores.is_empty() && reductions.is_empty() { return None; }
    let widest = f.steps.keys().map(|&(_, lane)| lane).chain(stores.iter().map(|s| s.1)).map(Lane::log2_size).max()?;
    let count = VECTOR_BYTES >> widest;
    // No vector has less than 4 bytes.
    let narrowest = f.steps.keys().map(|&(_, lane)| lane).chain(stores.iter().map(|s| s.1)).map(Lane::log2_size).min()?;
    if count << narrowest < 4 { return None; }

    // VLoopDependencyGraph: an access that comes before another one in the loop's body does so now for
    // all elements of the vector. So it must not be of what the other one does in an iteration
    // before. Different arrays don't overlap, and of the same one the offsets tell.
    let mut accesses = vec![];
    for (&(n, _), &step) in &f.steps {
        if let Step::Load(cell) = step {
            let Op::Load(_, alias) = g.op(n) else { unreachable!("{n:?} is a load") };
            accesses.push((n, alias, order.get(&g.memory_at(g.input(n, MEMORY), alias)).copied(), false, 1i64 << cell.log2_size()));
        }
    }
    accesses.extend(stores.iter().map(|&(n, lane)| {
        let Op::Store(_, alias) = g.op(n) else { unreachable!("{n:?} is a store") };
        (n, alias, Some(order[&n]), true, 1i64 << lane.log2_size())
    }));
    // Two arrays that are known.
    let are_different = |x: NodeId, y: NodeId| {
        let [x, y] = [x, y].map(|n| g.ty(g.uncast(g.input(n, BASE))).as_object());
        x.zip(y).is_some_and(|(x, y)| !vm.is_same_object(x, Some(y)))
    };
    for (&(n, _), &step) in &f.steps {
        let (Step::SameLoad, Op::Load(_, alias)) = (step, g.op(n)) else { continue };
        if stores.iter().any(|&(store, _)| matches!(g.op(store), Op::Store(_, other) if alias.overlaps(other)) && !are_different(n, store)) { return None; }
    }
    for &(x, alias, x_order, _, bytes) in &accesses {
        for &(y, other, y_order, is_store, other_bytes) in &accesses {
            if x == y || !alias.overlaps(other) || are_different(x, y) { continue; }
            if !is_store && !matches!(g.op(x), Op::Store(..)) { continue; }
            // A load has the number of the store that it sees, and comes behind it.
            let is_first = match (x_order?, y_order?) { (x, y) if x == y => !is_store, (x, y) => x < y };
            if !is_first { continue; }
            let (at_x, at_y) = (f.adjacent(x, bytes)?, f.adjacent(y, other_bytes)?);
            if bytes != other_bytes || at_x.terms != at_y.terms { return None; }
            let distance = at_x.constant.wrapping_sub(at_y.constant);
            if distance % bytes != 0 || (-(count as i64) + 1..0).contains(&(distance / bytes)) { return None; }
        }
    }
    Some(Plan { count: count as u8, steps: f.steps, stores, reductions, branches, ways })
}

/// The value that changes nothing.
fn identity(op: VectorOp, kind: Kind) -> i64 {
    match op { VectorOp::Mul => 1, VectorOp::And => -1, VectorOp::Min => kind.max(), VectorOp::Max => kind.min(), _ => 0 }
}

/// A node that the rules see later.
fn add(g: &mut Graph, op: Op, ins: &[NodeId], ty: Type) -> NodeId {
    let n = g.add(op, ins, ty);
    g.enqueue(n);
    n
}

struct Maker<'a> { plan: &'a Plan, head: NodeId, counter: NodeId, stride: i8, made: HashMap<(NodeId, Lane), NodeId> }

impl Maker<'_> {
    /// VTransform::apply, for one value.
    fn vector(&mut self, g: &mut Graph, n: NodeId, lane: Lane) -> NodeId {
        if let Some(&known) = self.made.get(&(n, lane)) { return known; }
        let ty = Type::Vector(lane, self.plan.count);
        let input = |g: &Graph, i: usize| if i < g.node(n).ins.len() { g.input(n, i) } else { NONE };
        let (x, y) = (input(g, 1), input(g, 2));
        let new = match self.plan.steps[&(n, lane)] {
            Step::Same | Step::SameLoad => add(g, Op::Vector(VectorOp::Replicate), &[NONE, n], ty),
            Step::Counter => { let (by, first) = (self.stride, self.counter); add(g, Op::Vector(VectorOp::Index(by)), &[NONE, first], ty) }
            Step::Cast => self.vector(g, x, lane),
            Step::Accumulator => unreachable!("{n:?} was made first"),
            Step::Load(_) => {
                let Op::Load(_, alias) = g.op(n) else { unreachable!("{n:?} is a load") };
                let mut ins = g.node(n).ins.clone();
                ins[OFFSET] = self.without_branches(g, ins[OFFSET]);
                if self.plan.ways.contains(&ins[CONTROL]) { ins[CONTROL] = self.head; }
                let new = add(g, Op::Load(Cell::Vector(lane, self.plan.count), alias), &ins, ty);
                if is_pinned(g, n) { g.nodes[new.idx()].extra = Extra::Pinned; }
                new
            }
            // (x >>> by ^ sign) - sign, where sign is the bit that the sign has gone to.
            Step::ShiftRight(by) => {
                let x = self.vector(g, x, lane);
                let sign = g.integer(Kind::Long, (i64::MIN as u64 >> by) as i64);
                let sign = add(g, Op::Vector(VectorOp::Replicate), &[NONE, sign], ty);
                let shifted = add(g, Op::Vector(VectorOp::Ushr(by)), &[NONE, x], ty);
                let flipped = add(g, Op::Vector(VectorOp::Xor), &[NONE, shifted, sign], ty);
                add(g, Op::Vector(VectorOp::Sub), &[NONE, flipped, sign], ty)
            }
            Step::Unary(op) => { let x = self.vector(g, x, lane); add(g, Op::Vector(op), &[NONE, x], ty) }
            Step::Binary(op) => { let (x, y) = (self.vector(g, x, lane), self.vector(g, y, lane)); add(g, Op::Vector(op), &[NONE, x, y], ty) }
            Step::Select { condition, mask, no, yes } => {
                let (no, yes) = (self.vector(g, no, lane), self.vector(g, yes, lane));
                self.select(g, condition, mask, lane, no, yes)
            }
            Step::Convert { from, signed } => {
                // A load has both kinds itself.
                let x = if let Op::Load(..) = g.op(n) { n } else { x };
                let x = self.vector(g, x, from);
                add(g, Op::Vector(VectorOp::Convert { signed }), &[NONE, x], ty)
            }
        };
        self.made.insert((n, lane), new);
        new
    }
    /// The same number without what a branch in the loop has told of it.
    fn without_branches(&self, g: &mut Graph, n: NodeId) -> NodeId {
        match g.op(n) {
            Op::Cast(_) if self.plan.ways.contains(&g.input(n, CONTROL)) => { let x = g.input(n, 1); self.without_branches(g, x) }
            Op::Add(_) | Op::Sub(_) | Op::Mul(_) | Op::Shl(_) | Op::Convert(..) | Op::Cast(_) => {
                let mut ins = g.node(n).ins.clone();
                for i in &mut ins[1..] { *i = self.without_branches(g, *i); }
                if ins == g.node(n).ins { return n; }
                let (op, kind) = (g.op(n), g.ty(n).kind().expect("a number"));
                add(g, op, &ins, Type::any(kind))
            }
            _ => n,
        }
    }
    /// What a reduction has in `n` more than in its phi. None: nothing.
    fn addend(&mut self, g: &mut Graph, r: &Reduction, n: NodeId, lane: Lane) -> Option<NodeId> {
        if n == r.phi { return None; }
        let ty = Type::Vector(lane, self.plan.count);
        let is_part = |x: NodeId| x == r.phi || r.chain.contains(&x);
        let Step::Select { condition, mask, no, yes } = self.plan.steps[&(n, lane)] else {
            let (x, y) = (g.input(n, 1), g.input(n, 2));
            let (part, other) = if is_part(x) { (x, y) } else { (y, x) };
            let before = self.addend(g, r, part, lane);
            let other = self.vector(g, other, lane);
            let is_less = matches!(g.op(n), Op::Sub(_));
            return Some(match before {
                None if !is_less => other,
                before => {
                    let before = before.unwrap_or_else(|| self.nothing(g, r, lane));
                    add(g, Op::Vector(if is_less { VectorOp::Sub } else { r.op }), &[NONE, before, other], ty)
                }
            });
        };
        let [no, yes] = [no, yes].map(|v| self.addend(g, r, v, lane).unwrap_or_else(|| self.nothing(g, r, lane)));
        Some(self.select(g, condition, mask, lane, no, yes))
    }
    fn nothing(&self, g: &mut Graph, r: &Reduction, lane: Lane) -> NodeId {
        let nothing = g.integer(r.kind, identity(r.op, r.kind));
        add(g, Op::Vector(VectorOp::Replicate), &[NONE, nothing], Type::Vector(lane, self.plan.count))
    }
    fn select(&mut self, g: &mut Graph, condition: NodeId, mask: Lane, lane: Lane, no: NodeId, yes: NodeId) -> NodeId {
        let (is_so, is_not) = self.mask(g, condition, mask);
        let is_so = if mask.log2_size() == lane.log2_size() { is_so } else {
            add(g, Op::Vector(VectorOp::Convert { signed: true }), &[NONE, is_so], Type::Vector(Lane::Long, self.plan.count))
        };
        let (no, yes) = if is_not { (yes, no) } else { (no, yes) };
        add(g, Op::Vector(VectorOp::Blend), &[NONE, is_so, no, yes], Type::Vector(lane, self.plan.count))
    }
    /// Where a condition holds, or where it doesn't if that is true.
    fn mask(&mut self, g: &mut Graph, condition: NodeId, lane: Lane) -> (NodeId, bool) {
        let (Op::Bool(test), cmp) = (g.op(condition), g.input(condition, 1)) else { unreachable!("{condition:?} is a comparison") };
        let (x, y) = (self.vector(g, g.input(cmp, 1), lane), self.vector(g, g.input(cmp, 2), lane));
        let (op, x, y, is_not) = match test {
            Test::Eq => (VectorOp::Equal, x, y, false), Test::Ne => (VectorOp::Equal, x, y, true),
            Test::Gt => (VectorOp::Greater, x, y, false), Test::Le => (VectorOp::Greater, x, y, true),
            Test::Lt => (VectorOp::Greater, y, x, false), Test::Ge => (VectorOp::Greater, y, x, true),
        };
        (add(g, Op::Vector(op), &[NONE, x, y], Type::Vector(lane, self.plan.count)), is_not)
    }
}

/// The elements of `v` as one value (the rules for AddReductionVI and its like).
fn reduce(g: &mut Graph, op: VectorOp, lane: Lane, mut count: u8, mut v: NodeId) -> NodeId {
    while count > 1 {
        let half = Type::Vector(lane, count / 2);
        let bytes = (count as u32) << lane.log2_size();
        // The upper half goes to the place of the lower one.
        let other = match bytes { 32 => VectorOp::Upper, 16 => VectorOp::Shuffle(0b1110), _ => VectorOp::Shuffle(0b01) };
        let upper = add(g, Op::Vector(other), &[NONE, v], half);
        v = add(g, Op::Vector(op), &[NONE, v, upper], half);
        count /= 2;
    }
    add(g, Op::Vector(VectorOp::First), &[NONE, v], Type::any(lane.kind()))
}

/// SuperWord::output: a main loop with one iteration, which `split` has just made, does as many at
/// once as a vector has elements. False: nothing has changed.
pub(super) fn vectorize(g: &mut Graph, l: &Loops, body: &Body, c: &Counter, plan: &Plan) -> bool {
    let (head, long, count) = (body.head, Kind::Long, plan.count as i64);
    let Some((limit, branch)) = main_limit(g, c, head) else { return false };
    let Some(stride) = i32::try_from(c.stride * count).ok().map(|s| s as i64) else { return false };
    // `split` has left room for two iterations.
    let (init, by) = (g.math(Op::Convert(Kind::Int, long), long, &[c.init]), g.integer(long, c.stride * (count - 2)));
    let limit = g.math(Op::Sub(long), long, &[limit, by]);
    let enough = compare(g, Op::Cmp(long), Test::Lt, init, limit);
    match branch {
        Some(branch) => rewire(g, branch, 1, enough),
        None => if g.constant(enough) != Some(1) { return false; },
    }
    let uses = body.uses_outside(g, l);
    let end = g.input(g.input(head, BACK), 0);

    // The number that it counts. The addresses keep that of the first iteration.
    let last = g.input(c.phi, BACK);
    let by = g.int(stride as i32);
    let next = add(g, Op::Add(Kind::Int), &[NONE, c.phi, by], Type::INT);
    rewire(g, c.phi, BACK, next);
    let mut values = HashMap::from_iter([(last, next)]);
    let condition = compare(g, Op::Cmp(Kind::Int), Test::Lt, next, c.limit);
    rewire(g, end, 1, condition);
    set_limit(g, end, limit, Test::Lt);

    let mut m = Maker { plan, head, counter: c.phi, stride: c.stride as i8, made: HashMap::default() };
    // move_unordered_reduction_out_of_loop: a vector adds up, and its elements are put together
    // behind the loop.
    for r in &plan.reductions {
        let lane = if r.kind == long { Lane::Long } else { Lane::Int };
        let ty = Type::Vector(lane, plan.count);
        let start = m.nothing(g, r, lane);
        let phi = add(g, Op::Phi, &[head, start, start], ty);
        m.made.insert((r.phi, lane), phi);
        let last = g.input(r.phi, BACK);
        // One step behind the other, so nothing but the operation itself is done with the sum.
        let more = m.addend(g, r, last, lane).expect("something is added");
        let v = add(g, Op::Vector(r.op), &[NONE, phi, more], ty);
        rewire(g, phi, BACK, v);
        let sum = reduce(g, r.op, lane, plan.count, v);
        let before = g.input(r.phi, ENTRY);
        let result = add(g, r.scalar, &[NONE, before, sum], Type::any(r.kind));
        values.insert(last, result);
    }
    let vectors: Vec<_> = plan.stores.iter().map(|&(store, lane)| m.vector(g, g.input(store, VALUE), lane)).collect();
    for (user, i, _) in uses {
        if let Some(&new) = values.get(&g.input(user, i)) { rewire(g, user, i, new); }
    }
    for (&(store, lane), value) in plan.stores.iter().zip(vectors) {
        let Op::Store(_, alias) = g.op(store) else { unreachable!("{store:?} is a store") };
        let mut ins = g.node(store).ins.clone();
        ins[VALUE] = value;
        let new = add(g, Op::Store(Cell::Vector(lane, plan.count), alias), &ins, g.node(store).declared);
        g.replace(store, new);
    }
    // Nothing needs them any more.
    for &branch in &plan.branches { let always = g.int(1); rewire(g, branch, 1, always); }
    if let Extra::Branch { probability, count: runs } = g.node(end).extra {
        g.nodes[end.idx()].extra = Extra::Branch { probability: (1.0 - (1.0 - probability) * count as f32).max(0.5), count: runs };
    }
    g.nodes[head.idx()].extra = Extra::Counted(CountedLoop::new(Part::Vector, 1));
    true
}

impl Plan {
    pub(super) fn count(&self) -> u8 { self.count }
    /// Whether the graph has to be cleaned up afterwards.
    pub(super) fn removes_branches(&self) -> bool { !self.branches.is_empty() }
    /// For a loop with so many iterations, that needs no other one for the rest then. None: they
    /// don't fill vectors.
    pub(super) fn for_trips(self, trips: i64) -> Option<Self> {
        let lanes = || self.steps.keys().map(|s| s.1).chain(self.stores.iter().map(|s| s.1)).map(Lane::log2_size);
        let count = (self.count as i64).min(1 << trips.trailing_zeros());
        let is_worth_it = count << lanes().max()? >= 16 && count << lanes().min()? >= 4 && (self.reductions.is_empty() || trips >= 2 * count);
        is_worth_it.then_some(Plan { count: count as u8, ..self })
    }
}
