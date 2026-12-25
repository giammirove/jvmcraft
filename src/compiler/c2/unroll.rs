//! Copies of loops (share/opto/loopTransform.cpp, and clone_loop of loopopts.cpp): peeling, main and
//! post loops, and unrolling.

use super::escape::is_lock;
use super::graph::{Alias, Extra, Graph, NodeId, Op, Test};
use super::loops::*;
use super::memory::{MEMORY, OFFSET};
use super::superword;
use super::types::{Kind, Range, Type};
use crate::compiler::ci::Ci;
use fxhash::{FxHashMap as HashMap, FxHashSet as HashSet};

const NONE: NodeId = NodeId::NONE;

/// LoopUnrollLimit and LoopMaxUnroll
const MOST_NODES: usize = 60;
const MOST_COPIES: u32 = 16;
const MOST_COPIES_UNCOUNTED: u32 = 4;
/// The body of a loop that is peeled, or unswitched.
const MOST_NODES_PEELED: usize = 255;
/// LoopNode::_unswitch_max
const MOST_UNSWITCHED: u8 = 3;
/// PROB_FAIR, with a count so that it isn't taken for unknown.
const FAIR: (f32, f32) = (0.5, 1.0);

/// A way out of a loop: a projection of a branch or of a call in it.
pub(super) struct Exit { way: NodeId, is_trap: bool }

/// The nodes of a loop.
pub(super) struct Body {
    pub(super) head: NodeId,
    pub(super) phis: Vec<NodeId>,
    pub(super) nodes: Vec<NodeId>,
    pub(super) is_inside: HashSet<NodeId>,
    pub(super) exits: Vec<Exit>,
    /// Where values that need the loop, but aren't in it, are used at the latest, by place.
    late: HashMap<NodeId, usize>,
    size: usize,
}

impl Body {
    /// How much there is to copy (IdealLoopTree::_body), without what only orders the memory: that
    /// isn't in the code, and there is more of it the more kinds of memory the rest of the method uses.
    fn size(&self) -> usize { self.size }

    /// None if it has something that can't be copied.
    fn find(g: &Graph, l: &Loops, index: usize) -> Option<Body> {
        let head = l.loops[index].head;
        let mut nodes: Vec<NodeId> = (0..l.order.len()).filter(|&i| l.innermost[i] == Some(index)).map(|i| l.order[i]).collect();
        let is_control: HashSet<NodeId> = nodes.iter().copied().collect();
        let mut exits = vec![];
        for &n in &nodes {
            // The root keeps calls, and polls. Of the calls only locks are copied.
            for &way in g.outs(n).iter().filter(|&&o| g.op(o).is_cfg() && !is_control.contains(&o) && !(o == g.root && (is_lock(g, n) || g.op(n) == Op::SafePoint))) {
                if !matches!(g.op(way), Op::IfProj(_) | Op::Proj(_)) { return None; }
                // Where the loop ends `split` puts a test between the ways.
                let is_end = g.input(g.input(head, BACK), 0) == n;
                let is_trap = !is_end && matches!(trap_behind(g, way), Some((_, None, _)));
                exits.push(Exit { way, is_trap });
            }
        }
        let caught = exits.iter().flat_map(|e| g.outs(e.way)).copied().filter(|&o| g.op(o) == Op::CaughtException);
        // The copy of a trap needs all that is done on the way to it, also what doesn't need the loop.
        let to_traps = exits.iter().filter(|e| e.is_trap).map(|e| e.way);
        // All values that need something in the loop.
        let (mut found, mut values, mut todo) = (HashSet::default(), vec![], nodes.iter().copied().chain(caught).chain(to_traps).collect::<Vec<_>>());
        while let Some(n) = todo.pop() {
            for &user in g.outs(n) {
                if g.op(user).is_cfg() || !found.insert(user) { continue; }
                // A phi elsewhere is a value of the place where it is.
                if g.op(user) == Op::Phi && !is_control.contains(&g.input(user, 0)) { continue; }
                values.push(user);
                todo.push(user);
            }
        }
        let mut late = HashMap::default();
        for &v in &values { find_late(g, l, v, &mut late); }
        let late: HashMap<_, _> = late.into_iter().filter_map(|(v, at)| Some((v, at?))).collect();
        let phis = phis_of(g, head);
        for &v in &values { if late.get(&v).is_some_and(|&at| l.innermost[at] == Some(index)) { nodes.push(v); } }
        let is_inside = nodes.iter().copied().collect();
        let only_orders = |n: NodeId| matches!(g.op(n), Op::Phi | Op::MergeMem | Op::Proj(_)) && matches!(g.ty(n), Type::Memory(_));
        let size = nodes.iter().filter(|&&n| !only_orders(n)).count();
        Some(Body { head, phis, nodes, is_inside, exits, late, size })
    }
}

/// The control that a use of a value belongs to, if that is known.
pub(super) fn place_of_use(g: &Graph, l: &Loops, user: NodeId, i: usize) -> Option<usize> {
    match g.op(user) {
        op if op.is_cfg() => Some(l.place(user)),
        Op::Phi => Some(l.place(g.input(g.input(user, 0), i))),
        Op::Store(..) | Op::Proj(_) | Op::CaughtException => Some(l.place(g.input(user, 0))),
        _ => None,
    }
}
/// PhaseIdealLoop::get_late_ctrl: what dominates all uses. A dead value, which only dead ones use,
/// has no place, and neither has what can't be reached.
pub(super) fn find_late(g: &Graph, l: &Loops, first: NodeId, late: &mut HashMap<NodeId, Option<usize>>) {
    let mut todo = vec![first];
    while let Some(&n) = todo.last() {
        if late.contains_key(&n) { todo.pop(); continue; }
        // Those that stay where they are.
        if matches!(g.op(n), Op::Store(..) | Op::Phi | Op::Proj(_) | Op::CaughtException) {
            late.insert(n, Some(l.place(g.input(n, 0))).filter(|&at| at != UNREACHED));
            continue;
        }
        let (mut common, mut is_ready) = (None, true);
        for &user in g.outs(n) {
            for i in (0..g.node(user).ins.len()).filter(|&i| g.input(user, i) == n) {
                let at = match (place_of_use(g, l, user, i), late.get(&user)) {
                    (Some(UNREACHED), _) | (None, Some(None)) => continue,
                    (Some(at), _) | (None, Some(&Some(at))) => at,
                    (None, None) => { todo.push(user); is_ready = false; continue }
                };
                common = Some(common.map_or(at, |c| l.common_dominator(c, at)));
            }
        }
        if is_ready { late.insert(n, common); }
    }
}

