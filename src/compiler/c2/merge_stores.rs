//! Stores of neighbouring elements of an array become one that is wider, if their values are
//! constants or the parts of one number (MergePrimitiveStores, Compile::process_for_merge_stores_igvn).
//! Not yet across a range check.

use super::graph::{Alias, Cell, Graph, NodeId, Op, Place};
use super::memory::{BASE, CONTROL, MEMORY, OFFSET, VALUE};
use super::types::Kind;

const WIDEST: usize = 8;

/// The values of a chain of stores, by ascending address.
enum Values {
    Constants,
    /// base >> 0, base >> 8 and so on.
    Parts,
}

/// When no other rule needs the stores one by one any more.
pub(super) fn merge_stores(g: &mut Graph) {
    for n in (0..g.nodes.len() as u32).map(NodeId) {
        if let Some((cell, alias)) = mergeable(g, n) { merge_behind(g, n, cell, alias); }
    }
}

fn mergeable(g: &Graph, n: NodeId) -> Option<(Cell, Alias)> {
    let Op::Store(cell, alias) = g.op(n) else { return None };
    (matches!(cell, Cell::Byte | Cell::Char | Cell::Short | Cell::Int) && matches!(g.place(alias), Place::Elements(_)) && g.input(n, BASE).is_some())
        .then_some((cell, alias))
}

fn bytes(cell: Cell) -> usize { 1 << cell.log2_size() }

/// Merge the store `last` with those before it, unless a later one can be merged with it.
fn merge_behind(g: &mut Graph, last: NodeId, cell: Cell, alias: Alias) {
    if let &[user] = g.outs(last) { if g.op(user) == g.op(last) && store_before(g, user) == Some(last) { return; } }
    let mut stores = vec![last];
    while stores.len() < WIDEST / bytes(cell) {
        let Some(before) = store_before(g, stores[stores.len() - 1]) else { break };
        stores.push(before);
    }
    stores.truncate(1 << stores.len().ilog2());
    if stores.len() < 2 { return; }
    let first = stores[stores.len() - 1];
    let (values, wide) = (values(g, first, last), match stores.len() * bytes(cell) { 2 => Cell::Char, 4 => Cell::Int, _ => Cell::Long });
    let value = match values {
        Some(Values::Constants) => {
            let bits = 8 * bytes(cell) as u32;
            let merged = stores.iter().fold(0, |all, &s| all << bits | g.constant(g.input(s, VALUE)).expect("a constant") & ((1 << bits) - 1));
            g.integer(wide.kind(), merged)
        }
        Some(Values::Parts) => {
            // The first of them is the number itself, or its lower half.
            let (base, _) = shifted(g, g.input(last, VALUE)).expect("a part");
            match (shifted(g, g.input(first, VALUE)), g.ty(base).kind(), Some(wide.kind())) {
                (Some(_), ..) => return,
                (_, Some(Kind::Long), Some(Kind::Int)) => g.math(Op::Convert(Kind::Long, Kind::Int), Kind::Int, &[base]),
                (_, from, to) if from == to => base,
                _ => return,
            }
        }
        None => return,
    };
    let (control, memory) = (g.input(last, CONTROL), g.input(first, MEMORY));
    let (base, offset) = (g.input(first, BASE), g.input(first, OFFSET));
    let declared = g.node(last).declared;
    let merged = g.make(Op::Store(wide, alias), &[control, memory, base, offset, value], declared);
    g.replace(last, merged);
}

fn values(g: &Graph, first: NodeId, last: NodeId) -> Option<Values> {
    match [first, last].map(|s| g.constant(g.input(s, VALUE)).is_some()) {
        [true, true] => Some(Values::Constants),
        [false, false] => Some(Values::Parts),
        _ => None,
    }
}

/// The store that `n` follows, if nothing else sees it and it is to the place before with the
/// part before (is_adjacent_pair, cfg_status_for_pair).
fn store_before(g: &Graph, n: NodeId) -> Option<NodeId> {
    let before = g.input(n, MEMORY);
    let (cell, _) = mergeable(g, n)?;
    if g.op(before) != g.op(n) || !g.has_one_user(before) || g.input(before, CONTROL) != g.input(n, CONTROL) || g.input(before, BASE) != g.input(n, BASE) { return None; }
    let (at, after) = (Offset::of(g, g.input(before, OFFSET)), Offset::of(g, g.input(n, OFFSET)));
    // Two places in one array are nearer than an index that wraps around would be.
    if (at.variable, at.shift) != (after.variable, after.shift) || at.constant + bytes(cell) as i64 != after.constant { return None; }
    are_neighbours(g, g.input(before, VALUE), g.input(n, VALUE), 8 * bytes(cell) as i64).then_some(before)
}

/// is_adjacent_input_pair
fn are_neighbours(g: &Graph, low: NodeId, high: NodeId, bits: i64) -> bool {
    if g.constant(low).is_some() || g.constant(high).is_some() { return g.constant(low).is_some() && g.constant(high).is_some(); }
    let Some((base, by)) = shifted(g, high) else { return false };
    let from = shifted(g, low).unwrap_or((low_half(g, low), 0));
    (from.0 == base || by == bits && low == base) && from.1 + bits == by && from.1 % bits == 0
}

/// The operand of a ConvL2I.
fn low_half(g: &Graph, n: NodeId) -> NodeId { if g.op(n) == Op::Convert(Kind::Long, Kind::Int) { g.input(n, 1) } else { n } }

/// is_con_RShift
fn shifted(g: &Graph, n: NodeId) -> Option<(NodeId, i64)> {
    let n = low_half(g, n);
    let (Op::Shr(num) | Op::Ushr(num)) = g.op(n) else { return None };
    let by = g.constant(g.input(n, 2)).filter(|&by| by > 0 && by < num.bits() as i64)?;
    Some((g.input(n, 1), by))
}

/// (variable << shift) + constant, as if ints didn't wrap around (MemPointer).
struct Offset { variable: NodeId, shift: i64, constant: i64 }

impl Offset {
    fn of(g: &Graph, offset: NodeId) -> Self {
        let mut o = Offset { variable: offset, shift: 0, constant: 0 };
        loop {
            let n = o.variable;
            let operand = |i| g.constant(g.input(n, i));
            match g.op(n) {
                Op::Add(Kind::Int | Kind::Long) if operand(2).is_some() => o.constant += operand(2).expect("just seen") << o.shift,
                Op::Shl(Kind::Long) if operand(2).is_some_and(|by| (0..4).contains(&by) && o.shift == 0) => o.shift = operand(2).expect("just seen"),
                Op::Convert(Kind::Int, Kind::Long) | Op::Cast(Kind::Int | Kind::Long) => {}
                _ => return o,
            }
            o.variable = g.input(n, 1);
        }
    }
}
