//! tableswitch and lookupswitch, by what the profile tells of the keys (share/opto/parse2.cpp).

use super::graph::{NodeId, Op, Test};
use super::parse::{Parser, FAIR, NEVER, UNKNOWN_COUNT};
use super::types::Kind;
use crate::compiler::method_data::ProfileKind;
use crate::compiler::policy::is_mature;
use crate::compiler::runtime::vm_calls::TrapReason;
use crate::compiler::Bailout;

/// Keys that go to the same bytecode.
#[derive(Copy, Clone, Debug, PartialEq)]
struct SwitchRange {
    low: i32,
    high: i32,
    /// None: they never came.
    to: Option<usize>,
    count: f32,
}

/// The ranges of a switch, by ascending keys.
struct SwitchRanges {
    ranges: Vec<SwitchRange>,
    /// Those that never came shall trap.
    trim: bool,
}

impl SwitchRanges {
    /// SwitchRange::adjoinRange. With `trim` those that came and those that didn't stay apart.
    fn add(&mut self, range: SwitchRange) {
        if let Some(last) = self.ranges.last_mut() {
            debug_assert_eq!(last.high.checked_add(1), Some(range.low));
            let is_one = if self.trim { (last.count == 0.0) == (range.count == 0.0) && (range.count == 0.0 || last.to == range.to) } else { last.to == range.to };
            if is_one {
                if last.to != range.to { last.to = None; }
                last.high = range.high;
                last.count += range.count;
                return;
            }
        }
        self.ranges.push(range);
    }
    /// merge_ranges: with neighbours that go to the same place anyway, as fewer tests are better
    /// than fewer keys.
    fn merge(self) -> Vec<SwitchRange> {
        if !self.trim { return self.ranges; }
        let mut merged = SwitchRanges { ranges: vec![], trim: false };
        for r in self.ranges { merged.add(r); }
        for r in merged.ranges.iter_mut().filter(|r| r.count == 0.0) { r.to = None; }
        merged.ranges
    }

    /// Parse::do_tableswitch. `counts`: of each case, and of all other keys.
    fn of_table(low: i32, targets: &[usize], default: usize, counts: Option<(Vec<f32>, f32)>, trim: bool) -> Vec<SwitchRange> {
        let high = low + (targets.len() - 1) as i32;
        let sides = (low != i32::MIN) as u8 + (high != i32::MAX) as u8;
        let others = counts.as_ref().map_or(1.0, |c| c.1 / sides.max(1) as f32);
        let mut all = SwitchRanges { ranges: vec![], trim };
        if low != i32::MIN { all.add(SwitchRange { low: i32::MIN, high: low - 1, to: Some(default), count: others }); }
        for (i, &to) in targets.iter().enumerate() {
            let key = low + i as i32;
            all.add(SwitchRange { low: key, high: key, to: Some(to), count: counts.as_ref().map_or(1.0, |c| c.0[i]) });
        }
        if high != i32::MAX { all.add(SwitchRange { low: high + 1, high: i32::MAX, to: Some(default), count: others }); }
        all.merge()
    }
    /// Parse::do_lookupswitch. `cases`: by ascending key.
    fn of_lookup(cases: &[(i32, usize)], default: usize, counts: Option<(Vec<f32>, f32)>, trim: bool) -> Vec<SwitchRange> {
        // For each of the other keys.
        let each = counts.as_ref().map_or(1.0, |c| c.1 / (u32::MAX - cases.len() as u32) as f32);
        let mut all = SwitchRanges { ranges: vec![], trim };
        let mut next = Some(i32::MIN);
        for (i, &(key, to)) in cases.iter().enumerate() {
            if let Some(low) = next.filter(|&low| low < key) { all.add(SwitchRange { low, high: key - 1, to: Some(default), count: each * (key as f32 - low as f32) }); }
            all.add(SwitchRange { low: key, high: key, to: Some(to), count: counts.as_ref().map_or(1.0, |c| c.0[i]) });
            next = key.checked_add(1);
        }
        if let Some(low) = next { all.add(SwitchRange { low, high: i32::MAX, to: Some(default), count: each * (i32::MAX as f32 - (low - 1) as f32) }); }
        all.merge()
    }
}

fn sum_of(ranges: &[SwitchRange]) -> f32 { ranges.iter().map(|r| r.count).sum() }
/// if_prob and if_cnt
fn likelihood(count: f32, total: f32) -> (f32, f32) {
    let probability = if total == 0.0 { FAIR } else { (count / total).clamp(NEVER, 1.0 - NEVER) };
    (probability, if count == 0.0 { UNKNOWN_COUNT } else { count })
}