/// How a copy of a body goes together with the first one.
struct Copy<'a> {
    body: &'a Body,
    map: HashMap<NodeId, NodeId>,
    /// By way out: the region where that of the copy meets it.
    merges: HashMap<NodeId, NodeId>,
    /// The phis there, whose input 2 comes from the copy.
    merged: HashSet<NodeId>,
    values: HashMap<(NodeId, usize), NodeId>,
    /// All nodes that are copies.
    copies: HashSet<NodeId>,
}

impl<'a> Copy<'a> {
    /// PhaseIdealLoop::clone_loop, with `known` for what isn't copied: `map[head]` is the control
    /// that the copy starts with, unless the head is copied too. `without`: the branch at the end,
    /// which the copy doesn't have: it always goes on. What comes behind the ways out has the
    /// values of either.
    fn new(g: &mut Graph, l: &Loops, body: &'a Body, known: &[(NodeId, NodeId)], without: Option<NodeId>) -> Self {
        let mut c = Copy { body, map: known.iter().copied().collect(), merges: HashMap::default(), merged: HashSet::default(), values: HashMap::default(), copies: HashSet::default() };
        let uses = body.uses_outside(g, l);
        let nodes: Vec<_> = body.nodes.iter().copied()
            .filter(|&n| !c.map.contains_key(&n) && without.is_none_or(|end| n != end && g.input(n, 0) != end)).collect();
        for &n in &nodes { let copy = c.duplicate(g, n); c.map.insert(n, copy); }
        if let Some(end) = without { c.map.insert(g.input(body.head, BACK), c.map[&g.input(end, 0)]); }
        for &n in &nodes { c.connect(g, n); }

        for exit in &body.exits {
            if without == Some(g.input(exit.way, 0)) { continue; }
            let way = c.duplicate(g, exit.way);
            c.map.insert(exit.way, way);
            c.connect(g, exit.way);
            if exit.is_trap {
                let (trap, _, _) = trap_behind(g, exit.way).expect("a trap");
                let copy = c.duplicate(g, trap);
                for i in 0..g.node(trap).ins.len() { let v = c.value(g, g.input(trap, i)); g.add_input(copy, v); }
                let root = g.root;
                g.add_input(root, copy);
                continue;
            }
            // An exception is what comes out of the way itself.
            for user in g.outs(exit.way).to_vec() {
                if g.op(user) == Op::CaughtException { let copy = c.duplicate(g, user); c.map.insert(user, copy); c.connect(g, user); }
            }
            let region = add_control(g, Op::Region, &[NONE, exit.way, way]);
            for user in g.outs(exit.way).to_vec() {
                if user == region || g.op(user) == Op::CaughtException { continue; }
                for i in 0..g.node(user).ins.len() {
                    if g.input(user, i) != exit.way { continue; }
                    if i == 0 { pin(g, user, region); } else { rewire(g, user, i, region); }
                }
            }
            c.merges.insert(exit.way, region);
        }
        // fix_data_uses
        for (user, i, at) in uses {
            let v = g.input(user, i);
            if g.op(v).is_cfg() {
                if let Some(region) = c.region_at(g, l, at) { pin(g, user, region); }
                continue;
            }
            let new = c.value_at(g, l, v, at);
            if new != v { rewire(g, user, i, new); }
        }
        c
    }

    fn duplicate(&mut self, g: &mut Graph, n: NodeId) -> NodeId {
        let copy = g.add(g.op(n), &[], g.node(n).declared);
        self.copies.insert(copy);
        (g.nodes[copy.idx()].ty, g.nodes[copy.idx()].extra) = (g.node(n).ty, g.node(n).extra.clone());
        g.enqueue(copy);
        copy
    }
    fn connect(&self, g: &mut Graph, n: NodeId) {
        for i in 0..g.node(n).ins.len() { let v = g.input(n, i); g.add_input(self.map[&n], self.map.get(&v).copied().unwrap_or(v)); }
        if matches!(g.op(n), Op::Call | Op::SafePoint) { let root = g.root; g.add_input(root, self.map[&n]); }
    }
    /// What a value is in the copy, also if it isn't in the loop itself.
    fn value(&mut self, g: &mut Graph, n: NodeId) -> NodeId {
        let mut todo = vec![n];
        while let Some(&n) = todo.last() {
            if !n.is_some() || self.map.contains_key(&n) || !self.body.late.contains_key(&n) { todo.pop(); continue; }
            let missing: Vec<_> = g.node(n).ins.iter().copied()
                .filter(|i| i.is_some() && !self.map.contains_key(i) && self.body.late.contains_key(i)).collect();
            if !missing.is_empty() { todo.extend(missing); continue; }
            let copy = self.duplicate(g, n);
            self.map.insert(n, copy);
            self.connect(g, n);
        }
        self.map.get(&n).copied().unwrap_or(n)
    }

    /// PhaseIdealLoop::clone_up_backedge_goo: `n` of the loop with copies of what is on the way
    /// back to its head, or needs that. `moved` starts with the control there, and what is in its
    /// place.
    fn up_back_edge(&mut self, g: &mut Graph, n: NodeId, moved: &mut HashMap<NodeId, NodeId>) -> NodeId {
        if let Some(&known) = moved.get(&n) { return known; }
        // A phi, and other control, comes before the end of the loop.
        if !self.body.is_inside.contains(&n) || g.op(n).is_cfg() || g.op(n) == Op::Phi { return n; }
        let ins: Vec<_> = g.node(n).ins.clone().into_iter().map(|i| self.up_back_edge(g, i, moved)).collect();
        let new = if ins[..] == g.node(n).ins[..] { n } else { self.duplicate(g, n) };
        if new != n { for i in ins { g.add_input(new, i); } }
        moved.insert(n, new);
        new
    }

