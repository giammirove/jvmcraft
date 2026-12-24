//! Register allocation (c1_LinearScan), after Wimmer and Mössenböck, "Optimized
//! Interval Splitting in a Linear Scan Register Allocator".
//!
//! The instructions have even numbers in the order of the code. An interval is
//! where a virtual register is live; it can be split, so that the value is in
//! different places at different times. A split is at an odd position, just before
//! an instruction, with a move there, or at the start of a block, where the edges
//! into the block get the moves.

use crate::compiler::bit_set::BitSet;
use super::block_order::BlockOrder;
use super::ir::{is_float, BlockId, Ir};
use super::lir::*;
use crate::compiler::asm::x86_64::Xmm;
use crate::compiler::ci::signature::BasicType;
use crate::compiler::Bailout;

const MAX: i32 = i32::MAX;
const NUM_CPU: usize = CPU_REGS.len();
const NUM_REGS: usize = NUM_CPU + FPU_REGS as usize;

/// Of a physical register that is handed out.
fn reg_index(o: Opr) -> Option<usize> {
    match o {
        Opr::Cpu(r) => CPU_REGS.iter().position(|&c| c == r),
        Opr::Fpu(Xmm(x)) if x < FPU_REGS => Some(NUM_CPU + x as usize),
        _ => None,
    }
}
fn reg_at(i: usize) -> Opr {
    if i < NUM_CPU { Opr::Cpu(CPU_REGS[i]) } else { Opr::Fpu(Xmm((i - NUM_CPU) as u8)) }
}

/// Ascending ranges [from, to), with holes between them. While they are built,
/// back to front, they are in reverse order.
#[derive(Clone, Default)]
struct Ranges(Vec<(i32, i32)>);

impl Ranges {
    fn add(&mut self, from: i32, to: i32) {
        match self.0.last_mut() {
            Some(first) if first.0 <= to => *first = (first.0.min(from), first.1.max(to)),
            _ => self.0.push((from, to)),
        }
    }
    fn from(&self) -> i32 { self.0[0].0 }
    fn to(&self) -> i32 { self.0[self.0.len() - 1].1 }
    fn covers(&self, pos: i32) -> bool {
        let next = self.0.partition_point(|r| r.1 <= pos);
        self.0.get(next).is_some_and(|r| r.0 <= pos)
    }
    /// The first position at or after `start` in both, or MAX.
    fn intersection(&self, other: &Ranges, start: i32) -> i32 {
        let mut i = self.0.partition_point(|r| r.1 <= start);
        let mut j = other.0.partition_point(|r| r.1 <= start);
        while let (Some(a), Some(b)) = (self.0.get(i), other.0.get(j)) {
            let (from, to) = (a.0.max(b.0).max(start), a.1.min(b.1));
            if from < to { return from; }
            if a.1 <= b.1 { i += 1 } else { j += 1 }
        }
        MAX
    }
}

struct Interval {
    /// The virtual register, which is also the index of the unsplit interval.
    parent: usize,
    ranges: Ranges,
    /// Ascending, once built.
    uses: Vec<(i32, UseKind)>,
    location: Option<Opr>,
}

impl Interval {
    fn from(&self) -> i32 { self.ranges.from() }
    fn to(&self) -> i32 { self.ranges.to() }
    fn next_usage(&self, kind: UseKind, from: i32) -> i32 {
        self.uses.iter().find(|u| u.0 >= from && u.1 >= kind).map_or(MAX, |u| u.0)
    }
    fn first_usage(&self, kind: UseKind) -> i32 { self.next_usage(kind, 0) }
    fn next_loop_end(&self, from: i32) -> i32 {
        self.uses.iter().find(|u| u.0 >= from && u.1 == UseKind::LoopEnd).map_or(MAX, |u| u.0)
    }
    fn previous_usage(&self, kind: UseKind, to: i32) -> i32 {
        self.uses.iter().rev().find(|u| u.0 <= to && u.1 >= kind).map_or(0, |u| u.0)
    }
    fn has_hole_between(&self, from: i32, to: i32) -> bool {
        // A range that ends at `to` has no hole before it.
        let next = self.ranges.0.partition_point(|r| r.1 < from);
        !self.ranges.0.get(next).is_some_and(|r| r.0 <= from && to <= r.1)
    }
}

