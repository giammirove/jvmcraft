//! Locks that aren't needed (LockNode::Ideal and its helpers in share/opto/callnode.cpp).

use super::escape::remove_call;
use super::graph::*;
use super::types::Kind;

/// Lock coarsening: an object that is unlocked on all ways to where it is locked again stays
/// locked. Nothing is between the two, so no state of the interpreter has to know.
pub(super) fn coarsen(g: &mut Graph) {
    for lock in (0..g.nodes.len() as u32).map(NodeId) {
        let Some(object) = locked_object(g, lock, Callee::MonitorEnter) else { continue };
        let Some(mut calls) = matching(g, lock, object) else { continue };
        calls.sort_unstable();
        calls.dedup();
        for call in calls { remove_call(g, call); }
    }
}

/// What a call locks or unlocks, without casts.
fn locked_object(g: &Graph, call: NodeId, callee: Callee) -> Option<NodeId> {
    // One that was removed has no users.
    if g.op(call) != Op::Call || g.node(call).call().callee != callee || g.outs(call).is_empty() { return None; }
    let mut object = g.input(call, g.node(call).call().args.start);
    while g.op(object) == Op::Cast(Kind::Ref) { object = g.input(object, 1); }
    Some(object)
}

/// `lock`, with the calls that go when it does.
fn matching(g: &Graph, lock: NodeId, object: NodeId) -> Option<Vec<NodeId>> {
    let before = g.input(lock, 0);
    let mut calls = vec![lock];
    if g.op(before).is_region() {
        // find_unlocks_for_region
        for &way in &g.node(before).ins[1..] { calls.extend(unlock_before(g, way, object).map(|u| vec![u]).or_else(|| through_branch(g, way, object))?); }
    } else {
        calls.extend(unlock_before(g, before, object).map(|u| vec![u]).or_else(|| through_branch(g, before, object))?);
    }
    Some(calls)
}
/// find_matching_unlock
fn unlock_before(g: &Graph, control: NodeId, object: NodeId) -> Option<NodeId> {
    if g.op(control) != Op::Proj(Out::Control) { return None; }
    let unlock = g.input(control, 0);
    (locked_object(g, unlock, Callee::MonitorExit)? == object).then_some(unlock)
}
/// find_lock_and_unlock_through_if: the object is unlocked before a branch, and locked at once
/// on the other way, too.
fn through_branch(g: &Graph, way: NodeId, object: NodeId) -> Option<Vec<NodeId>> {
    let Op::IfProj(which) = g.op(way) else { return None };
    let branch = g.input(way, 0);
    let unlock = unlock_before(g, g.input(branch, 0), object)?;
    let [next] = *g.outs(g.projection_of_branch(branch, !which)?) else { return None };
    (locked_object(g, next, Callee::MonitorEnter)? == object).then(|| vec![unlock, next])
}