/// How many tests a binary search takes on average (compute_tree_cost).
fn cost_of_search(ranges: &[SwitchRange], total: f32) -> f32 {
    let count = sum_of(ranges);
    if ranges.len() < 2 || count == 0.0 { return 0.0; }
    let mut below = 0.0;
    let middle = ranges.iter().position(|r| { below += r.count; below > count / 2.0 }).unwrap_or(ranges.len() - 1);
    count / total + cost_of_search(&ranges[..middle], total) + cost_of_search(&ranges[middle.max(1)..], total)
}

/// All but the one at `i`. If those next to it go to the same place they become one, as its keys don't come any more.
fn without(ranges: &[SwitchRange], i: usize) -> Vec<SwitchRange> {
    let mut rest = SwitchRanges { ranges: ranges[..i].to_vec(), trim: false };
    if let (Some(last), true) = (rest.ranges.last_mut(), i + 1 < ranges.len()) { last.high = ranges[i].high; }
    if let Some(&next) = ranges.get(i + 1) { if rest.ranges.is_empty() { rest.ranges.push(next); } else { rest.add(next); } }
    rest.ranges.extend(ranges.iter().skip(i + 2));
    rest.ranges
}

impl Parser<'_> {
    pub(super) fn table_switch(&mut self, low: i32, targets: &[usize], default: usize) -> Result<(), Bailout> {
        let trim = self.can_trim();
        let key = self.pop()?;
        self.switch(key, SwitchRanges::of_table(low, targets, default, self.case_counts(targets.len()), trim), trim)
    }
    pub(super) fn lookup_switch(&mut self, cases: &[(i32, usize)], default: usize) -> Result<(), Bailout> {
        let trim = self.can_trim();
        let key = self.pop()?;
        self.switch(key, SwitchRanges::of_lookup(cases, default, self.case_counts(cases.len()), trim), trim)
    }
    /// HotSpot doesn't once this switch has trapped, and keeps code for cases that it knows nothing
    /// of. But a case that has trapped was counted, so it doesn't again.
    fn can_trim(&self) -> bool {
        !self.is_type_flow && !self.scope.method.compilation.data().is_some_and(|d| d.has_too_many_traps_in_all(TrapReason::UnstableIf))
    }
    /// Of each case, and of all other keys.
    fn case_counts(&self, cases: usize) -> Option<(Vec<f32>, f32)> {
        if !is_mature(self.scope.method) { return None; }
        let profile = self.profile_here().filter(|p| p.kind == ProfileKind::MultiBranch { cases })?;
        Some(((0..cases).map(|i| profile.case_count(i) as f32).collect(), profile.count() as f32))
    }

    /// Parse::jump_switch_ranges at the top. All keys are in one of the ranges.
    fn switch(&mut self, key: NodeId, mut ranges: Vec<SwitchRange>, trim: bool) -> Result<(), Bailout> {
        if let Some(known) = self.g.ty(key).as_range() {
            ranges.retain(|r| r.high as i64 >= known.lo && r.low as i64 <= known.hi);
            if let Some(first) = ranges.first_mut() { first.low = first.low.max(known.lo as i32); }
            if let Some(last) = ranges.last_mut() { last.high = last.high.min(known.hi as i32); }
        }
        self.test_frequent_ranges(key, &mut ranges)?;
        self.search(key, &ranges, trim)
    }
    /// Parse::linear_search_switch_ranges: it can be better to test the most frequent ones first.
    fn test_frequent_ranges(&mut self, key: NodeId, ranges: &mut Vec<SwitchRange>) -> Result<(), Bailout> {
        let total = sum_of(ranges);
        let mut least = cost_of_search(ranges, total);
        let (mut extra, mut tested) = (1.0, 0.0);
        while ranges.len() >= 2 {
            let most = (1..ranges.len()).fold(0, |most, i| if ranges[i].count > ranges[most].count { i } else { most });
            let range = ranges[most];
            if range.count == 0.0 { break; }
            let rest = without(ranges, most);
            let cost = extra + cost_of_search(&rest, total);
            if cost >= least { break; }
            *ranges = rest;
            let low = self.g.int(range.low);
            let is_in = if range.low == range.high { self.condition(Op::Cmp(Kind::Int), Test::Eq, key, low) } else {
                let from_low = self.g.math(Op::Sub(Kind::Int), Kind::Int, &[key, low]);
                let width = self.g.int(range.high.wrapping_sub(range.low));
                self.condition(Op::CmpU(Kind::Int), Test::Le, from_low, width)
            };
            let (probability, count) = likelihood(range.count, total);
            let (yes, no) = self.branch(is_in, probability, count);
            self.map.control = yes;
            self.go_to_range(range, false)?;
            self.map.control = no;
            tested += range.count / total;
            extra += 1.0 - tested;
            least = cost;
        }
        Ok(())
    }
    /// jump_if_always_fork
    fn go_to_range(&mut self, range: SwitchRange, trim: bool) -> Result<(), Bailout> {
        if self.is_stopped() { return Ok(()); }
        match range.to {
            Some(to) if !(trim && range.count == 0.0) => self.jump_to(to),
            _ => { self.trap(self.map.control, TrapReason::UnstableIf); Ok(()) }
        }
    }
    /// Parse::jump_switch_ranges: a binary search, that splits the frequencies in halves.
    fn search(&mut self, key: NodeId, ranges: &[SwitchRange], trim: bool) -> Result<(), Bailout> {
        if self.is_stopped() { return Ok(()); }
        if let [range] = *ranges { return self.go_to_range(range, trim); }
        let total = sum_of(ranges);
        let mut so_far = 0.0;
        let middle = ranges.iter().position(|r| { so_far += r.count; so_far >= total / 2.0 }).unwrap_or(ranges.len() - 1);
        let range = ranges[middle];
        let bound = self.g.int(if middle == 0 { range.high } else { range.low });
        if range.low == range.high {
            let is_it = self.condition(Op::Cmp(Kind::Int), Test::Eq, key, bound);
            let (probability, count) = likelihood(range.count, total);
            let (yes, no) = self.branch(is_it, probability, count);
            self.map.control = yes;
            self.go_to_range(range, trim)?;
            self.map.control = no;
            if middle == 0 { return self.search(key, &ranges[1..], trim); }
            // Those above and below can go to the same place.
            let is_test_enough = matches!(ranges, [below, _, above] if below.to == above.to);
            if middle + 1 < ranges.len() && !is_test_enough {
                let is_below = self.condition(Op::Cmp(Kind::Int), Test::Lt, key, bound);
                let (probability, count) = likelihood(sum_of(&ranges[..middle]), total);
                let (below, above) = self.branch(is_below, probability, count);
                self.map.control = above;
                self.search(key, &ranges[middle + 1..], trim)?;
                self.map.control = below;
            }
            return self.search(key, &ranges[..middle], trim);
        }
        let upper = &ranges[middle.max(1)..];
        let is_above = self.condition(Op::Cmp(Kind::Int), if middle == 0 { Test::Gt } else { Test::Ge }, key, bound);
        let (probability, count) = likelihood(sum_of(upper), total);
        let (above, below) = self.branch(is_above, probability, count);
        self.map.control = above;
        self.search(key, upper, trim)?;
        self.map.control = below;
        self.search(key, &ranges[..middle.max(1)], trim)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(low: i32, high: i32, to: usize, count: f32) -> SwitchRange { SwitchRange { low, high, to: (to != 0).then_some(to), count } }

    #[test]
    fn ranges_by_profile() {
        let counts = || Some((vec![0.0, 100.0, 0.0, 0.0], 0.0));
        // Only one case came.
        assert_eq!(SwitchRanges::of_table(1, &[10, 20, 30, 40], 50, counts(), true),
            [range(i32::MIN, 1, 0, 0.0), range(2, 2, 20, 100.0), range(3, i32::MAX, 0, 0.0)]);
        assert_eq!(SwitchRanges::of_table(1, &[10, 20, 20, 40], 50, counts(), false).len(), 5);
        // Neighbours to the same place are one, even if one of them never came.
        assert_eq!(SwitchRanges::of_table(1, &[20, 20, 30, 40], 50, Some((vec![100.0, 0.0, 50.0, 0.0], 0.0)), true),
            [range(i32::MIN, 0, 0, 0.0), range(1, 2, 20, 100.0), range(3, 3, 30, 50.0), range(4, i32::MAX, 0, 0.0)]);
        let ends = SwitchRanges::of_lookup(&[(i32::MIN, 10), (5, 20), (i32::MAX, 30)], 50, None, true);
        assert_eq!(ends.iter().map(|r| (r.low, r.high, r.to)).collect::<Vec<_>>(),
            [(i32::MIN, i32::MIN, Some(10)), (i32::MIN + 1, 4, Some(50)), (5, 5, Some(20)), (6, i32::MAX - 1, Some(50)), (i32::MAX, i32::MAX, Some(30))]);
    }

    #[test]
    fn frequent_ranges() {
        let ranges = [range(0, 4, 10, 1.0), range(5, 5, 20, 98.0), range(6, 9, 10, 1.0)];
        assert_eq!(without(&ranges, 1), [range(0, 9, 10, 2.0)]);
        assert_eq!(without(&ranges, 0), ranges[1..]);
        assert_eq!(without(&ranges, 2), ranges[..2]);
        assert!(cost_of_search(&ranges, 100.0) > 1.0);
        assert_eq!(cost_of_search(&ranges[..1], 100.0), 0.0);
    }
}