/// When a spilled value is written to its slot (IntervalSpillState).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum SpillState {
    /// It has several definitions: at each split.
    Several,
    NotSpilled,
    Once,
    /// Where it is defined, once and for all.
    AtDefinition,
    /// It came from the caller's frame and is there already.
    InMemory,
}

/// Of moves in the same place: on the edges into the block and behind a
/// definition, at a split, on the edge out of the block.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Order { First, Split, Last }

/// About a virtual register.
struct Virtual {
    ty: BasicType,
    definitions: u32,
    definition: i32,
    spill: SpillState,
    slot: Option<Opr>,
    /// The other side of a move: the register to prefer.
    hint: Option<Opr>,
    /// All intervals of it.
    parts: Vec<usize>,
}

pub(crate) struct LinearScan<'a> {
    ir: &'a Ir,
    order: &'a BlockOrder,
    lir: &'a mut Lir,
    /// By position in the order: the number of the block's first instruction, and
    /// one past those of its last.
    bounds: Vec<(i32, i32)>,
    /// The block of each instruction, as a position in the order.
    block_of: Vec<u32>,
    is_call: Vec<bool>,
    live_in: Vec<BitSet>,
    live_out: Vec<BitSet>,
    virtuals: Vec<Virtual>,
    /// The first ones are those of the virtual registers.
    intervals: Vec<Interval>,
    fixed: Vec<Ranges>,
    slots: u32,

    // The walk over the intervals:
    /// By descending start.
    unhandled: Vec<usize>,
    active: Vec<usize>,
    inactive: Vec<usize>,
    position: i32,
    /// Intervals that start with a move from the place of the part before.
    moves: Vec<usize>,
}

/// The number of spill slots.
pub(crate) fn allocate_registers(ir: &Ir, order: &BlockOrder, lir: &mut Lir) -> Result<u32, Bailout> {
    let mut s = LinearScan::new(ir, order, lir);
    s.compute_live_sets();
    s.build_intervals();
    s.walk()?;
    s.compute_oop_maps();
    let edge_moves = s.resolve_data_flow();
    s.resolve_debug_info();
    s.assign_registers();
    s.insert_moves(edge_moves);
    Ok(s.slots)
}

impl<'a> LinearScan<'a> {
    fn new(ir: &'a Ir, order: &'a BlockOrder, lir: &'a mut Lir) -> Self {
        let (mut bounds, mut block_of, mut is_call) = (vec![], vec![], vec![]);
        let mut id = 0;
        for (i, b) in order.order.iter().enumerate() {
            let ops = &lir.blocks[b.idx()];
            bounds.push((id, id + 2 * ops.len() as i32));
            id += 2 * ops.len() as i32;
            block_of.extend(ops.iter().map(|_| i as u32));
            is_call.extend(ops.iter().map(LirOp::is_call));
        }
        let virtuals = lir.virtuals.iter().map(|&ty| Virtual {
            ty, definitions: 0, definition: 0, spill: SpillState::NotSpilled, slot: None, hint: None, parts: vec![],
        }).collect();
        LinearScan {
            ir, order, lir, bounds, block_of, is_call, live_in: vec![], live_out: vec![], virtuals, intervals: vec![],
            fixed: vec![Ranges::default(); NUM_REGS], slots: 0,
            unhandled: vec![], active: vec![], inactive: vec![], position: 0, moves: vec![],
        }
    }

    /// The block with an instruction number, as a position in the order.
    fn block_at(&self, pos: i32) -> usize { self.block_of[(pos as usize / 2).min(self.block_of.len() - 1)] as usize }
    fn is_block_begin(&self, pos: i32) -> bool { pos == 0 || self.block_at(pos) != self.block_at(pos - 1) }
    fn loop_depth(&self, block: usize) -> u32 { self.order.loop_depth[self.order.order[block].idx()] }