    /// The last place outside the loop on the way up from `at`.
    fn first_outside(&self, l: &Loops, mut at: usize) -> usize {
        while !self.body.is_inside.contains(&l.order[l.idom[at]]) { at = l.idom[at]; }
        at
    }
    /// Where the ways out of both bodies meet before `at`. Behind a way of only one there is none.
    fn region_at(&self, g: &Graph, l: &Loops, at: usize) -> Option<NodeId> {
        let control = l.order[self.first_outside(l, at)];
        self.merges.get(&control).copied().or((g.op(control) == Op::Region).then_some(control))
    }
    /// What `v`, of the loop, is outside at the control with this place.
    fn value_at(&mut self, g: &mut Graph, l: &Loops, v: NodeId, at: usize) -> NodeId {
        let at = self.first_outside(l, at);
        if let Some(&known) = self.values.get(&(v, at)) { return known; }
        let control = l.order[at];
        if let Some(&region) = self.merges.get(&control) {
            // The exception comes out before the ways meet.
            let copy = self.map[&v];
            // They can be the same node and mean values of different iterations.
            let phi = merge(g, region, &[v, copy], false);
            self.merged.extend(phis_of(g, region));
            self.values.insert((v, at), phi);
            return phi;
        }
        if g.op(control) != Op::Region { return v; }
        // Several ways out meet here.
        let values: Vec<_> = (1..g.node(control).ins.len()).map(|i| {
            // One of them can have a region of its own by now.
            let from = l.preds[at][i - 1];
            self.value_at(g, l, v, from)
        }).collect();
        let value = if values.iter().all(|&o| o == v) { v } else { merge(g, control, &values, true) };
        self.values.insert((v, at), value);
        value
    }
}

impl Body {
    /// The inputs of values outside that are in the loop, and the places where they are used.
    pub(super) fn uses_outside(&self, g: &Graph, l: &Loops) -> Vec<(NodeId, usize, usize)> {
        let (mut uses, mut seen) = (vec![], HashSet::default());
        let caught = self.exits.iter().flat_map(|e| g.outs(e.way)).copied().filter(|&o| g.op(o) == Op::CaughtException);
        for n in self.nodes.iter().copied().chain(caught) {
            for &user in g.outs(n) {
                // The control behind the loop are its ways out.
                if self.is_inside.contains(&user) || g.op(n).is_cfg() && g.op(user).is_cfg() { continue; }
                for i in (0..g.node(user).ins.len()).filter(|&i| g.input(user, i) == n) {
                    // Those without a place are dead.
                    let Some(at) = place_of_use(g, l, user, i).or_else(|| self.late.get(&user).copied()) else { continue };
                    if seen.insert((user, i)) { uses.push((user, i, at)); }
                }
            }
        }
        uses
    }
}

/// A phi, or for the whole memory one for each part of it. `is_same`: whether equal nodes are the
/// same value.
fn merge(g: &mut Graph, region: NodeId, values: &[NodeId], is_same: bool) -> NodeId {
    let phi = |g: &mut Graph, values: &[NodeId], ty: Type| {
        let ins: Vec<_> = std::iter::once(region).chain(values.iter().copied()).collect();
        let phi = g.add(Op::Phi, &ins, ty);
        g.enqueue(phi);
        phi
    };
    // The state of all the memory, or if one of them is that of a part, of this part.
    let of_part = values.iter().map(|&v| g.node(v).declared).find(|&ty| ty != Type::Memory(Alias::ALL));
    match g.ty(values[0]).kind() {
        Some(Kind::Ref) => { let ty = values.iter().fold(Type::Top, |t, &v| t.meet(g.ty(v))); phi(g, values, ty) }
        Some(kind) => phi(g, values, Type::any(kind)),
        None => {
            if let Some(Type::Memory(alias)) = of_part {
                let states: Vec<_> = values.iter().map(|&v| g.memory_at(v, alias)).collect();
                return phi(g, &states, Type::Memory(alias));
            }
            let parts: Vec<Alias> = std::iter::once(Alias::REST).chain(g.stored.iter().copied()).collect();
            let mut merged = vec![NONE; 2];
            for (i, alias) in parts.into_iter().enumerate() {
                let states: Vec<_> = values.iter().map(|&v| g.memory_at(v, alias)).collect();
                let state = if is_same && states.iter().all(|&s| s == states[0]) { states[0] } else { phi(g, &states, Type::Memory(alias)) };
                let at = if i == 0 { 1 } else { alias.0 as usize + 1 };
                merged.resize(merged.len().max(at + 1), NONE);
                merged[at] = state;
            }
            let merged = g.add(Op::MergeMem, &merged, Type::Memory(Alias::ALL));
            g.enqueue(merged);
            merged
        }
    }
}

/// PhaseIdealLoop::do_peeling: the first iteration comes before the loop.
fn peel(g: &mut Graph, l: &Loops, body: &Body) {
    let head = body.head;
    let mut known = vec![(head, g.input(head, ENTRY))];
    known.extend(body.phis.iter().map(|&p| (p, g.input(p, ENTRY))));
    let copy = Copy::new(g, l, body, &known, None);
    // From what the copy leaves.
    for &n in std::iter::once(&head).chain(&body.phis) {
        let last = g.input(n, BACK);
        let last = copy.map.get(&last).copied().unwrap_or(last);
        rewire(g, n, ENTRY, last);
    }
}

/// Two iterations of a loop that doesn't count in one, each with its own ways out, but with a single poll
/// (Leopoldseder et al., Fast-Path Loop Unrolling of Non-Counted Loops, as in Graal). Browsers have a check
/// of their own at the head of each loop, too.
pub(super) fn unroll_uncounted(g: &mut Graph, l: &Loops, head: NodeId) -> bool {
    let copies = match g.node(head).extra { Extra::None | Extra::Rotated | Extra::Unswitched(_) => 1, Extra::Unrolled(copies) => copies, _ => return false };
    let Some(index) = l.loops.iter().position(|l| l.head == head) else { return false };
    if copies >= MOST_COPIES_UNCOUNTED || l.loops.iter().any(|other| other.parent == Some(index)) || counter(g, head).is_some() { return false; }
    // The poll, which all iterations come to.
    let mut polls = (0..l.order.len()).filter(|&i| l.innermost[i] == Some(index) && g.op(l.order[i]) == Op::SafePoint);
    let (Some(at), None) = (polls.next(), polls.next()) else { return false };
    if l.common_dominator(at, l.place(g.input(head, BACK))) != at { return false; }
    let poll = l.order[at];
    let Some(body) = Body::find(g, l, index) else { return false };
    if body.size() > MOST_NODES || body.nodes.iter().any(|&n| g.op(n) == Op::Call) { return false; }
    // How often one of the ways out is taken. Without a profile there is nothing to gain for sure.
    let mut leaves = 0.0;
    for exit in body.exits.iter().filter(|e| !e.is_trap) {
        let Extra::Branch { probability, count } = g.node(g.input(exit.way, 0)).extra else { return false };
        if count <= 0.0 { return false; }
        leaves += if g.op(exit.way) == Op::IfProj(true) { probability } else { 1.0 - probability };
    }
    if leaves * 2.0 * copies as f32 > 1.0 { return false; }

    // The copy goes on from the end of the body, and the loop from that of the copy.
    let starts: Vec<_> = std::iter::once(head).chain(body.phis.iter().copied()).collect();
    let known: Vec<_> = starts.iter().map(|&n| (n, g.input(n, BACK))).collect();
    let copy = Copy::new(g, l, &body, &known, None);
    let ends: Vec<_> = starts.iter().map(|&n| { let last = g.input(n, BACK); copy.map.get(&last).copied().unwrap_or(last) }).collect();
    for (&n, end) in starts.iter().zip(ends) { rewire(g, n, BACK, end); }
    remove_poll(g, poll);
    g.nodes[head.idx()].extra = Extra::Unrolled(copies * 2);
    true
}

