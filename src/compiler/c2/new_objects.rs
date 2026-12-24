//! Stores into objects that no collection has seen yet (ReduceInitialCardMarks): the young
//! generation has them, and so they need no card. Of a large array, which starts in the old one,
//! the VM marks all cards (VmCall::NewArray).

use super::graph::{Callee, Cell};
use super::machine::*;

/// Where a new object still is.
#[derive(Copy, Clone, PartialEq, Eq)]
enum Place { Result, Value(V) }

/// By block, the positions of these stores.
pub(super) fn stores_without_card(code: &MachineCode) -> Vec<Vec<usize>> {
    let mut found = vec![vec![]; code.blocks.len()];
    let is_allocation = |m: &Machine| matches!(m.inst, Inst::Call(Callee::NewInstance(_) | Callee::NewArray { .. }));
    if !code.blocks.iter().flat_map(|b| &b.code).any(is_allocation) { return found; }
    // Behind each block. None: not reached so far, and so it doesn't limit the others.
    let mut behind: Vec<Option<Vec<Place>>> = vec![None; code.blocks.len()];
    let mut changed = true;
    while std::mem::take(&mut changed) {
        for (b, block) in code.blocks.iter().enumerate() {
            let mut ways = block.preds.iter().filter_map(|&p| behind[p].as_ref());
            let mut new = ways.next().cloned().unwrap_or_default();
            for way in ways { new.retain(|p| way.contains(p)); }
            found[b].clear();
            for (i, m) in block.code.iter().enumerate() {
                if let Inst::Store(Cell::Narrow, Address { base: true, .. }, None) = m.inst {
                    if m.uses[0].value().is_some_and(|v| new.contains(&Place::Value(v))) { found[b].push(i); }
                }
                let is_new = match m.inst {
                    Inst::Copy(_) => m.uses[0].value().is_some_and(|v| new.contains(&Place::Value(v))),
                    Inst::CallResult(_) => new.contains(&Place::Result),
                    _ => false,
                };
                // It can collect.
                if m.has_debug_info() { new.clear(); }
                if is_allocation(m) { new.push(Place::Result); }
                let Some(d) = m.def.and_then(|d| d.value()) else { continue };
                new.retain(|&p| p != Place::Value(d));
                if is_new { new.push(Place::Value(d)); }
            }
            if behind[b].as_ref() != Some(&new) { behind[b] = Some(new); changed = true; }
        }
    }
    found
}