    /// Which virtual registers are live at the start and the end of each block.
    fn compute_live_sets(&mut self) {
        let (n, count) = (self.ir.blocks.len(), self.virtuals.len());
        let mut used = vec![BitSet::new(count); n];
        let mut defined = vec![BitSet::new(count); n];
        // By block: its handlers, with what is defined when it can first go there.
        let mut to_handlers: Vec<Vec<(BlockId, BitSet)>> = vec![vec![]; n];
        for b in 0..n {
            for op in &mut self.lir.blocks[b] {
                for h in op.info_mut().into_iter().flat_map(|info| &info.handlers) {
                    if to_handlers[b].iter().all(|known| known.0 != h.block) { to_handlers[b].push((h.block, defined[b].clone())); }
                }
                for wanted in [Mode::Input, Mode::Output] {
                    op.visit(&mut |o, mode, _| {
                        let Opr::Virtual(v) = *o else { return };
                        if mode != wanted { return; }
                        if mode == Mode::Output { defined[b].insert(v as usize); }
                        else if !defined[b].contains(v as usize) { used[b].insert(v as usize); }
                    });
                }
            }
        }
        self.live_in = used;
        self.live_out = vec![BitSet::new(count); n];
        loop {
            let mut changed = false;
            for &b in self.order.order.iter().rev() {
                // What a handler needs counts as live to the end of the block.
                for s in self.ir.block(b).successors_and_handlers() {
                    if self.live_out[b.idx()].union(&self.live_in[s.idx()]) {
                        changed = true;
                        let mut through = self.live_out[b.idx()].clone();
                        through.subtract(&defined[b.idx()]);
                        self.live_in[b.idx()].union(&through);
                    }
                }
                // The block may give a phi its next value after that.
                for (h, defined) in &to_handlers[b.idx()] {
                    let mut needed = self.live_in[h.idx()].clone();
                    needed.subtract(defined);
                    changed |= self.live_in[b.idx()].union(&needed);
                }
            }
            if !changed { break; }
        }
        debug_assert!(self.live_in[Ir::ENTRY.idx()].is_empty(), "values used without a definition");
    }

    fn build_intervals(&mut self) {
        let count = self.virtuals.len();
        let mut intervals: Vec<Interval> = (0..count)
            .map(|parent| Interval { parent, ranges: Ranges::default(), uses: vec![], location: None }).collect();
        // By loop: the registers that appear in it.
        let mut in_loop = vec![BitSet::new(count); self.order.loops.len()];
        for (l, blocks) in self.order.loops.iter().enumerate() {
            for b in blocks.iter() {
                for op in &mut self.lir.blocks[b] {
                    op.visit(&mut |o, _, _| if let Opr::Virtual(v) = *o { in_loop[l].insert(v as usize) });
                }
            }
        }

        for (i, &b) in self.order.order.iter().enumerate().rev() {
            let (from, to) = self.bounds[i];
            for v in self.live_out[b.idx()].iter() {
                intervals[v].ranges.add(from, to);
                if self.order.is_loop_end[b.idx()] && self.order.loop_index[b.idx()].is_some_and(|l| in_loop[l].contains(v)) {
                    intervals[v].uses.push((to - 1, UseKind::LoopEnd));
                }
            }
            for (j, op) in self.lir.blocks[b.idx()].iter_mut().enumerate().rev() {
                let id = from + 2 * j as i32;
                for wanted in [Mode::Output, Mode::Temp, Mode::Input] {
                    op.visit(&mut |o, mode, kind| {
                        if mode != wanted { return; }
                        let ranges = match *o {
                            Opr::Virtual(v) => {
                                if kind != UseKind::None { intervals[v as usize].uses.push((id, kind)); }
                                &mut intervals[v as usize].ranges
                            }
                            o => match reg_index(o) { Some(r) => &mut self.fixed[r], None => return },
                        };
                        match mode {
                            Mode::Input => ranges.add(from, id),
                            Mode::Temp => ranges.add(id, id + 1),
                            Mode::Output => {
                                match ranges.0.last_mut() {
                                    Some(first) if first.0 <= id => first.0 = id,
                                    // Never used.
                                    _ => ranges.add(id, id + 1),
                                }
                                if let Opr::Virtual(v) = *o {
                                    let v = &mut self.virtuals[v as usize];
                                    v.definitions += 1;
                                    v.definition = id;
                                }
                            }
                        }
                    });
                }
                for h in op.info_mut().into_iter().flat_map(|info| &info.handlers) {
                    for v in self.live_in[h.block.idx()].iter() { intervals[v].ranges.add(from, id + 1); }
                }
                // add_register_hints
                if let LirOp::Move { src, dst, .. } = *op {
                    if let (Opr::Virtual(d), true) = (dst, src.is_register()) { self.virtuals[d as usize].hint = Some(src); }
                    if let (Opr::Virtual(s), Opr::Cpu(_) | Opr::Fpu(_)) = (src, dst) {
                        self.virtuals[s as usize].hint.get_or_insert(dst);
                    }
                    // handle_method_arguments
                    if let (Opr::Virtual(d), Opr::Arg(_)) = (dst, src) {
                        intervals[d as usize].location = Some(src);
                        self.virtuals[d as usize].slot = Some(src);
                        self.virtuals[d as usize].spill = SpillState::InMemory;
                    }
                }
            }
        }

        for ranges in &mut self.fixed { ranges.0.reverse(); }
        for (v, interval) in intervals.iter_mut().enumerate() {
            interval.ranges.0.reverse();
            interval.uses.sort_by_key(|u| u.0);
            let about = &mut self.virtuals[v];
            about.parts.push(v);
            if about.definitions > 1 { about.spill = SpillState::Several; }
        }
        self.unhandled = (0..count).filter(|&v| !intervals[v].ranges.0.is_empty()).collect();
        self.unhandled.sort_by_key(|&v| std::cmp::Reverse(intervals[v].from()));
        self.intervals = intervals;
    }