/// The branch that partial peeling cuts a loop at: the first one that each iteration comes to, and
/// that ends the loop when a number that it counts gets to a limit. The way that stays in the
/// loop.
fn place_to_cut(g: &Graph, l: &mut Loops, index: usize) -> Option<NodeId> {
    let head = l.loops[index].head;
    let mut found = None;
    let mut at = l.place(g.input(head, BACK));
    while l.order[at] != head {
        let n = l.order[at];
        at = l.idom[at];
        if g.op(n) != Op::If || !is_possible_iv_test(g, l, n, index) { continue; }
        let ways: Vec<_> = g.outs(n).iter().copied().filter(|&way| l.is_in_loop(way, index)).collect();
        if let [stays] = ways[..] { found = Some(stays); }
    }
    found
}
/// PhaseIdealLoop::stride_of_possible_iv, for numbers with a sign.
fn is_possible_iv_test(g: &Graph, l: &mut Loops, branch: NodeId, index: usize) -> bool {
    let head = l.loops[index].head;
    let condition = g.input(branch, 1);
    if !matches!(g.op(condition), Op::Bool(_)) { return false; }
    let cmp = g.input(condition, 1);
    if g.op(cmp) != Op::Cmp(Kind::Int) { return false; }
    let (mut counted, mut limit) = (g.input(cmp, 1), g.input(cmp, 2));
    if l.is_invariant(g, counted, index) { std::mem::swap(&mut counted, &mut limit); }
    if !l.is_invariant(g, limit, index) { return false; }
    let phi = if g.op(counted) == Op::Add(Kind::Int) { g.input(counted, 1) } else { counted };
    if g.op(phi) != Op::Phi || g.input(phi, 0) != head { return false; }
    let next = g.input(phi, BACK);
    g.op(next) == Op::Add(Kind::Int) && g.input(next, 1) == phi && g.constant(g.input(next, 2)).is_some_and(|c| c != 0) && (counted == phi || counted == next)
}

/// PhaseIdealLoop::partial_peel: what comes before the test that ends a loop is done once before
/// it, and then at the end of each iteration, so that the loop ends with the test.
fn partial_peel(g: &mut Graph, l: &mut Loops, index: usize) -> bool {
    let head = l.loops[index].head;
    if !matches!(g.node(head).extra, Extra::None) { return false; }
    let Some(stays) = place_to_cut(g, l, index) else { return false };
    let next = |g: &Graph, n: NodeId| g.outs(n).iter().copied().find(|&o| g.op(o).is_cfg() && o != g.root);
    let Some(first) = next(g, stays) else { return false };
    let mut behind = first;
    while g.op(behind) == Op::SafePoint { let Some(n) = next(g, behind) else { return false }; behind = n; }
    if behind == head { return false; }
    let Some(body) = Body::find(g, l, index) else { return false };
    if body.size() > MOST_NODES_PEELED || body.nodes.iter().any(|&n| g.op(n) == Op::Call) { return false; }

    // What is done before the test: the control, and the values that are needed there.
    let mut peeled = HashSet::from_iter([head]);
    let mut todo = vec![head];
    while let Some(n) = todo.pop() {
        if n == stays { continue; }
        todo.extend(g.outs(n).iter().copied().filter(|&o| g.op(o).is_cfg() && body.is_inside.contains(&o)).filter(|&o| peeled.insert(o)));
    }
    let is_before = |n: NodeId| body.late.get(&n).is_some_and(|&at| peeled.contains(&l.order[at]));
    let mut values: HashSet<NodeId> = body.nodes.iter().copied().filter(|&n| !g.op(n).is_cfg() && is_before(n)).collect();
    // A load of memory that is stored to there comes before that store.
    let stored: Vec<Alias> = values.iter().filter_map(|&n| match g.op(n) { Op::Store(_, alias) => Some(alias), _ => None }).collect();
    let mut todo: Vec<_> = body.nodes.iter().copied()
        .filter(|&n| matches!(g.op(n), Op::Load(_, alias) if stored.iter().any(|s| s.overlaps(alias))) && !values.contains(&n)).filter(|&n| {
            values.contains(&g.input(n, MEMORY))
        }).collect();
    while let Some(n) = todo.pop() {
        if g.op(n).is_cfg() { if !peeled.contains(&n) { return false; } continue; }
        if !body.is_inside.contains(&n) || !values.insert(n) { continue; }
        todo.extend(g.node(n).ins.iter().copied().filter(|i| i.is_some()));
    }
    peeled.extend(&values);
    // PartialPeelNewPhiDelta: not more phis than there are.
    let is_rest = |n: &NodeId| body.is_inside.contains(n) && !peeled.contains(n);
    let new_phis = values.iter().filter(|&&n| g.outs(n).iter().any(is_rest) && g.outs(n).iter().any(|o| peeled.contains(o))).count();
    if new_phis > body.phis.len() { g.nodes[head.idx()].extra = Extra::Rotated; return false; }

    // The copy is the loop from now on, but for what is done before the test: there it is the first
    // time, and the other one the rest.
    let copy = Copy::new(g, l, &body, &[], None);
    let new_head = add_control(g, Op::Loop, &[NONE, copy.map[&stays], stays]);
    g.nodes[new_head.idx()].extra = Extra::Rotated;
    let (first_of_copy, top) = (copy.map[&first], g.top);
    rewire(g, first_of_copy, 0, new_head);
    let mut current = Current { g, new_head, original: copy.map.iter().map(|(&n, &c)| (c, n)).collect(), before: &peeled, inside: &body.is_inside, known: HashMap::default() };
    let rest: Vec<NodeId> = body.nodes.iter().copied().filter(|n| !peeled.contains(n)).collect();
    for n in &rest { current.update(copy.map[n], |_| true); }
    for exit in &body.exits {
        if peeled.contains(&current.g.input(exit.way, 0)) { continue; }
        let way = copy.map[&exit.way];
        if exit.is_trap {
            let (trap, _, _) = trap_behind(current.g, way).expect("a trap");
            current.update(trap, |_| true);
            continue;
        }
        let region = copy.merges[&exit.way];
        for phi in phis_of(current.g, region) { current.update(phi, |i| i == 2); }
    }
    // The way back to what comes before the test.
    let head_of_copy = copy.map[&head];
    let back = current.g.input(head_of_copy, BACK);
    let mut entries = vec![(head, back)];
    for &phi in &body.phis {
        let last = current.g.input(copy.map[&phi], BACK);
        let last = current.value(last);
        entries.push((phi, last));
    }
    for (n, last) in entries {
        rewire(g, n, ENTRY, last);
        rewire(g, n, BACK, top);
        rewire(g, copy.map[&n], BACK, top);
    }
    rewire(g, first, 0, top);
    true
}