    // ─── LinearScanWalker ───────────────────────────────────────────────────

    fn walk(&mut self) -> Result<(), Bailout> {
        while let Some(current) = self.unhandled.pop() {
            let pos = self.intervals[current].from();
            self.position = pos;
            for i in std::mem::take(&mut self.active).into_iter().chain(std::mem::take(&mut self.inactive)) {
                let ranges = &self.intervals[i].ranges;
                if ranges.to() <= pos { continue; }
                if ranges.covers(pos) { self.active.push(i) } else { self.inactive.push(i) }
            }
            // activate_current
            if self.intervals[current].location.is_some() {
                self.split_stack_interval(current)?;
            } else if self.no_allocation_possible(current) || !self.allocate_free_register(current)? {
                self.allocate_blocked_register(current)?;
            }
            if self.intervals[current].location.and_then(reg_index).is_some() { self.active.push(current); }
        }
        Ok(())
    }

    /// The registers of an interval's type.
    fn candidates(&self, i: usize) -> std::ops::Range<usize> {
        if is_float(self.virtuals[self.intervals[i].parent].ty) { NUM_CPU..NUM_REGS } else { 0..NUM_CPU }
    }

    /// The next instruction is a call, which keeps no register.
    fn no_allocation_possible(&self, i: usize) -> bool {
        let from = self.intervals[i].from();
        from % 2 == 1 && self.is_call.get(from as usize / 2 + 1) == Some(&true)
    }

    fn allocate_free_register(&mut self, current: usize) -> Result<bool, Bailout> {
        let mut free_until = [0; NUM_REGS];
        let cur = &self.intervals[current];
        let (from, to) = (cur.from(), cur.to());
        for r in self.candidates(current) { free_until[r] = self.fixed[r].intersection(&cur.ranges, from); }
        for &i in &self.active { if let Some(r) = self.intervals[i].location.and_then(reg_index) { free_until[r] = 0; } }
        for &i in &self.inactive {
            let Some(r) = self.intervals[i].location.and_then(reg_index) else { continue };
            free_until[r] = free_until[r].min(self.intervals[i].ranges.intersection(&cur.ranges, from));
        }

        let hint = self.register_hint(current);
        // find_free_reg: one that is free for long enough, but no longer than
        // needed; or else the one that is free longest.
        let candidates = || self.candidates(current);
        let full = candidates().filter(|&r| free_until[r] >= to).min_by_key(|&r| (Some(r) != hint, free_until[r]));
        let partial = || candidates().filter(|&r| free_until[r] > from + 1)
            .min_by_key(|&r| (Some(r) != hint, -free_until[r]));
        let Some(reg) = full.or_else(partial) else { return Ok(false) };
        self.intervals[current].location = Some(reg_at(reg));
        if free_until[reg] < to { self.split_when_partial_register_available(current, free_until[reg])?; }
        Ok(true)
    }

    /// Interval::register_hint
    fn register_hint(&self, i: usize) -> Option<usize> {
        match self.virtuals[self.intervals[i].parent].hint? {
            Opr::Virtual(v) => {
                // The part that ends where this one starts, or any with a register.
                let parts = || self.virtuals[v as usize].parts.iter()
                    .filter_map(|&p| Some((p, self.intervals[p].location.and_then(reg_index)?)));
                let from = self.intervals[i].from();
                parts().find(|&(p, _)| self.intervals[p].from() < from && from <= self.intervals[p].to())
                    .or_else(|| parts().next()).map(|p| p.1)
            }
            o => reg_index(o),
        }
    }

    /// alloc_locked_reg: take a register from the intervals that need it last, or
    /// spill the current one.
    fn allocate_blocked_register(&mut self, current: usize) -> Result<(), Bailout> {
        let cur = &self.intervals[current];
        let (from, to) = (cur.from(), cur.to());
        // Until where a register can be had by spilling, and until where at all.
        let mut use_pos = [0; NUM_REGS];
        let mut block_pos = [0; NUM_REGS];
        for r in self.candidates(current) {
            block_pos[r] = self.fixed[r].intersection(&cur.ranges, from);
            if block_pos[r] == from { block_pos[r] = 0; }
            use_pos[r] = block_pos[r];
        }
        let mut holders: Vec<(usize, usize)> = vec![];
        for (list, active) in [(&self.active, true), (&self.inactive, false)] {
            for &i in list {
                let it = &self.intervals[i];
                let Some(r) = it.location.and_then(reg_index) else { continue };
                if active || it.ranges.intersection(&cur.ranges, from) != MAX {
                    use_pos[r] = use_pos[r].min(it.next_usage(UseKind::LoopEnd, from)).min(it.to());
                    holders.push((r, i));
                }
            }
        }

        let first_must = cur.first_usage(UseKind::Must);
        let needed_until = first_must.min(from + 1);
        let best = self.candidates(current).filter(|&r| use_pos[r] > needed_until).max_by_key(|&r| (use_pos[r], std::cmp::Reverse(r)));
        match best.filter(|&r| use_pos[r] > first_must) {
            None => {
                if first_must <= from + 1 { return Err("LinearScan: no register found"); }
                self.split_and_spill(current, true)
            }
            Some(reg) => {
                self.intervals[current].location = Some(reg_at(reg));
                if block_pos[reg] <= to && block_pos[reg] != MAX { self.split_when_partial_register_available(current, block_pos[reg])?; }
                for (r, i) in holders {
                    if r != reg { continue; }
                    let was_active = self.active.contains(&i);
                    self.active.retain(|&a| a != i);
                    self.inactive.retain(|&a| a != i);
                    self.split_and_spill(i, was_active)?;
                }
                Ok(())
            }
        }
    }

    fn split_and_spill(&mut self, i: usize, active: bool) -> Result<(), Bailout> {
        let pos = self.position;
        if !active {
            // It is in a hole: the rest starts again after it.
            return self.split_before_usage(i, pos + 1, pos + 1);
        }
        let min = pos + 1;
        let max = self.intervals[i].next_usage(UseKind::Must, min).min(self.intervals[i].to());
        self.split_before_usage(i, min, max)?;
        self.split_for_spilling(i)
    }

    /// Give the part of an interval that starts on the stack up to its first use
    /// that wants a register.
    fn split_stack_interval(&mut self, i: usize) -> Result<(), Bailout> {
        let it = &self.intervals[i];
        let max = it.first_usage(UseKind::Should).min(it.to());
        let min = self.position + 1;
        if max < min { return Err("LinearScan: no register found"); }
        self.split_before_usage(i, min, max)
    }

    fn split_when_partial_register_available(&mut self, i: usize, until: i32) -> Result<(), Bailout> {
        let it = &self.intervals[i];
        let min = it.previous_usage(UseKind::Should, until).max(it.from() + 1);
        self.split_before_usage(i, min, until)
    }

    /// Split at the best position in [min, max]. The second part is allocated
    /// later.
    fn split_before_usage(&mut self, i: usize, min: i32, max: i32) -> Result<(), Bailout> {
        let mut pos = self.find_optimal_split_position(i, min, max, true);
        let it = &self.intervals[i];
        if pos >= it.to() && it.next_usage(UseKind::Must, min) == MAX { return Ok(()); }
        let at_block = self.is_block_begin(pos);
        let needs_move = !at_block && !it.has_hole_between(pos - 1, pos);
        if !at_block { pos = (pos - 1) | 1; }
        if pos <= it.from() || pos >= it.to() { return Err("LinearScan: cannot split an interval"); }
        let part = self.split(i, pos);
        if needs_move { self.moves.push(part); }
        let from = self.intervals[part].from();
        let at = self.unhandled.partition_point(|&u| self.intervals[u].from() > from);
        self.unhandled.insert(at, part);
        Ok(())
    }