/// Of a loop that is cut: what values from before the test are behind it, from the first time and from
/// each later one.
struct Current<'a> {
    g: &'a mut Graph,
    new_head: NodeId,
    /// By copy.
    original: HashMap<NodeId, NodeId>,
    /// What comes before the test, by original.
    before: &'a HashSet<NodeId>,
    inside: &'a HashSet<NodeId>,
    known: HashMap<NodeId, NodeId>,
}

impl Current<'_> {
    /// insert_phi_for_loop, for a node of the copy.
    fn value(&mut self, v: NodeId) -> NodeId {
        if let Some(&known) = self.known.get(&v) { return known; }
        let Some(&original) = self.original.get(&v) else { return v };
        if self.g.op(v).is_cfg() { return if self.before.contains(&original) { self.new_head } else { v }; }
        let new = if self.before.contains(&original) {
            merge(self.g, self.new_head, &[v, original], false)
        } else if self.inside.contains(&original) { v } else {
            // Only a trap needs it, and it is made of others.
            let ins: Vec<_> = self.g.node(v).ins.clone().into_iter().map(|i| self.value(i)).collect();
            if ins[..] == self.g.node(v).ins[..] { v } else {
                let (op, declared) = (self.g.op(v), self.g.node(v).declared);
                let new = self.g.add(op, &ins, declared);
                self.g.nodes[new.idx()].extra = self.g.node(v).extra.clone();
                self.g.enqueue(new);
                if ins[0] == self.new_head { pin(self.g, new, self.new_head); }
                new
            }
        };
        self.known.insert(v, new);
        new
    }
    fn update(&mut self, n: NodeId, is_input: impl Fn(usize) -> bool) {
        for i in 0..self.g.node(n).ins.len() {
            let v = self.g.input(n, i);
            if !v.is_some() || !is_input(i) { continue; }
            let new = self.value(v);
            if new == v { continue; }
            if i == 0 { pin(self.g, n, new); } else { rewire(self.g, n, i, new); }
        }
    }
}

/// PhaseIdealLoop::insert_pre_post_loops, without the loop before: the loop only runs as long as
/// there are two more iterations. The rest of the iterations is done by a copy. A loop has one
/// iteration at least, so the copy runs if the main loop doesn't.
fn split(g: &mut Graph, l: &Loops, body: &Body, c: &Counter) {
    let long = Kind::Long;
    let (limit, by) = (g.math(Op::Convert(Kind::Int, long), long, &[c.limit]), g.integer(long, c.stride));
    let main_limit = g.math(Op::Sub(long), long, &[limit, by]);
    let copy = split_at(g, l, body, c, main_limit);
    let (post, post_end) = (copy.map[&body.head], copy.map[&g.input(g.input(body.head, BACK), 0)]);
    g.nodes[post_end.idx()].extra = Extra::Branch { probability: FAIR.0, count: FAIR.1 };
    g.nodes[body.head.idx()].extra = Extra::Counted(CountedLoop::new(Part::Main, 1));
    g.nodes[post.idx()].extra = Extra::Counted(CountedLoop::new(Part::Post, 1));
}

/// A branch in the loop that the number which it counts takes one way until it gets to a limit, and
/// the other way from there: that, whether its first way is the true one, and the limit.
fn range_split_candidate(g: &mut Graph, l: &mut Loops, index: usize, c: &Counter) -> Option<(NodeId, bool, NodeId)> {
    if c.stride <= 0 { return None; }
    let head = l.loops[index].head;
    let mut at = l.place(g.input(head, BACK));
    while l.order[at] != head {
        let (n, above) = (l.order[at], l.idom[at]);
        at = above;
        let branch = l.order[above];
        if g.op(n) != Op::Region || g.op(branch) != Op::If || !g.outs(branch).iter().all(|&way| l.is_in_loop(way, index)) { continue; }
        let condition = g.input(branch, 1);
        let Op::Bool(test) = g.op(condition) else { continue };
        let cmp = g.input(condition, 1);
        if g.op(cmp) != Op::Cmp(Kind::Int) { continue; }
        let (x, y) = (g.input(cmp, 1), g.input(cmp, 2));
        let (test, limit) = if x == c.phi { (test, y) } else if y == c.phi {
            (match test { Test::Lt => Test::Gt, Test::Gt => Test::Lt, Test::Le => Test::Ge, Test::Ge => Test::Le, same => same }, x)
        } else { continue };
        if !l.is_invariant(g, limit, index) { continue; }
        let (is_yes_first, is_with_limit) = match test { Test::Lt => (true, false), Test::Ge => (false, false), Test::Le => (true, true), Test::Gt => (false, true), _ => continue };
        if !is_with_limit { return Some((branch, is_yes_first, limit)); }
        if g.ty(limit).as_range().is_none_or(|r| r.hi >= Kind::Int.max()) { continue; }
        let one = g.int(1);
        return Some((branch, is_yes_first, g.math(Op::Add(Kind::Int), Kind::Int, &[limit, one])));
    }
    None
}
/// Index set splitting (Wolfe, "High Performance Compilers for Parallel Computing"; HotSpot does so for
/// range checks only): one loop for the numbers below the limit, and one for the rest. Neither has
/// the branch.
fn split_range(g: &mut Graph, l: &Loops, body: &Body, c: &Counter, (branch, is_yes_first, limit): (NodeId, bool, NodeId), count: u8) {
    let first_limit = g.math(Op::Min(Kind::Int), Kind::Int, &[c.limit, limit]);
    let first_limit = g.math(Op::Convert(Kind::Int, Kind::Long), Kind::Long, &[first_limit]);
    let other = split_at(g, l, body, c, first_limit).map;
    for (head, branch, answer) in [(body.head, branch, is_yes_first), (other[&body.head], other[&branch], !is_yes_first)] {
        let answer = g.int(answer as i32);
        rewire(g, branch, 1, answer);
        g.nodes[head.idx()].extra = Extra::Counted(CountedLoop { unswitched: count, ..CountedLoop::new(Part::Normal, 1) });
    }
}

/// The loop only runs below this limit, a long that isn't above its own, and a copy of it does the
/// rest: the copy runs if something is left. Each has one iteration at least.
fn split_at<'a>(g: &mut Graph, l: &Loops, body: &'a Body, c: &Counter, main_limit: NodeId) -> Copy<'a> {
    let head = body.head;
    let end = g.input(g.input(head, BACK), 0);
    let leaves = g.projection_of_branch(end, false).expect("a way out");
    let entry = g.input(head, ENTRY);
    let mut copy = Copy::new(g, l, body, &[], None);
    let post = copy.map[&head];

    // Before the main loop.
    let long = Kind::Long;
    let init = g.math(Op::Convert(Kind::Int, long), long, &[c.init]);
    let test = if c.stride > 0 { Test::Lt } else { Test::Gt };
    let enough = compare(g, Op::Cmp(long), test, init, main_limit);
    let (enters, skips) = add_branch(g, entry, enough, 0.99, 1.0);
    rewire(g, head, ENTRY, enters);
    set_limit(g, end, main_limit, test);

    // Behind it: whether something is left. The way to what comes behind both loops starts there.
    let region = g.outs(leaves).iter().copied().find(|&o| g.op(o) == Op::Region).expect("where the ways out meet");
    let next = g.input(c.phi, BACK);
    let more = compare(g, Op::Cmp(Kind::Int), test, next, c.limit);
    let (goes_on, done) = add_branch(g, leaves, more, FAIR.0, FAIR.1);
    let at = g.node(region).ins.iter().position(|&i| i == leaves).expect("a way");
    rewire(g, region, at, done);
    let before = add_control(g, Op::Region, &[NONE, skips, goes_on]);
    rewire(g, post, ENTRY, before);
    // What the main loop would do on its way back is done on the way to the other one.
    let mut moved = HashMap::from_iter([(g.input(head, BACK), goes_on)]);
    for &phi in &body.phis {
        let last = copy.up_back_edge(g, g.input(phi, BACK), &mut moved);
        let first = merge(g, before, &[g.input(phi, ENTRY), last], true);
        rewire(g, copy.map[&phi], ENTRY, first);
    }
    // What a check before the loop allows only holds in the iterations that there are
    // (cast_incr_before_loop).
    for &n in &body.nodes {
        if !(depends_only_on_test(g, n) || is_pinned(g, n)) || !g.input(n, 0).is_some() || body.is_inside.contains(&g.input(n, 0)) { continue; }
        rewire(g, n, 0, enters);
        rewire(g, copy.map[&n], 0, before);
    }
    copy
}

pub(super) fn set_limit(g: &mut Graph, end: NodeId, limit: NodeId, test: Test) {
    let next = g.input(g.input(g.input(end, 1), 1), 1);
    let limit = g.math(Op::Convert(Kind::Long, Kind::Int), Kind::Int, &[limit]);
    let condition = compare(g, Op::Cmp(Kind::Int), test, next, limit);
    rewire(g, end, 1, condition);
}

/// The limit of a main loop as a long, from the test before it (is_canonical_loop_entry), and the
/// branch, unless it is known.
pub(super) fn main_limit(g: &mut Graph, c: &Counter, head: NodeId) -> Option<(NodeId, Option<NodeId>)> {
    let long = Kind::Long;
    if let Some(limit) = g.constant(c.limit) {
        if g.constant(c.init).is_some() { return Some((g.integer(long, limit), None)); }
    }
    let enters = g.input(head, ENTRY);
    if g.op(enters) != Op::IfProj(true) { return None; }
    let branch = g.input(enters, 0);
    let cmp = g.input(branch, 1);
    if !matches!(g.op(cmp), Op::Bool(_)) { return None; }
    let cmp = g.input(cmp, 1);
    if g.op(cmp) != Op::Cmp(long) { return None; }
    let init = g.math(Op::Convert(Kind::Int, long), long, &[c.init]);
    let limit = if g.input(cmp, 1) == init { g.input(cmp, 2) } else if g.input(cmp, 2) == init { g.input(cmp, 1) } else { return None };
    Some((limit, Some(branch)))
}

/// PhaseIdealLoop::do_unroll: each iteration of a main loop does what two did.
fn double(g: &mut Graph, l: &Loops, body: &Body, c: &Counter, copies: u32) -> bool {
    let head = body.head;
    let (test, long) = (if c.stride > 0 { Test::Lt } else { Test::Gt }, Kind::Long);
    let Some((limit, branch)) = main_limit(g, c, head) else { return false };
    // `split` has left room for two iterations.
    let by = if copies == 1 { 0 } else { c.stride };
    let (init, by) = (g.math(Op::Convert(Kind::Int, long), long, &[c.init]), g.integer(long, by));
    let limit = g.math(Op::Sub(long), long, &[limit, by]);
    let enough = compare(g, Op::Cmp(long), test, init, limit);
    match branch {
        Some(branch) => rewire(g, branch, 1, enough),
        // The main loop runs in any case, or it would be gone.
        None => if g.constant(enough) != Some(1) { return false; },
    }
    let back = g.input(head, BACK);
    let end = g.input(back, 0);
    repeat(g, l, body, end);
    set_limit(g, end, limit, test);
    let trips = match g.node(end).extra { Extra::Branch { probability, count } => Some((1.0 - (1.0 - probability) * 2.0, count)), _ => None };
    if let Some((probability, count)) = trips { g.nodes[end.idx()].extra = Extra::Branch { probability: probability.max(0.5), count }; }
    g.nodes[head.idx()].extra = Extra::Counted(CountedLoop::new(Part::Main, copies * 2));
    true
}