    /// Split an active interval behind its last use. The second part is on the
    /// stack for good.
    fn split_for_spilling(&mut self, i: usize) -> Result<(), Bailout> {
        let max = self.position;
        let it = &self.intervals[i];
        let min = (it.previous_usage(UseKind::Should, max) + 1).max(it.from());
        if min == it.from() || max == it.from() {
            // It has not needed a register so far.
            self.assign_spill_slot(i, min);
            // The parts before it that never need one either: no use in a register
            // for a short time between two times in memory.
            let mut from = self.intervals[i].from();
            while let Some(before) = self.part_before(self.intervals[i].parent, from) {
                if self.intervals[before].location.is_some_and(|l| l.is_register()) {
                    if self.intervals[before].first_usage(UseKind::Should) != MAX { break; }
                    self.intervals[before].location = self.virtuals[self.intervals[i].parent].slot;
                }
                from = self.intervals[before].from();
            }
            return Ok(());
        }
        let mut pos = self.find_optimal_split_position(i, min, max, false);
        let at_block = self.is_block_begin(pos);
        if !at_block { pos = (pos - 1) | 1; }
        if pos <= it.from() || pos >= it.to() { return Err("LinearScan: cannot split an interval"); }
        let needs_move = !at_block && self.intervals[i].ranges.covers(pos - 1) && self.intervals[i].ranges.covers(pos);
        let part = self.split(i, pos);
        self.assign_spill_slot(part, pos);
        if needs_move { self.moves.push(part); }
        Ok(())
    }

    /// split_child_before_op_id: the last part of a register that ends at or before
    /// `pos`.
    fn part_before(&self, v: usize, pos: i32) -> Option<usize> {
        self.virtuals[v].parts.iter().copied().filter(|&p| self.intervals[p].to() <= pos).max_by_key(|&p| self.intervals[p].to())
    }

    fn find_optimal_split_position(&self, i: usize, min: i32, max: i32, for_loops: bool) -> i32 {
        if min >= max { return max; }
        let (min_block, max_block) = (self.block_at(min - 1), self.block_at(max - 1));
        let it = &self.intervals[i];
        if min_block == max_block || (it.has_hole_between(max - 1, max) && !self.is_block_begin(max)) { return max; }
        if for_loops {
            // Reload a value that a loop doesn't need after the loop.
            let loop_end = it.next_loop_end(self.bounds[min_block].1);
            if loop_end < max {
                let loop_block = self.block_at(loop_end);
                let pos = self.best_block_boundary(min_block, loop_block, self.bounds[loop_block].1);
                if pos != self.bounds[loop_block].1 { return pos; }
            }
        }
        self.best_block_boundary(min_block, max_block, max)
    }

    /// The last block boundary in the fewest loops.
    fn best_block_boundary(&self, min_block: usize, max_block: usize, max: i32) -> i32 {
        let (from, to) = self.bounds[max_block];
        let mut pos = if to > max { from } else { to };
        let mut depth = self.loop_depth(max_block);
        for b in (min_block..max_block).rev() {
            if self.loop_depth(b) < depth {
                depth = self.loop_depth(b);
                pos = self.bounds[b].1;
            }
        }
        pos
    }

    fn split(&mut self, i: usize, pos: i32) -> usize {
        let it = &mut self.intervals[i];
        let mut ranges = it.ranges.0.split_off(it.ranges.0.partition_point(|r| r.1 <= pos));
        if ranges[0].0 < pos {
            it.ranges.0.push((ranges[0].0, pos));
            ranges[0].0 = pos;
        }
        let uses = it.uses.split_off(it.uses.partition_point(|u| u.0 < pos));
        let parent = it.parent;
        self.intervals.push(Interval { parent, ranges: Ranges(ranges), uses, location: None });
        let part = self.intervals.len() - 1;
        self.virtuals[parent].parts.push(part);
        part
    }