/// A copy of the body comes before it in the loop, without the branch `end` that ends it.
fn repeat(g: &mut Graph, l: &Loops, body: &Body, end: NodeId) {
    let starts: Vec<_> = std::iter::once(body.head).chain(body.phis.iter().copied()).collect();
    let known: Vec<_> = starts.iter().map(|&n| (n, n)).collect();
    let copy = Copy::new(g, l, body, &known, Some(end));
    // The body goes on from what the copy leaves.
    let mut edges = vec![];
    for &n in &starts {
        let last = g.input(n, BACK);
        let next = copy.map.get(&last).copied().unwrap_or(last);
        let users: HashSet<_> = g.outs(n).iter().copied().filter(|u| !copy.copies.contains(u)).collect();
        for user in users {
            for i in 0..g.node(user).ins.len() {
                let is_of_copy = i == 2 && copy.merged.contains(&user);
                let is_region = i == 0 && g.op(user) == Op::Phi;
                if g.input(user, i) == n && !is_of_copy && !is_region { edges.push((user, i, next)); }
            }
        }
    }
    for (user, i, to) in edges { rewire(g, user, i, to); }
}

/// estimate_peeling: a test that can leave the loop, and has the same result in each iteration.
/// How many nodes of the loop add up nothing but an address from the counter. Once each iteration has
/// a counter that is known, the address has the constant itself.
fn in_addresses(g: &Graph, body: &Body, c: &Counter) -> usize {
    let mut found = HashSet::default();
    // Users come behind what they use at last: as long as there are more.
    loop {
        let before = found.len();
        for &n in &body.nodes {
            let is_fixed = |i: usize| g.constant(g.input(n, i)).is_some();
            let is_linear = match g.op(n) {
                Op::Add(Kind::Int | Kind::Long) | Op::Sub(Kind::Int | Kind::Long) | Op::Convert(Kind::Int, Kind::Long) => true,
                Op::Shl(_) => is_fixed(2),
                Op::Mul(Kind::Int | Kind::Long) => is_fixed(1) || is_fixed(2),
                _ => false,
            };
            let is_counted = |x: NodeId| x == c.phi || found.contains(&x);
            if !is_linear || n == g.input(c.phi, BACK) || found.contains(&n) || !g.node(n).ins[1..].iter().any(|&x| is_counted(x)) { continue; }
            found.insert(n);
        }
        if found.len() == before { break; }
    }
    loop {
        let before = found.len();
        let is_in_address = |&n: &NodeId| g.outs(n).iter().all(|&user| found.contains(&user)
            || matches!(g.op(user), Op::Load(..) | Op::Store(..)) && g.node(user).ins.iter().enumerate().all(|(i, &x)| x != n || i == OFFSET));
        let kept: HashSet<_> = found.iter().copied().filter(is_in_address).collect();
        if kept.len() == before { return before; }
        found = kept;
    }
}

fn should_peel(g: &Graph, l: &mut Loops, index: usize) -> bool {
    let head = l.loops[index].head;
    let mut at = l.place(g.input(head, BACK));
    while l.order[at] != head {
        let n = l.order[at];
        at = l.idom[at];
        if g.op(n) != Op::If || g.ty(g.input(n, 1)).is_constant() || !l.is_invariant(g, g.input(n, 1), index) { continue; }
        if g.outs(n).iter().any(|&way| !l.is_in_loop(way, index)) { return true; }
    }
    false
}

/// Whether there is a test of the number that the loop counts and a constant, which has the same result
/// in all iterations but the first.
fn is_first_different(g: &Graph, body: &Body, c: &Counter) -> bool {
    let (Some(first), Some(all)) = (g.constant(c.init), counted_range(g, c.phi).and_then(|t| t.as_range())) else { return false };
    let others = if c.stride > 0 { (first + c.stride, all.hi) } else { (all.lo, first + c.stride) };
    if others.0 > others.1 { return false; }
    let others = Type::range(Kind::Int, others.0, others.1, 0);
    body.nodes.iter().any(|&n| {
        let (Op::Bool(test), cmp) = (g.op(n), g.input(n, 1)) else { return false };
        let op = g.op(cmp);
        if !matches!(op, Op::Cmp(Kind::Int) | Op::CmpU(Kind::Int)) || g.input(cmp, 1) != c.phi || g.constant(g.input(cmp, 2)).is_none() { return false; }
        let result = |of: Type| super::ideal::test_result(test, super::ideal::compare(op, of, g.ty(g.input(cmp, 2))));
        result(g.ty(c.phi)).is_none() && result(others).is_some()
    })
}

/// PhaseIdealLoop::find_unswitch_candidate: a branch in the loop that goes the same way in each
/// iteration.
fn unswitch_candidate(g: &Graph, l: &mut Loops, index: usize) -> Option<NodeId> {
    let head = l.loops[index].head;
    let (mut found, mut at) = (None, l.place(g.input(head, BACK)));
    while l.order[at] != head {
        let (n, above) = (l.order[at], l.idom[at]);
        at = above;
        let branch = l.order[above];
        if g.op(n) != Op::Region || g.op(branch) != Op::If { continue; }
        let condition = g.input(branch, 1);
        if !matches!(g.op(condition), Op::Bool(_)) || !l.is_invariant(g, condition, index) { continue; }
        if g.outs(branch).iter().all(|&way| l.is_in_loop(way, index)) { found = Some(branch); }
    }
    found
}
/// PhaseIdealLoop::do_unswitching: the branch comes before the loop, and either way has a loop of
/// its own.
fn unswitch(g: &mut Graph, l: &Loops, body: &Body, branch: NodeId, count: u8) {
    let head = body.head;
    let copy = Copy::new(g, l, body, &[], None);
    let (other_head, other_branch) = (copy.map[&head], copy.map[&branch]);
    let (condition, extra) = (g.input(branch, 1), g.node(branch).extra.clone());
    let Extra::Branch { probability, count: runs } = extra else { unreachable!("{branch:?} is a branch") };
    let (yes, no) = add_branch(g, g.input(head, ENTRY), condition, probability, runs);
    for (head, branch, way, answer) in [(head, branch, yes, 1), (other_head, other_branch, no, 0)] {
        rewire(g, head, ENTRY, way);
        let answer = g.int(answer);
        rewire(g, branch, 1, answer);
        g.nodes[head.idx()].extra = match &g.node(head).extra {
            Extra::Counted(kind) => Extra::Counted(CountedLoop { unswitched: count, ..*kind }),
            _ => Extra::Unswitched(count),
        };
    }
}

/// empty_loop_candidate: there is only what counts.
fn is_empty(g: &Graph, body: &Body, c: &Counter) -> bool {
    let (back, next) = (g.input(body.head, BACK), g.input(c.phi, BACK));
    let end = g.input(back, 0);
    let condition = g.input(end, 1);
    let core = [body.head, back, end, c.phi, next, condition, g.input(condition, 1)];
    g.input(back, 0) == end && g.input(end, 0) == body.head && body.nodes.iter().all(|n| core.contains(n))
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) enum Progress {
    None,
    Some,
    /// Some, and there are nodes now that control doesn't get to: the graph has to be cleaned up first.
    EndOfRound,
}