    fn assign_spill_slot(&mut self, i: usize, pos: i32) {
        let parent = self.intervals[i].parent;
        let spilled_in = self.loop_depth(self.block_at(pos));
        let defined_in = self.loop_depth(self.block_at(self.virtuals[parent].definition));
        let slots = &mut self.slots;
        let v = &mut self.virtuals[parent];
        let slot = *v.slot.get_or_insert_with(|| { *slots += 1; Opr::Slot(*slots - 1) });
        v.spill = match v.spill {
            // change_spill_state: not in a loop because of a spill outside of it.
            SpillState::NotSpilled if defined_in >= spilled_in && defined_in > 0 => SpillState::Once,
            SpillState::NotSpilled | SpillState::Once => SpillState::AtDefinition,
            state => state,
        };
        self.intervals[i].location = Some(slot);
    }

    // ─── Afterwards ─────────────────────────────────────────────────────────

    /// Where a virtual register is. As an input it is so just before `pos`.
    fn location(&self, v: usize, pos: i32, input: bool) -> Opr {
        let at = |&p: &usize| {
            let it = &self.intervals[p];
            if input { it.from() < pos && pos <= it.to() } else { it.from() <= pos && pos < it.to() }
        };
        // Parts can have the other's range in a hole.
        let covers = |&p: &usize| self.intervals[p].ranges.covers(if input { pos - 1 } else { pos });
        let parts = &self.virtuals[v].parts;
        let part = parts.iter().copied().find(|p| at(p) && covers(p)).expect("the register is live here");
        self.intervals[part].location.expect("each interval has a location")
    }

    /// Whether a move to the stack can be left out: the value is there already.
    fn is_stored(&self, v: usize, to: Opr) -> bool {
        to.is_stack() && matches!(self.virtuals[v].spill, SpillState::AtDefinition | SpillState::InMemory)
    }

    /// The moves on the edges between blocks: the block, the index of the
    /// instruction to go before, and the moves.
    fn resolve_data_flow(&self) -> Vec<(BlockId, usize, Order, Vec<LirOp>)> {
        let mut number = vec![0; self.ir.blocks.len()];
        for (i, b) in self.order.order.iter().enumerate() { number[b.idx()] = i; }
        let mut out = vec![];
        for &from in &self.order.order {
            let successors = self.ir.block(from).end.successors();
            for &to in &successors {
                let moves: Vec<_> = self.live_in[to.idx()].iter().filter_map(|v| {
                    let src = self.location(v, self.bounds[number[from.idx()]].1 - 1, false);
                    let dst = self.location(v, self.bounds[number[to.idx()]].0, false);
                    (src != dst && !self.is_stored(v, dst)).then_some((self.virtuals[v].ty, src, dst))
                }).collect();
                if moves.is_empty() { continue; }
                let moves = sequentialize(moves, scratch_for);
                if successors.len() == 1 {
                    out.push((from, self.lir.blocks[from.idx()].len() - 1, Order::Last, moves));
                } else {
                    debug_assert_eq!(self.ir.block(to).preds.len(), 1, "critical edges are split");
                    out.push((to, 1, Order::First, moves));
                }
            }
        }
        out
    }

    /// Where the values for the interpreter are when an instruction calls something, and
    /// the moves from where values are then to where an exception handler expects them.
    fn resolve_debug_info(&mut self) {
        let start_of: fxhash::FxHashMap<_, _> = self.order.order.iter().zip(&self.bounds).map(|(&b, bounds)| (b, bounds.0)).collect();
        for (i, &b) in self.order.order.iter().enumerate() {
            let mut ops = std::mem::take(&mut self.lir.blocks[b.idx()]);
            for (j, op) in ops.iter_mut().enumerate() {
                let id = self.bounds[i].0 + 2 * j as i32;
                let Some(info) = op.info_mut() else { continue };
                let place = |o: Opr, pos: i32| if let Opr::Virtual(v) = o { self.location(v as usize, pos, false) } else { o };
                for value in info.states.iter_mut().flat_map(StateValues::values_mut) { *value = place(*value, id); }
                for h in &mut info.handlers {
                    let start = start_of[&h.block];
                    let mut moves: Vec<_> = self.live_in[h.block.idx()].iter().filter_map(|v| {
                        let (src, dst) = (self.location(v, id, false), self.location(v, start, false));
                        (!self.is_stored(v, dst)).then_some((self.virtuals[v].ty, src, dst))
                    }).collect();
                    moves.extend(std::mem::take(&mut h.phis).into_iter().map(|(ty, value, phi)| (ty, place(value, id), place(phi, start))));
                    h.moves = sequentialize(moves, scratch_for);
                }
            }
            self.lir.blocks[b.idx()] = ops;
        }
    }