fn progress(of: &superword::Plan) -> Progress { if of.removes_branches() { Progress::EndOfRound } else { Progress::Some } }

/// policy_unroll and policy_maximally_unroll, and what comes of them.
pub(super) fn transform(g: &mut Graph, l: &mut Loops, index: usize, vm: &Ci) -> Progress {
    let head = l.loops[index].head;
    if l.loops.iter().any(|other| other.parent == Some(index)) { return Progress::None; }
    let kind = if let Extra::Counted(kind) = g.node(head).extra { kind } else { CountedLoop::new(Part::Normal, 1) };
    if kind.part == Part::Post { return Progress::None; }
    if partial_peel(g, l, index) { return Progress::EndOfRound; }
    let is_peeled = kind.part == Part::Normal && should_peel(g, l, index);
    let c = counter(g, head);
    if !is_peeled && c.is_none() && unswitch_candidate(g, l, index).is_none() { return Progress::None; }
    let Some(body) = Body::find(g, l, index) else { return Progress::None };
    if is_peeled && body.size() <= MOST_NODES_PEELED { peel(g, l, &body); return Progress::Some; }
    let unswitched = match g.node(head).extra { Extra::Counted(kind) => kind.unswitched, Extra::Unswitched(count) => count, _ => 0 };
    if kind.part == Part::Normal && unswitched < MOST_UNSWITCHED && body.size() <= MOST_NODES_PEELED {
        if let Some(branch) = unswitch_candidate(g, l, index) { unswitch(g, l, &body, branch, unswitched + 1); return Progress::EndOfRound; }
    }
    let Some(c) = c else { return Progress::None };
    if kind.part == Part::Normal {
        if body.size() <= MOST_NODES_PEELED && is_first_different(g, &body, &c) { peel(g, l, &body); return Progress::Some; }
        if replace_parallel_counters(g, &c) { return Progress::EndOfRound; }
        if is_empty(g, &body, &c) {
            let is_run = |x: Option<Range>, y: Option<Range>| x.zip(y).is_some_and(|(x, y)| x.hi < y.lo);
            let (init, limit) = (g.ty(c.init).as_range(), g.ty(c.limit).as_range());
            // Behind the first iteration there is a test whether there is another one.
            if !(if c.stride > 0 { is_run(init, limit) } else { is_run(limit, init) }) { peel(g, l, &body); }
            remove_empty(g, &counter(g, head).expect("it still counts"));
            return Progress::EndOfRound;
        }
    }

    let trips = g.constant(c.init).zip(g.constant(c.limit)).map(|(init, limit)| {
        let distance = (limit - init) * c.stride.signum();
        ((distance + c.stride.abs() - 1) / c.stride.abs()).max(1)
    });
    if trips == Some(1) { return Progress::None; }
    // A short one is unrolled as a whole.
    if kind.part == Part::Normal && unswitched < MOST_UNSWITCHED && body.size() <= MOST_NODES && trips.is_none_or(|t| t > MOST_NODES as i64) {
        if let Some(candidate) = range_split_candidate(g, l, index, &c) { split_range(g, l, &body, &c, candidate, unswitched + 1); return Progress::EndOfRound; }
    }
    if matches!(kind.part, Part::Normal | Part::Vector) {
        if let Some(trips) = trips {
            // One that is to be unrolled as a whole can use vectors before that.
            if kind.part == Part::Normal && trips <= MOST_NODES as i64 {
                let plan = superword::plan(g, l, &body, &c, vm).and_then(|p| p.for_trips(trips));
                if let Some(plan) = plan { if superword::vectorize(g, l, &body, &c, &plan) { return progress(&plan); } }
            }
            // est_loop_unroll_sz: the test and the counting aren't there any more, nor what only
            // counts for an address.
            let size = body.size().saturating_sub(4 + in_addresses(g, &body, &c)) * trips as usize;
            if trips <= 3 || size <= 4 * MOST_NODES {
                // do_maximally_unroll: with an even number the test after the first half is never the last one.
                if trips <= 3 || trips % 2 == 1 { peel(g, l, &body); } else { let end = g.input(g.input(head, BACK), 0); repeat(g, l, &body, end); }
                return Progress::Some;
            }
        }
    }
    // A loop with vectors is split like one that wasn't yet.
    let copies = kind.copies * 2;
    if copies > MOST_COPIES || body.size() > MOST_NODES || trips.is_some_and(|t| t <= if kind.part == Part::Main { 1 } else { 2 }) { return Progress::None; }
    // compute_profile_trip_cnt
    let end = g.input(g.input(head, BACK), 0);
    if let Extra::Branch { probability, count } = g.node(end).extra {
        let trips = kind.copies as f32 / (1.0 - probability).max(1e-6);
        if kind.part != Part::Main && count > 0.0 && copies as f32 > trips - 1.0 { return Progress::None; }
        if kind.part == Part::Main && count > 0.0 && copies as f32 > trips { return Progress::None; }
    }
    if kind.part == Part::Main { return if double(g, l, &body, &c, kind.copies) { Progress::Some } else { Progress::None }; }
    // At once, before a rule can tell from the limit of the main loop that there is always
    // something left for the other one. With more copies it can only be more.
    split(g, l, &body, &c);
    *l = Loops::find(g);
    let index = l.loops.iter().position(|l| l.head == head).expect("the main loop");
    let parts = counter(g, head).zip(Body::find(g, l, index));
    if let (Part::Normal, Some((c, body))) = (kind.part, &parts) {
        // unrolling_analysis: only if the loop is left with enough to do.
        let is_worth_it = |count: u8| match g.node(end).extra { Extra::Branch { probability, count: runs } if runs > 0.0 => count as f32 <= 1.0 / (1.0 - probability).max(1e-6), _ => true };
        if let Some(plan) = superword::plan(g, l, body, c, vm).filter(|p| is_worth_it(p.count())) {
            if superword::vectorize(g, l, body, c, &plan) { return progress(&plan); }
        }
    }
    let is_doubled = parts.is_some_and(|(c, body)| double(g, l, &body, &c, 1));
    if !is_doubled { g.nodes[head.idx()].extra = Extra::Counted(CountedLoop::new(Part::Main, MOST_COPIES)); }
    Progress::Some
}