    /// LinearScan::compute_oop_map of each instruction that needs one: where the
    /// references are that live on after it.
    fn compute_oop_maps(&mut self) {
        let mut maps: Vec<(i32, Vec<Opr>)> = vec![];
        for (i, &b) in self.order.order.iter().enumerate() {
            for (j, op) in self.lir.blocks[b.idx()].iter_mut().enumerate() {
                if op.info_mut().is_some() { maps.push((self.bounds[i].0 + 2 * j as i32, vec![])); }
            }
        }
        for (v, about) in self.virtuals.iter().enumerate() {
            if about.ty != BasicType::Object { continue; }
            for &p in &about.parts {
                let Some(location) = self.intervals[p].location else { continue };
                for &(from, to) in &self.intervals[p].ranges.0 {
                    let first = maps.partition_point(|m| m.0 < from);
                    for (id, oops) in maps[first..].iter_mut().take_while(|m| m.0 < to) {
                        // The result isn't there yet.
                        if *id == about.definition { continue; }
                        oops.push(location);
                        // Its slot has it too, and may be all that is read later.
                        if let Some(slot) = about.slot.filter(|&s| s != location && self.is_stored(v, s)) { oops.push(slot); }
                    }
                }
            }
        }
        let mut maps = maps.into_iter();
        for &b in &self.order.order {
            for info in self.lir.blocks[b.idx()].iter_mut().filter_map(LirOp::info_mut) {
                info.oops = maps.next().expect("a map for each").1;
            }
        }
    }

    fn assign_registers(&mut self) {
        for (i, &b) in self.order.order.iter().enumerate() {
            let mut ops = std::mem::take(&mut self.lir.blocks[b.idx()]);
            for (j, op) in ops.iter_mut().enumerate() {
                let id = self.bounds[i].0 + 2 * j as i32;
                op.visit(&mut |o, mode, _| {
                    if let Opr::Virtual(v) = *o { *o = self.location(v as usize, id, mode == Mode::Input); }
                });
            }
            self.lir.blocks[b.idx()] = ops;
        }
    }

    /// Insert the moves on edges, at splits, and those that store a value where it
    /// is defined.
    fn insert_moves(&mut self, edge_moves: Vec<(BlockId, usize, Order, Vec<LirOp>)>) {
        // (block, index of the instruction to go before, order among those there)
        let mut inserted: Vec<((usize, usize, Order), Vec<LirOp>)> = edge_moves.into_iter()
            .map(|(b, index, order, ops)| ((b.idx(), index, order), ops)).collect();
        let place = |s: &Self, id: i32| {
            let block = s.block_at(id);
            (s.order.order[block].idx(), ((id - s.bounds[block].0) / 2) as usize)
        };
        for (v, about) in self.virtuals.iter().enumerate() {
            if about.spill != SpillState::AtDefinition { continue; }
            let (src, dst) = (self.location(v, about.definition, false), about.slot.expect("spilled"));
            if src == dst { continue; }
            let (b, index) = place(self, about.definition);
            inserted.push(((b, index + 1, Order::First), vec![LirOp::Move { ty: about.ty, src, dst }]));
        }
        let mut splits: std::collections::BTreeMap<i32, Vec<_>> = Default::default();
        for &part in &self.moves {
            let it = &self.intervals[part];
            let (pos, dst) = (it.from(), it.location.expect("allocated"));
            let src = self.location(it.parent, pos - 1, false);
            if src != dst && !self.is_stored(it.parent, dst) {
                splits.entry(pos).or_default().push((self.virtuals[it.parent].ty, src, dst));
            }
        }
        for (pos, moves) in splits {
            let (b, index) = place(self, pos + 1);
            inserted.push(((b, index, Order::Split), sequentialize(moves, scratch_for)));
        }

        // Back to front, so that the indices stay valid.
        inserted.sort_by_key(|i| std::cmp::Reverse(i.0));
        for ((b, index, _), ops) in inserted { self.lir.blocks[b].splice(index..index, ops); }
    }
}

fn scratch_for(ty: BasicType) -> Opr { if is_float(ty) { Opr::Fpu(FPU_SCRATCH) } else { Opr::Cpu(SCRATCH) } }
