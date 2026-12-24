//! The rules of the nodes: what is known of their values (Node::Value), when one is the same
//! as a node that is there (Node::Identity), and which other shape is better (Node::Ideal).
//! From addnode.cpp, subnode.cpp, mulnode.cpp, divnode.cpp, convertnode.cpp, movenode.cpp,
//! cfgnode.cpp and ifnode.cpp of share/opto.

use super::graph::{Graph, NodeId, Op, Test};
use super::loops::counted_range;
use super::types::{Kind, Range, Type};
use crate::compiler::ci::intrinsics::{BitOp, Rounding};

const NONE: NodeId = NodeId::NONE;

/// A range of integers if it has no overflow, or all.
fn range_or_all(num: Kind, lo: i128, hi: i128, widen: u8) -> Type {
    if lo < num.min() as i128 || hi > num.max() as i128 { Type::any(num) } else { Type::range(num, lo as i64, hi as i64, widen) }
}

/// The least number of the form 2^n - 1 that covers `v`, which isn't negative.
fn mask_covering(v: i64) -> i64 { ((1u128 << (64 - v.leading_zeros())) - 1) as i64 }

pub(super) fn integer_math(op: Op, num: Kind, x: Range, y: Range) -> Type {
    let widen = x.widen.max(y.widen);
    let constants = x.constant().zip(y.constant());
    let wide = |r: Range| (r.lo as i128, r.hi as i128);
    let ((x_lo, x_hi), (y_lo, y_hi)) = (wide(x), wide(y));
    let constant = |v: i64| Type::integer(num, num.wrap(v));
    match (op, constants) {
        (Op::Add(_), Some((x, y))) => constant(x.wrapping_add(y)),
        (Op::Add(_), None) => range_or_all(num, x_lo + y_lo, x_hi + y_hi, widen),
        (Op::Sub(_), Some((x, y))) => constant(x.wrapping_sub(y)),
        (Op::Sub(_), None) => range_or_all(num, x_lo - y_hi, x_hi - y_lo, widen),
        (Op::Mul(_), Some((x, y))) => constant(x.wrapping_mul(y)),
        (Op::Mul(_), None) => {
            let corners = [x_lo * y_lo, x_lo * y_hi, x_hi * y_lo, x_hi * y_hi];
            let (lo, hi) = corners.iter().fold((i128::MAX, i128::MIN), |(lo, hi), &c| (lo.min(c), hi.max(c)));
            range_or_all(num, lo, hi, widen)
        }
        (Op::Min(_), _) => Type::range(num, x.lo.min(y.lo), x.hi.min(y.hi), widen),
        (Op::Max(_), _) => Type::range(num, x.lo.max(y.lo), x.hi.max(y.hi), widen),
        (Op::MulHi, Some((x, y))) => constant(((x as i128 * y as i128) >> 64) as i64),
        (Op::And(_), Some((x, y))) => constant(x & y),
        (Op::And(_), None) => match (x.lo >= 0, y.lo >= 0) {
            (true, true) => Type::range(num, 0, x.hi.min(y.hi), widen),
            (true, false) => Type::range(num, 0, x.hi, widen),
            (false, true) => Type::range(num, 0, y.hi, widen),
            (false, false) => Type::any(num),
        },
        (Op::Or(_), Some((x, y))) => constant(x | y),
        (Op::Xor(_), Some((x, y))) => constant(x ^ y),
        (Op::Or(_) | Op::Xor(_), None) if x.lo >= 0 && y.lo >= 0 => Type::range(num, 0, mask_covering(x.hi | y.hi), widen),
        // The count is an int whatever is shifted.
        (Op::Shl(_) | Op::Shr(_) | Op::Ushr(_), _) => {
            let Some(count) = y.constant().map(|c| c as u32 & (num.bits() - 1)) else {
                // MSB of the result as of the operand.
                return match op {
                    Op::Shr(_) if x.lo >= 0 => Type::range(num, 0, x.hi, widen),
                    Op::Shr(_) if x.hi < 0 => Type::range(num, x.lo, -1, widen),
                    Op::Ushr(_) if x.lo >= 0 => Type::range(num, 0, x.hi, widen),
                    _ => Type::any(num),
                };
            };
            match op {
                Op::Shl(_) => match x.constant() {
                    Some(x) => constant(x.wrapping_shl(count)),
                    None => range_or_all(num, x_lo << count, x_hi << count, widen),
                },
                Op::Shr(_) => Type::range(num, x.lo >> count, x.hi >> count, widen),
                _ if count == 0 => Type::range(num, x.lo, x.hi, widen),
                _ => {
                    let shift = |v: i64| ((v as u64 & num.all_bits()) >> count) as i64;
                    if x.lo >= 0 || x.hi < 0 { Type::range(num, shift(x.lo), shift(x.hi), widen) }
                    else { Type::range(num, 0, shift(-1), widen) }
                }
            }
        }
        (Op::Div(_), _) => match y.constant() {
            None | Some(0) => Type::any(num),
            Some(d) => {
                let (a, b) = (x_lo / d as i128, x_hi / d as i128);
                if x_lo == x_hi { constant(a as i64) } else { range_or_all(num, a.min(b), a.max(b), widen) }
            }
        },
        (Op::Rem(_), _) => match (x.constant(), y.constant()) {
            (_, None | Some(0)) => Type::any(num),
            (Some(x), Some(d)) => constant(x.wrapping_rem(d)),
            (None, Some(d)) => {
                let most = (d as i128).abs() - 1;
                let (lo, hi) = (if x.lo >= 0 { 0 } else { (-most).max(x_lo) }, if x.hi <= 0 { 0 } else { most.min(x_hi) });
                Type::range(num, lo as i64, hi as i64, widen)
            }
        },
        _ => Type::any(num),
    }
}

fn float_math(op: Op, num: Kind, x: Type, y: Type) -> Type {
    macro_rules! fold { ($x:expr, $y:expr) => { match op {
        Op::Add(_) => $x + $y, Op::Sub(_) => $x - $y, Op::Mul(_) => $x * $y, Op::Div(_) => $x / $y, Op::Rem(_) => $x % $y,
        _ => return Type::any(num),
    } } }
    match (x, y) {
        (Type::Float(Some(x)), Type::Float(Some(y))) => Type::Float(Some(fold!(f32::from_bits(x), f32::from_bits(y)).to_bits())),
        (Type::Double(Some(x)), Type::Double(Some(y))) => Type::Double(Some(fold!(f64::from_bits(x), f64::from_bits(y)).to_bits())),
        _ => Type::any(num),
    }
}

fn convert(from: Kind, to: Kind, x: Type) -> Type {
    let float = |v: f32| Type::Float(Some(v.to_bits()));
    let double = |v: f64| Type::Double(Some(v.to_bits()));
    match (x, to) {
        (Type::Int(r), Kind::Long) => Type::range(Kind::Long, r.lo, r.hi, r.widen),
        (Type::Long(r), Kind::Int) => match r.constant() {
            Some(v) => Type::int(v as i32),
            None if r.lo >= i32::MIN as i64 && r.hi <= i32::MAX as i64 => Type::range(Kind::Int, r.lo, r.hi, r.widen),
            None => Type::INT,
        },
        (Type::Int(r) | Type::Long(r), Kind::Float | Kind::Double) => match r.constant() {
            Some(v) => match (from, to) {
                (Kind::Int, Kind::Float) => float(v as i32 as f32),
                (_, Kind::Float) => float(v as f32),
                _ => double(v as f64),
            },
            None => Type::any(to),
        },
        (Type::Float(Some(v)), _) => { let v = f32::from_bits(v); match to {
            Kind::Int => Type::int(v as i32), Kind::Long => Type::integer(Kind::Long, v as i64), Kind::Double => double(v as f64), _ => x } }
        (Type::Double(Some(v)), _) => { let v = f64::from_bits(v); match to {
            Kind::Int => Type::int(v as i32), Kind::Long => Type::integer(Kind::Long, v as i64), Kind::Float => float(v as f32), _ => x } }
        _ => Type::any(to),
    }
}

/// CmpINode::sub and CmpUNode::sub, and those of the other types.
/// BoolTest::cc2logical: whether the test holds for all results of a comparison, or for none.
pub(super) fn test_result(test: Test, cc: Type) -> Option<bool> {
    let cc = cc.as_range()?;
    let mut holds = (cc.lo.max(-1)..=cc.hi.min(1)).map(|v| test.holds(v));
    let first = holds.next()?;
    holds.all(|h| h == first).then_some(first)
}
pub(super) fn compare(op: Op, x: Type, y: Type) -> Type {
    let cc = |lo, hi| Type::range(Kind::Int, lo, hi, 0);
    let order = |o: Option<std::cmp::Ordering>| { let v = o.map_or(-1, |o| o as i64); cc(v, v) };
    match (x, y) {
        (Type::Float(Some(x)), Type::Float(Some(y))) => return order(f32::from_bits(x).partial_cmp(&f32::from_bits(y))),
        (Type::Double(Some(x)), Type::Double(Some(y))) => return order(f64::from_bits(x).partial_cmp(&f64::from_bits(y))),
        // CmpPNode::sub: only whether they are the same is asked.
        (Type::Ref(a), Type::Ref(b)) => {
            let is_null = |r: super::types::Reference| !r.can_be_object;
            if is_null(a) && is_null(b) || x.as_object().is_some_and(|o| y.as_object() == Some(o)) { return cc(0, 0); }
            if is_null(a) && !b.can_be_null || is_null(b) && !a.can_be_null { return cc(1, 1); }
        }
        (Type::Raw(Some(x)), Type::Raw(Some(y))) => { let v = (x != y) as i64; return cc(v, v); }
        _ => {}
    }
    let (Some(x), Some(y)) = (x.as_range(), y.as_range()) else { return Type::CC };
    let by = |x_lo: u64, x_hi: u64, y_lo: u64, y_hi: u64| {
        let lo = if x_lo > y_hi { 1 } else if x_lo == y_hi { 0 } else { -1 };
        let hi = if x_hi < y_lo { -1 } else if x_hi == y_lo { 0 } else { 1 };
        cc(lo, hi)
    };
    if let Op::CmpU(num) = op {
        // With both signs it covers 0 and the greatest number.
        let unsigned = |r: Range| {
            let bits = |v: i64| v as u64 & num.all_bits();
            if r.lo < 0 && r.hi >= 0 { (0, bits(-1)) } else { (bits(r.lo), bits(r.hi)) }
        };
        let ((x_lo, x_hi), (y_lo, y_hi)) = (unsigned(x), unsigned(y));
        return by(x_lo, x_hi, y_lo, y_hi);
    }
    // In the order of unsigned numbers.
    let shift = |v: i64| v as u64 ^ 1 << 63;
    by(shift(x.lo), shift(x.hi), shift(y.lo), shift(y.hi))
}

impl Graph {
    /// Node::Value
    pub(super) fn value(&self, n: NodeId) -> Type {
        let node = self.node(n);
        let declared = node.declared;
        let input = |i: usize| self.ty(node.ins[i]);
        let is_reached = |i: usize| self.ty(node.ins[i]) != Type::Top;
        // Of a node without control, or whose control isn't dead.
        let operands_exist = || node.ins.iter().enumerate().all(|(i, &x)| (i == 0 && !x.is_some()) || self.ty(x) != Type::Top);
        match node.op {
            Op::Dead => Type::Top,
            Op::Root | Op::Start | Op::Param(_) | Op::Con | Op::ParsePredicate => declared,
            Op::Region => if (1..node.ins.len()).any(is_reached) { Type::Control } else { Type::Top },
            // Nothing jumps back that hasn't entered.
            Op::Loop => if is_reached(1) { Type::Control } else { Type::Top },
            Op::Phi => {
                let region = node.ins[0];
                if self.ty(region) == Type::Top { return Type::Top; }
                // What was known of it stays true, also if the loop isn't seen to count any more.
                let known = if self.is_complete { node.ty.join(declared) } else { declared };
                if let Some(range) = counted_range(self, n) { return range.join(known).narrow(node.ty); }
                let paths = &self.node(region).ins;
                (1..node.ins.len()).filter(|&i| self.ty(paths[i]) != Type::Top).fold(Type::Top, |t, i| t.meet(input(i)))
                    .join(known).narrow(node.ty)
            }
            Op::If => match (is_reached(0), input(1)) {
                (false, _) | (_, Type::Top) => Type::Top,
                (_, t) => match t.as_integer() { Some(v) => Type::Paths([v == 0, v != 0]), None => Type::Paths([true, true]) },
            },
            Op::IfProj(which) => match input(0) { Type::Paths(paths) if paths[which as usize] => Type::Control, _ => Type::Top },
            Op::Return | Op::Trap | Op::SafePoint | Op::Call | Op::MemBar { .. } => if is_reached(0) { Type::Control } else { Type::Top },
            Op::Proj(out) => self.projection_value(n, out),
            Op::CaughtException => if is_reached(0) { declared } else { Type::Top },
            // Those without a base or a state of their own have an input that is none.
            Op::Load(..) | Op::Store(..) | Op::MergeMem => if node.ins.iter().any(|&i| i.is_some() && self.ty(i) == Type::Top) { Type::Top } else { declared },
            _ if !operands_exist() => Type::Top,
            Op::Vector(_) => declared,
            Op::LoadKlass | Op::LoadSuper(_) | Op::ArrayLength | Op::IsInstance => self.memory_value(n),
            Op::Sub(num) if num.is_integer() && node.ins[1] == node.ins[2] => Type::integer(num, 0),
            Op::Xor(num) if node.ins[1] == node.ins[2] => Type::integer(num, 0),
            Op::Cmp(num) | Op::CmpU(num) if !num.is_float() && node.ins[1] == node.ins[2] => Type::int(0),
            Op::Add(num) | Op::Sub(num) | Op::Mul(num) | Op::Div(num) | Op::Rem(num) if !num.is_integer() => float_math(node.op, num, input(1), input(2)),
            Op::Add(num) | Op::Sub(num) | Op::Mul(num) | Op::Div(num) | Op::Rem(num) | Op::And(num) | Op::Or(num) | Op::Xor(num)
            | Op::Shl(num) | Op::Shr(num) | Op::Ushr(num) => self.integer_value(node.op, num, input(1), input(2)),
            Op::MulHi => self.integer_value(node.op, Kind::Long, input(1), input(2)),
            Op::Min(num) | Op::Max(num) => self.integer_value(node.op, num, input(1), input(2)),
            Op::Abs(num) => match input(1) {
                Type::Float(Some(v)) => Type::Float(Some(v & !(1 << 31))),
                Type::Double(Some(v)) => Type::Double(Some(v & !(1 << 63))),
                t => t.as_range().map_or(Type::any(num), |r| match r.constant() {
                    Some(v) => Type::integer(num, num.wrap(v.wrapping_abs())),
                    None if r.lo >= 0 => t,
                    // That of the least number is itself.
                    None if r.lo > num.min() => Type::range(num, 0, r.hi.max(-r.lo), r.widen),
                    None => Type::any(num),
                }),
            },
            Op::Bits(op, num) => self.constant(node.ins[1]).map_or(declared, |v| match (op, num) {
                (BitOp::LeadingZeros, Kind::Int) => Type::int((v as i32).leading_zeros() as i32),
                (BitOp::LeadingZeros, _) => Type::int(v.leading_zeros() as i32),
                (BitOp::TrailingZeros, Kind::Int) => Type::int((v as i32).trailing_zeros() as i32),
                (BitOp::TrailingZeros, _) => Type::int(v.trailing_zeros() as i32),
                (BitOp::Count, Kind::Int) => Type::int((v as i32).count_ones() as i32),
                (BitOp::Count, _) => Type::int(v.count_ones() as i32),
                (BitOp::ReverseBytes, Kind::Int) => Type::int((v as i32).swap_bytes()),
                (BitOp::ReverseBytes, _) => Type::integer(num, v.swap_bytes()),
            }),
            Op::Round(mode) => match input(1) {
                Type::Double(Some(x)) => {
                    let x = f64::from_bits(x);
                    Type::Double(Some(match mode { Rounding::Nearest => x.round_ties_even(), Rounding::Floor => x.floor(), Rounding::Ceil => x.ceil() }.to_bits()))
                }
                _ => declared,
            },
            Op::Neg(num) => match input(1) {
                Type::Float(Some(v)) => Type::Float(Some(v ^ 1 << 31)),
                Type::Double(Some(v)) => Type::Double(Some(v ^ 1 << 63)),
                _ => Type::any(num),
            },
            // The range of an index is what its check allows. Where that always fails, only the check
            // says that this isn't reached.
            Op::Convert(from, to) => match convert(from, to, input(1)) { Type::Top => Type::Top, t => match t.join(declared) { Type::Top => declared, t => t } },
            Op::Sqrt => match input(1) {
                Type::Top => Type::Top,
                Type::Double(Some(x)) => Type::Double(Some(f64::from_bits(x).sqrt().to_bits())),
                _ => declared,
            },
            Op::Move(_, to) => match input(1) {
                Type::Top => Type::Top,
                x => x.constant_bits().map_or(declared, |bits| Type::of_bits(to, bits)),
            },
            Op::Math(_) => if node.ins[1..].iter().any(|&i| self.ty(i) == Type::Top) { Type::Top } else { declared },
            Op::Thread | Op::ScalarObject => declared,
            Op::Cmp(_) | Op::CmpU(_) => compare(node.op, input(1), input(2)),
            Op::Bool(test) => test_result(test, input(1)).map_or(Type::BOOL, |holds| Type::int(holds as i32)),
            Op::CMove(_) => match self.constant(node.ins[1]) {
                Some(v) => input(if v == 0 { 2 } else { 3 }),
                None => input(2).meet(input(3)).join(declared),
            },
            Op::Cast(_) => input(1).join(declared),
        }
    }
    fn integer_value(&self, op: Op, num: Kind, x: Type, y: Type) -> Type {
        match (x.as_range(), y.as_range()) { (Some(x), Some(y)) => integer_math(op, num, x, y), _ => Type::any(num) }
    }

    /// Node::Identity: `n` itself if there is none.
    pub(super) fn identity(&self, n: NodeId) -> NodeId {
        let node = self.node(n);
        let is = |i: usize, v: i64| self.constant(node.ins[i]) == Some(v);
        let (x, y) = (self.input(n, 1), self.input(n, 2));
        match node.op {
            Op::Phi => self.only_input(n, false).unwrap_or(n),
            Op::Load(cell, _) => self.identity_load(n, cell),
            Op::Store(cell, alias) => self.identity_store(n, cell, alias),
            Op::ArrayLength => self.allocated_length(x).or_else(|| self.merged_length(x)).unwrap_or(n),
            Op::MergeMem if node.ins.len() == 2 => x,
            Op::IfProj(which) => match self.ty(node.ins[0]) {
                // The other way is never taken.
                Type::Paths(paths) if paths[which as usize] && !paths[!which as usize] => self.input(node.ins[0], 0),
                _ => n,
            },
            Op::Add(num) | Op::Sub(num) | Op::Or(num) | Op::Xor(num) if num.is_integer() && is(2, 0) => x,
            Op::Shl(num) | Op::Shr(num) | Op::Ushr(num) if self.constant(y).is_some_and(|c| c as u32 & (num.bits() - 1) == 0) => x,
            // (x - y) + y, and x + (y - x)
            Op::Add(num) if num.is_integer() && self.op(x) == Op::Sub(num) && self.input(x, 2) == y => self.input(x, 1),
            Op::Add(num) if num.is_integer() && self.op(y) == Op::Sub(num) && self.input(y, 2) == x => self.input(y, 1),
            // (x + y) - y
            Op::Sub(num) if num.is_integer() && self.op(x) == Op::Add(num) && self.input(x, 2) == y => self.input(x, 1),
            Op::Sub(num) if num.is_integer() && self.op(x) == Op::Add(num) && self.input(x, 1) == y => self.input(x, 2),
            // 0 - (0 - x)
            Op::Sub(num) if num.is_integer() && is(1, 0) && self.op(y) == Op::Sub(num) && self.constant(self.input(y, 1)) == Some(0) => self.input(y, 2),
            Op::Mul(num) | Op::Div(num) if num.is_integer() && is(2, 1) => x,
            Op::And(num) | Op::Or(num) if x == y && num.is_integer() => x,
            Op::And(_) => match (self.ty(x).as_range(), self.constant(y)) {
                // The mask leaves all bits that can be set.
                (_, Some(-1)) => x,
                (Some(r), Some(mask)) if r.lo >= 0 && mask > 0 && mask_covering(r.hi) & !mask == 0 => x,
                _ => n,
            },
            // (x << c) >> c of a value that is narrow enough.
            Op::Shr(num) if self.op(x) == Op::Shl(num) && self.input(x, 2) == y => {
                let (Some(c), from) = (self.constant(y), self.input(x, 1)) else { return n };
                let c = c as u32 & (num.bits() - 1);
                match self.ty(from).as_range() { Some(r) if r.lo >= num.min() >> c && r.hi <= num.max() >> c => from, _ => n }
            }
            Op::Neg(num) if self.op(x) == Op::Neg(num) => self.input(x, 1),
            Op::Min(_) | Op::Max(_) if x == y => x,
            // Those that lose nothing, and back. A float in a double isn't one with less precision.
            Op::Convert(Kind::Long, Kind::Int) if self.op(x) == Op::Convert(Kind::Int, Kind::Long) => self.input(x, 1),
            Op::Convert(Kind::Double, Kind::Float) if self.op(x) == Op::Convert(Kind::Float, Kind::Double) => self.input(x, 1),
            Op::Convert(Kind::Double, Kind::Int) if self.op(x) == Op::Convert(Kind::Int, Kind::Double) => self.input(x, 1),
            Op::CMove(_) if y == node.ins[3] => y,
            Op::Cast(_) if self.ty(x).is_within(node.declared) => x,
            // Of a value that is 0 or 1 already.
            Op::Bool(Test::Ne) if self.op(x) == Op::Cmp(Kind::Int) && self.constant(self.input(x, 2)) == Some(0)
                && self.ty(self.input(x, 1)).is_within(Type::BOOL) => self.input(x, 1),
            _ => n,
        }
    }

    /// The length of an array that comes from several paths, if each of them has its length already.
    fn merged_length(&self, array: NodeId) -> Option<NodeId> {
        if self.op(array) != Op::Phi { return None; }
        let is_length_of = |length: NodeId, array: NodeId| self.op(length) == Op::ArrayLength && self.uncast(self.input(length, 1)) == self.uncast(array);
        let arrays = &self.node(array).ins;
        self.outs(arrays[0]).iter().copied().find(|&phi| {
            self.op(phi) == Op::Phi && self.node(phi).ins[1..].iter().zip(&arrays[1..]).all(|(&length, &array)| is_length_of(length, array))
        })
    }

    /// PhiNode::unique_input, of the paths that are reached.
    fn only_input(&self, phi: NodeId, is_uncast: bool) -> Option<NodeId> {
        let ins = &self.node(phi).ins;
        let mut only = None;
        for i in 1..ins.len() {
            let v = if is_uncast { self.uncast(ins[i]) } else { ins[i] };
            if self.ty(self.input(ins[0], i)) == Type::Top || v == phi || self.ty(v) == Type::Top {
                // The whole loop will be dead soon. Until then its values can't be made of each
                // other alone (the dead loop check of PhiNode::Ideal).
                if i == 1 && self.op(ins[0]) == Op::Loop { return None; }
                continue;
            }
            if *only.get_or_insert(v) != v { return None; }
        }
        only
    }

    /// PhiNode::Ideal: one value of which the paths know different things, as in a loop that checks
    /// a value from before it.
    fn uncast_phi(&mut self, phi: NodeId) -> Option<NodeId> {
        self.node(phi).declared.kind()?;
        let only = self.only_input(phi, true)?;
        let (region, ty) = (self.input(phi, 0), self.ty(phi));
        if self.ty(only).is_within(ty) { return Some(only); }
        Some(self.make(Op::Cast(ty.kind()?), &[region, only], ty))
    }

    /// Node::Ideal: a better node, or `n` itself if it was changed in place.
    pub(super) fn ideal(&mut self, n: NodeId) -> Option<NodeId> {
        let op = self.op(n);
        if op.commutes() && self.order_operands(n) { return Some(n); }
        match op {
            Op::Root => self.ideal_root(n),
            Op::Region | Op::Loop => self.ideal_region(n),
            Op::Phi => self.ideal_memory_phi(n).or_else(|| self.uncast_phi(n)),
            Op::If => self.fold_compares(n).or_else(|| self.split_if(n)),
            Op::Load(cell, alias) => self.ideal_load(n, cell, alias),
            Op::Store(cell, alias) => self.ideal_store(n, cell, alias),
            Op::MergeMem => self.ideal_merge(n),
            Op::Add(num) if num.is_integer() => self.ideal_add(n, num),
            Op::Sub(num) if num.is_integer() => self.ideal_sub(n, num),
            Op::Mul(num) if num.is_integer() => self.ideal_mul(n, num),
            Op::And(num) => self.ideal_and(n, num).or_else(|| self.flatten(n)),
            Op::Or(num) | Op::Xor(num) if num.is_integer() => self.flatten(n),
            Op::Shl(num) => self.ideal_shl(n, num),
            Op::Shr(num) => self.ideal_shr(n, num),
            Op::Ushr(num) => self.ideal_ushr(n, num),
            Op::Div(num) if num.is_integer() => self.ideal_div(n, num),
            Op::Rem(num) if num.is_integer() => self.ideal_rem(n, num),
            Op::Div(num) => self.ideal_float_div(n, num),
            Op::Convert(Kind::Long, Kind::Int) => self.ideal_l2i(n),
            Op::Convert(Kind::Int, Kind::Long) => self.ideal_i2l(n),
            Op::Bool(test) => self.ideal_bool(n, test),
            Op::CMove(num) => self.ideal_cmove(n, num),
            Op::IsInstance => self.expand_subtype_check(n),
            _ => None,
        }
    }

    /// CMoveNode::Ideal: constants to the right, and Ideal_minmax.
    fn ideal_cmove(&mut self, n: NodeId, num: Kind) -> Option<NodeId> {
        let &[_, condition, no, yes] = &self.node(n).ins[..] else { return None };
        let Op::Bool(test) = self.op(condition) else { return None };
        let cmp = self.input(condition, 1);
        if self.is_constant(no) && !self.is_constant(yes) {
            let negated = self.make(Op::Bool(test.negate()), &[NONE, cmp], Type::BOOL);
            return Some(self.make(Op::CMove(num), &[NONE, negated, yes, no], self.node(n).declared));
        }
        if self.op(cmp) != Op::Cmp(num) || !num.is_integer() { return None; }
        let (less, other) = match test { Test::Lt | Test::Le => (yes, no), Test::Ge | Test::Gt => (no, yes), _ => return None };
        let (x, y) = (self.input(cmp, 1), self.input(cmp, 2));
        let op = if (x, y) == (less, other) { Op::Min(num) } else if (x, y) == (other, less) { Op::Max(num) } else { return None };
        Some(self.math(op, num, &[x, y]))
    }

    /// Without the ends that nothing reaches.
    fn ideal_root(&mut self, n: NodeId) -> Option<NodeId> {
        let dead = (0..self.node(n).ins.len()).rev().filter(|&i| self.ty(self.input(n, i)) == Type::Top).collect::<Vec<_>>();
        for &i in &dead { self.delete_input(n, i); }
        None
    }

    /// commute: constants to the right, and otherwise by age, so that equal nodes are found.
    fn order_operands(&mut self, n: NodeId) -> bool {
        let (x, y) = (self.input(n, 1), self.input(n, 2));
        if self.ty(y).is_constant() { return false; }
        // The increment of a loop has the phi on the left.
        let is_increment = |phi: NodeId| self.op(phi) == Op::Phi && self.op(self.input(phi, 0)) == Op::Loop && self.input(phi, 2) == n;
        if self.ty(x).is_constant() || (!is_increment(x) && (is_increment(y) || x > y)) {
            self.forget(n);
            self.swap_operands(n);
            return true;
        }
        false
    }

    fn is_constant(&self, n: NodeId) -> bool { self.ty(n).is_constant() }

    /// AddNode::Ideal: (x + 1) + 2 becomes x + 3, and constants move to the outside.
    fn flatten(&mut self, n: NodeId) -> Option<NodeId> {
        let op = self.op(n);
        let declared = self.node(n).declared;
        let (x, y) = (self.input(n, 1), self.input(n, 2));
        let is_phi_of_loop = |g: &Graph, v: NodeId| g.op(v) == Op::Phi && g.op(g.input(v, 0)) == Op::Loop;
        if self.op(x) == op && self.is_constant(self.input(x, 2)) && x != n {
            let (a, c) = (self.input(x, 1), self.input(x, 2));
            if a == x || a == n { return None; }
            if self.is_constant(y) {
                let folded = self.make(op, &[NONE, c, y], declared);
                return Some(self.make(op, &[NONE, a, folded], declared));
            }
            if !is_phi_of_loop(self, a) {
                let inner = self.make(op, &[NONE, a, y], declared);
                return Some(self.make(op, &[NONE, inner, c], declared));
            }
        }
        if self.op(y) == op && self.is_constant(self.input(y, 2)) && !self.is_constant(x) && y != n {
            let (a, c) = (self.input(y, 1), self.input(y, 2));
            if a == y || a == n || is_phi_of_loop(self, a) { return None; }
            let inner = self.make(op, &[NONE, x, a], declared);
            return Some(self.make(op, &[NONE, inner, c], declared));
        }
        None
    }

    /// AddNode::IdealIL
    fn ideal_add(&mut self, n: NodeId, num: Kind) -> Option<NodeId> {
        let (x, y) = (self.input(n, 1), self.input(n, 2));
        let (add, sub) = (Op::Add(num), Op::Sub(num));
        for (s, other) in [(x, y), (y, x)] {
            if self.op(s) != sub { continue; }
            let (a, b) = (self.input(s, 1), self.input(s, 2));
            if a == n || b == n { return None; }
            // (con - b) + other
            if self.is_constant(a) {
                if self.is_constant(other) {
                    let c = self.math(add, num, &[a, other]);
                    return Some(self.math(sub, num, &[c, b]));
                }
                let d = self.math(sub, num, &[other, b]);
                return Some(self.math(add, num, &[d, a]));
            }
            if self.op(other) == add {
                // (a - b) + (b + c)
                let (c, d) = (self.input(other, 1), self.input(other, 2));
                if b == c { return Some(self.math(add, num, &[a, d])); }
                if b == d { return Some(self.math(add, num, &[a, c])); }
            }
        }
        // a*b + a*c
        if let Some((common, b, c)) = self.common_factor(x, y, num) {
            let sum = self.math(add, num, &[b, c]);
            return Some(self.math(Op::Mul(num), num, &[common, sum]));
        }
        self.flatten(n)
    }

    /// Of two products.
    fn common_factor(&self, x: NodeId, y: NodeId, num: Kind) -> Option<(NodeId, NodeId, NodeId)> {
        if self.op(x) != Op::Mul(num) || self.op(y) != Op::Mul(num) { return None; }
        let (a, b, c, d) = (self.input(x, 1), self.input(x, 2), self.input(y, 1), self.input(y, 2));
        if a == c { Some((a, b, d)) } else if b == c { Some((b, a, d)) } else if b == d { Some((b, a, c)) } else if a == d { Some((a, b, c)) } else { None }
    }

    /// SubINode::Ideal and SubLNode::Ideal
    fn ideal_sub(&mut self, n: NodeId, num: Kind) -> Option<NodeId> {
        let (x, y) = (self.input(n, 1), self.input(n, 2));
        let (add, sub) = (Op::Add(num), Op::Sub(num));
        if x == n || y == n { return None; }
        if let Some(c) = self.constant(y) {
            let minus = self.integer(num, c.wrapping_neg());
            return Some(self.math(add, num, &[x, minus]));
        }
        let is_zero = self.constant(x) == Some(0);
        // Not if the increment of a loop would be taken apart (ok_to_convert).
        let is_increment = |g: &Graph, v: NodeId| { let a = g.input(v, 1); g.op(a) == Op::Phi && g.op(g.input(a, 0)) == Op::Loop };
        let is_loop_value = |g: &Graph, v: NodeId| g.op(v) == Op::Phi && g.op(g.input(v, 0)) == Op::Loop;
        if self.op(x) == add && self.is_constant(self.input(x, 2)) && !is_increment(self, x) && !is_loop_value(self, y) {
            let (a, c) = (self.input(x, 1), self.input(x, 2));
            let d = self.math(sub, num, &[a, y]);
            return Some(self.math(add, num, &[d, c]));
        }
        if self.op(y) == add {
            let (a, b) = (self.input(y, 1), self.input(y, 2));
            if let (Some(c), true) = (self.constant(b), !is_increment(self, y) && !is_loop_value(self, x)) {
                if let Some(k) = self.constant(x) {
                    let k = self.integer(num, k.wrapping_sub(c));
                    return Some(self.math(sub, num, &[k, a]));
                }
                let (d, minus) = (self.math(sub, num, &[x, a]), self.integer(num, c.wrapping_neg()));
                return Some(self.math(add, num, &[d, minus]));
            }
            let zero = self.integer(num, 0);
            if x == a { return Some(self.math(sub, num, &[zero, b])); }
            if x == b { return Some(self.math(sub, num, &[zero, a])); }
            if self.op(x) == add {
                let (c, d) = (self.input(x, 1), self.input(x, 2));
                for (same, rest) in [(c, d), (d, c)] {
                    if same == a { return Some(self.math(sub, num, &[rest, b])); }
                    if same == b { return Some(self.math(sub, num, &[rest, a])); }
                }
            }
        }
        if self.op(y) == sub {
            let (a, b) = (self.input(y, 1), self.input(y, 2));
            if is_zero && self.constant(a) != Some(0) { return Some(self.math(sub, num, &[b, a])); }
            if !is_zero && self.has_one_user(y) && a != n && b != n {
                let sum = self.math(add, num, &[x, b]);
                return Some(self.math(sub, num, &[sum, a]));
            }
        }
        if let Some((common, b, c)) = self.common_factor(x, y, num) {
            let d = self.math(sub, num, &[b, c]);
            return Some(self.math(Op::Mul(num), num, &[common, d]));
        }
        // 0 - (a >> 31) is a >>> 31
        if is_zero && self.op(y) == Op::Shr(num) && self.constant(self.input(y, 2)) == Some(num.bits() as i64 - 1) {
            let (a, count) = (self.input(y, 1), self.input(y, 2));
            return Some(self.math(Op::Ushr(num), num, &[a, count]));
        }
        None
    }

    /// MulINode::Ideal and MulLNode::Ideal: by a constant with one or two bits, or 2^n - 1.
    fn ideal_mul(&mut self, n: NodeId, num: Kind) -> Option<NodeId> {
        let (x, y) = (self.input(n, 1), self.input(n, 2));
        // (a - b) * con with a constant a, and (a << c) * con
        let Some(c) = self.constant(y) else { return self.flatten(n) };
        if c == 0 || c == 1 { return None; }
        let by = |g: &mut Graph, count: u32| { let count = g.int(count as i32); g.math(Op::Shl(num), num, &[x, count]) };
        let size = c.unsigned_abs();
        let bits = size & size.wrapping_neg();
        let product = if bits == size {
            by(self, size.trailing_zeros())
        } else if (size - bits).is_power_of_two() {
            let (low, high) = (by(self, bits.trailing_zeros()), by(self, (size - bits).trailing_zeros()));
            self.math(Op::Add(num), num, &[low, high])
        } else if size.wrapping_add(1).is_power_of_two() {
            let high = by(self, (size + 1).trailing_zeros());
            self.math(Op::Sub(num), num, &[high, x])
        } else {
            return self.flatten(n);
        };
        if c >= 0 || bits == size && num.wrap(size as i64) == c { return Some(product); }
        let zero = self.integer(num, 0);
        Some(self.math(Op::Sub(num), num, &[zero, product]))
    }

    /// AndINode::Ideal and AndLNode::Ideal
    fn ideal_and(&mut self, n: NodeId, num: Kind) -> Option<NodeId> {
        let x = self.input(n, 1);
        let mask = self.constant(self.input(n, 2))?;
        if let Op::Shr(_) = self.op(x) {
            // The bits that come in from the left don't matter if the mask is 0 there.
            let count = self.constant(self.input(x, 2))? as u32 & (num.bits() - 1);
            let shifted_in = num.wrap(!(num.all_bits() >> count) as i64);
            if count > 0 && mask & shifted_in == 0 {
                let (a, by) = (self.input(x, 1), self.input(x, 2));
                let shift = self.math(Op::Ushr(num), num, &[a, by]);
                let mask = self.input(n, 2);
                return Some(self.math(Op::And(num), num, &[shift, mask]));
            }
        }
        if let Some(load) = self.unsigned_load(x, mask) {
            let mask = self.input(n, 2);
            return Some(self.math(Op::And(num), num, &[load, mask]));
        }
        None
    }

    /// The count of a shift, if it is known.
    fn shift_count(&self, shift: NodeId, num: Kind) -> Option<u32> { Some(self.constant(self.input(shift, 2))? as u32 & (num.bits() - 1)) }

    fn ideal_shl(&mut self, n: NodeId, num: Kind) -> Option<NodeId> {
        let count = self.shift_count(n, num).filter(|&c| c > 0)?;
        let x = self.input(n, 1);
        // Not what narrows a value: that has rules of its own.
        if self.op(x) == Op::Add(num) && self.constant(self.input(x, 2)).is_some() && count < num.bits() / 2 {
            let (a, c) = (self.input(x, 1), self.constant(self.input(x, 2))?);
            let by = self.input(n, 2);
            let shifted = self.math(Op::Shl(num), num, &[a, by]);
            let c = self.integer(num, c.wrapping_shl(count));
            return Some(self.math(Op::Add(num), num, &[shifted, c]));
        }
        if let Op::Shr(_) | Op::Ushr(_) = self.op(x) {
            // (x >> c) << c clears bits.
            if self.shift_count(x, num) == Some(count) {
                let (a, mask) = (self.input(x, 1), self.integer(num, -1i64 << count));
                return Some(self.math(Op::And(num), num, &[a, mask]));
            }
        }
        if self.op(x) == Op::Shl(num) {
            let (inner, a) = (self.shift_count(x, num)?, self.input(x, 1));
            if inner + count >= num.bits() { return Some(self.integer(num, 0)); }
            let by = self.int((inner + count) as i32);
            return Some(self.math(Op::Shl(num), num, &[a, by]));
        }
        // (x & mask) << c where the shift drops the bits that the mask clears.
        if self.op(x) == Op::And(num) {
            let mask = self.constant(self.input(x, 2))?;
            let kept = num.wrap((num.all_bits() >> count) as i64);
            if mask & kept == kept {
                let (a, by) = (self.input(x, 1), self.input(n, 2));
                return Some(self.math(Op::Shl(num), num, &[a, by]));
            }
        }
        None
    }

    fn ideal_shr(&mut self, n: NodeId, num: Kind) -> Option<NodeId> {
        let count = self.shift_count(n, num).filter(|&c| c > 0)?;
        let x = self.input(n, 1);
        if self.op(x) == Op::Shr(num) {
            let (inner, a) = (self.shift_count(x, num)?, self.input(x, 1));
            let by = self.int((inner + count).min(num.bits() - 1) as i32);
            return Some(self.math(Op::Shr(num), num, &[a, by]));
        }
        // (x & mask) >> c, but not if the mask makes it an unsigned number.
        if self.op(x) == Op::And(num) {
            let mask = self.constant(self.input(x, 2)).filter(|&m| m < 0)?;
            let (a, by) = (self.input(x, 1), self.input(n, 2));
            let shift = self.math(Op::Shr(num), num, &[a, by]);
            let mask = self.integer(num, mask >> count);
            return Some(self.math(Op::And(num), num, &[shift, mask]));
        }
        None
    }

    fn ideal_ushr(&mut self, n: NodeId, num: Kind) -> Option<NodeId> {
        let count = self.shift_count(n, num).filter(|&c| c > 0)?;
        let x = self.input(n, 1);
        let unsigned = |v: i64| v as u64 & num.all_bits();
        match self.op(x) {
            Op::Ushr(_) => {
                let (inner, a) = (self.shift_count(x, num)?, self.input(x, 1));
                if inner + count >= num.bits() { return Some(self.integer(num, 0)); }
                let by = self.int((inner + count) as i32);
                Some(self.math(Op::Ushr(num), num, &[a, by]))
            }
            Op::And(_) => {
                let mask = self.constant(self.input(x, 2))?;
                let (a, by) = (self.input(x, 1), self.input(n, 2));
                let shift = self.math(Op::Ushr(num), num, &[a, by]);
                let mask = self.integer(num, (unsigned(mask) >> count) as i64);
                Some(self.math(Op::And(num), num, &[shift, mask]))
            }
            // (x << c) >>> c is a mask.
            Op::Shl(_) if self.shift_count(x, num) == Some(count) => {
                let (a, mask) = (self.input(x, 1), self.integer(num, (unsigned(-1) >> count) as i64));
                Some(self.math(Op::And(num), num, &[a, mask]))
            }
            // Only the sign is left.
            Op::Shr(_) if count == num.bits() - 1 => {
                let (a, by) = (self.input(x, 1), self.input(n, 2));
                Some(self.math(Op::Ushr(num), num, &[a, by]))
            }
            _ => None,
        }
    }

    /// DivINode::Ideal and DivLNode::Ideal
    fn ideal_div(&mut self, n: NodeId, num: Kind) -> Option<NodeId> {
        let d = self.constant(self.input(n, 2)).filter(|&d| d != 0 && d != 1)?;
        if d == num.min() {
            // Only this number has a quotient other than 0.
            let (x, y) = (self.input(n, 1), self.input(n, 2));
            let cmp = self.make(Op::Cmp(num), &[NONE, x, y], Type::CC);
            return Some(self.make(Op::Bool(Test::Eq), &[NONE, cmp], Type::BOOL)).map(|is| self.widen_int(is, num));
        }
        let x = self.input(n, 1);
        Some(self.divide_by(x, d, num))
    }
    fn widen_int(&mut self, v: NodeId, num: Kind) -> NodeId {
        if num == Kind::Int { v } else { self.math(Op::Convert(Kind::Int, num), num, &[v]) }
    }

    /// Add 2^shift - 1 to negative numbers, so that a shift rounds towards zero.
    fn round_for_shift(&mut self, x: NodeId, shift: u32, num: Kind) -> NodeId {
        if self.ty(x).as_range().is_some_and(|r| r.lo >= 0) { return x; }
        let (all, rest) = (self.int(num.bits() as i32 - 1), self.int((num.bits() - shift) as i32));
        let sign = self.math(Op::Shr(num), num, &[x, all]);
        let round = self.math(Op::Ushr(num), num, &[sign, rest]);
        self.math(Op::Add(num), num, &[x, round])
    }

    /// transform_int_divide and transform_long_divide. `d` isn't 0, 1 or the least number.
    fn divide_by(&mut self, x: NodeId, d: i64, num: Kind) -> NodeId {
        let size = d.unsigned_abs();
        let zero = self.integer(num, 0);
        let (shr, sub, add) = (Op::Shr(num), Op::Sub(num), Op::Add(num));
        if size.is_power_of_two() {
            let shift = size.trailing_zeros();
            let mut q = x;
            if shift > 0 {
                let (rounded, by) = (self.round_for_shift(x, shift, num), self.int(shift as i32));
                q = self.math(shr, num, &[rounded, by]);
            }
            return if d < 0 { self.math(sub, num, &[zero, q]) } else { q };
        }
        let (magic, shift) = magic_divide_constants(size, num.bits());
        // The upper half of the product.
        let high = if num == Kind::Int {
            let (wide, m, by) = (self.widen_int(x, Kind::Long), self.integer(Kind::Long, magic), self.int(32));
            let product = self.math(Op::Mul(Kind::Long), Kind::Long, &[wide, m]);
            let half = self.math(Op::Shr(Kind::Long), Kind::Long, &[product, by]);
            self.math(Op::Convert(Kind::Long, Kind::Int), Kind::Int, &[half])
        } else {
            let m = self.integer(Kind::Long, magic);
            self.math(Op::MulHi, Kind::Long, &[x, m])
        };
        // The factor is 2^bits more than its signed value.
        let high = if magic < 0 { self.math(add, num, &[x, high]) } else { high };
        let (by, all) = (self.int(shift as i32), self.int(num.bits() as i32 - 1));
        let quotient = self.math(shr, num, &[high, by]);
        let sign = self.math(shr, num, &[x, all]);
        if d < 0 { self.math(sub, num, &[sign, quotient]) } else { self.math(sub, num, &[quotient, sign]) }
    }

    /// ModINode::Ideal and ModLNode::Ideal
    fn ideal_rem(&mut self, n: NodeId, num: Kind) -> Option<NodeId> {
        let (x, d) = (self.input(n, 1), self.constant(self.input(n, 2)).filter(|&d| d != 0)?);
        if d == 1 || d == -1 { return Some(self.integer(num, 0)); }
        let size = d.unsigned_abs();
        if size.is_power_of_two() && d != num.min() {
            let is_positive = self.ty(x).as_range().is_some_and(|r| r.lo >= 0);
            let mask = self.integer(num, size as i64 - 1);
            if is_positive { return Some(self.math(Op::And(num), num, &[x, mask])); }
            let rounded = self.round_for_shift(x, size.trailing_zeros(), num);
            let mask = self.integer(num, -(size as i64));
            let multiple = self.math(Op::And(num), num, &[rounded, mask]);
            return Some(self.math(Op::Sub(num), num, &[x, multiple]));
        }
        if d == num.min() { return None; }
        // The sign of the divisor doesn't matter.
        let quotient = self.divide_by(x, size as i64, num);
        let d = self.integer(num, size as i64);
        let multiple = self.math(Op::Mul(num), num, &[quotient, d]);
        Some(self.math(Op::Sub(num), num, &[x, multiple]))
    }

    /// DivFNode::Ideal and DivDNode::Ideal: by a power of two, whose reciprocal is exact.
    fn ideal_float_div(&mut self, n: NodeId, num: Kind) -> Option<NodeId> {
        let reciprocal = match self.ty(self.input(n, 2)) {
            Type::Float(Some(v)) => {
                let (v, r) = (f32::from_bits(v), 1.0 / f32::from_bits(v));
                (v.is_normal() && v.to_bits() & 0x7fffff == 0 && r.is_normal()).then(|| Type::Float(Some(r.to_bits())))
            }
            Type::Double(Some(v)) => {
                let (v, r) = (f64::from_bits(v), 1.0 / f64::from_bits(v));
                (v.is_normal() && v.to_bits() & 0xfffffffffffff == 0 && r.is_normal()).then(|| Type::Double(Some(r.to_bits())))
            }
            _ => None,
        }?;
        let (x, r) = (self.input(n, 1), self.con(reciprocal));
        Some(self.math(Op::Mul(num), num, &[x, r]))
    }

    /// ConvL2INode::Ideal: the upper half of the operands doesn't matter.
    fn ideal_l2i(&mut self, n: NodeId) -> Option<NodeId> {
        let x = self.input(n, 1);
        let narrow = |g: &mut Graph, v: NodeId| g.math(Op::Convert(Kind::Long, Kind::Int), Kind::Int, &[v]);
        let op = match self.op(x) {
            Op::Add(_) => Op::Add(Kind::Int),
            Op::And(_) if self.is_constant(self.input(x, 2)) => Op::And(Kind::Int),
            _ => return None,
        };
        // Not if the sum is needed anyway.
        if !self.has_one_user(x) { return None; }
        let (a, b) = (self.input(x, 1), self.input(x, 2));
        let (a, b) = (narrow(self, a), narrow(self, b));
        Some(self.math(op, Kind::Int, &[a, b]))
    }

    /// ConvI2LNode::Ideal: of a sum, the sum of longs, which addresses take in, and those of
    /// neighbours have a common part (Compile::push_thru_add).
    fn ideal_i2l(&mut self, n: NodeId) -> Option<NodeId> {
        self.widen_sum(n).or_else(|| self.widen_range(n))
    }
    /// ConvI2LNode::Value: past the loops, only whether it is negative is kept of what is known of
    /// the result besides its operand, so that those of the same int are one.
    fn widen_range(&mut self, n: NodeId) -> Option<NodeId> {
        if !self.is_past_loops { return None; }
        let (from, known) = (self.ty(self.input(n, 1)).as_range()?, self.ty(n).as_range()?);
        let (min, max) = (i32::MIN as i64, i32::MAX as i64);
        let (lo, hi) = if known.lo >= 0 { (0, max) } else if known.hi < 0 { (min, -1) } else { (min, max) };
        let (lo, hi) = (from.lo.max(lo), from.hi.min(hi));
        // It can't get here.
        if lo > hi { return None; }
        let ty = Type::range(Kind::Long, lo, hi, 0);
        if self.node(n).declared == ty { return None; }
        Some(self.make(Op::Convert(Kind::Int, Kind::Long), &[NONE, self.input(n, 1)], ty))
    }
    fn widen_sum(&mut self, n: NodeId) -> Option<NodeId> {
        let x = self.input(n, 1);
        let is_sub = match self.op(x) { _ if !self.is_complete => return None, Op::Add(Kind::Int) => false, Op::Sub(Kind::Int) => true, _ => return None };
        let (a, b) = (self.input(x, 1), self.input(x, 2));
        let (from, other, sum) = (self.ty(a).as_range()?, self.ty(b).as_range()?, self.ty(n).as_range()?);
        // What is added.
        let (b_lo, b_hi) = if is_sub { (-other.hi, -other.lo) } else { (other.lo, other.hi) };
        // Had it overflowed, the result wouldn't be in its range.
        let wrapped = 1i64 << 32;
        let (least, most) = (from.lo + b_lo, from.hi + b_hi);
        if most > i32::MAX as i64 && most - wrapped >= sum.lo || least < i32::MIN as i64 && least + wrapped <= sum.hi { return None; }
        let (a_lo, a_hi) = (from.lo.max(sum.lo - b_hi), from.hi.min(sum.hi - b_lo));
        let (b_lo, b_hi) = (b_lo.max(sum.lo - from.hi), b_hi.min(sum.hi - from.lo));
        if a_lo > a_hi || b_lo > b_hi { return None; }
        let (b_lo, b_hi) = if is_sub { (-b_hi, -b_lo) } else { (b_lo, b_hi) };
        // In a chain of sums the rules see the operands later, and each one once (find_or_make_convI2L).
        let mut wide = |v: NodeId, lo: i64, hi: i64| match self.constant(v) {
            Some(c) => self.integer(Kind::Long, c),
            None => self.add_shared(Op::Convert(Kind::Int, Kind::Long), &[NONE, v], Type::range(Kind::Long, lo, hi, 0)),
        };
        let (a, b) = (wide(a, a_lo, a_hi), wide(b, b_lo, b_hi));
        Some(self.math(if is_sub { Op::Sub(Kind::Long) } else { Op::Add(Kind::Long) }, Kind::Long, &[a, b]))
    }

    /// BoolNode::Ideal
    fn ideal_bool(&mut self, n: NodeId, test: Test) -> Option<NodeId> {
        let cmp = self.input(n, 1);
        let (x, y) = (self.input(cmp, 1), self.input(cmp, 2));
        let bool_of = |g: &mut Graph, op: Op, x: NodeId, y: NodeId, test: Test| {
            let cmp = g.make(op, &[NONE, x, y], Type::CC);
            Some(g.make(Op::Bool(test), &[NONE, cmp], Type::BOOL))
        };
        let (Op::Cmp(num) | Op::CmpU(num)) = self.op(cmp) else { return None };
        if !num.is_integer() { return None; }
        if self.is_constant(x) && !self.is_constant(y) { return bool_of(self, self.op(cmp), y, x, test.commute()); }
        // (x & (m - 1)) u< m is m > 0. A length isn't negative.
        if self.op(cmp) == Op::CmpU(num) && matches!(test, Test::Lt | Test::Ge) && self.op(x) == Op::And(num) {
            let is_less_by_one = |i: usize| { let m = self.input(x, i); self.op(m) == Op::Add(num) && self.input(m, 1) == y && self.constant(self.input(m, 2)) == Some(-1) };
            if is_less_by_one(1) || is_less_by_one(2) {
                let is_positive = if self.ty(y).as_range()?.lo >= 0 { Test::Ne } else { Test::Gt };
                let zero = self.integer(num, 0);
                return bool_of(self, Op::Cmp(num), y, zero, if test == Test::Lt { is_positive } else { is_positive.negate() });
            }
        }
        let c = self.constant(y)?;
        if self.op(cmp) != Op::Cmp(num) { return None; }
        let is_equality = matches!(test, Test::Eq | Test::Ne);
        match self.op(x) {
            // A comparison of the result of a comparison.
            Op::Cmp(_) | Op::CmpU(_) if c == 0 => Some(self.make(Op::Bool(test), &[NONE, x], Type::BOOL)),
            // Of -(x cmp y), with which fcmpg is made.
            Op::Sub(_) if c == 0 && self.constant(self.input(x, 1)) == Some(0) && matches!(self.op(self.input(x, 2)), Op::Cmp(_)) => {
                let inner = self.input(x, 2);
                Some(self.make(Op::Bool(test.commute()), &[NONE, inner], Type::BOOL))
            }
            // Of 0 or 1.
            Op::Bool(inner) if is_equality && (c == 0 || c == 1) => {
                let test = if (test == Test::Ne) == (c == 0) { inner } else { inner.negate() };
                let compared = self.input(x, 1);
                Some(self.make(Op::Bool(test), &[NONE, compared], Type::BOOL))
            }
            // (x & 16) == 16 is (x & 16) != 0.
            Op::And(_) if is_equality && c != 0 && num.wrap(c.wrapping_neg()) & c == c && self.constant(self.input(x, 2)) == Some(c) => {
                let zero = self.integer(num, 0);
                bool_of(self, self.op(cmp), x, zero, test.negate())
            }
            // x + MIN < c is an unsigned comparison.
            Op::Add(_) if !is_equality && self.constant(self.input(x, 2)) == Some(num.min()) => {
                let (a, c) = (self.input(x, 1), self.integer(num, c.wrapping_add(num.min())));
                bool_of(self, Op::CmpU(num), a, c, test)
            }
            // x + c1 == c2, and x - y == 0.
            Op::Add(_) if is_equality && self.is_constant(self.input(x, 2)) => {
                let (a, k) = (self.input(x, 1), self.constant(self.input(x, 2))?);
                if self.op(a) == Op::Phi { return None; }
                let c = self.integer(num, c.wrapping_sub(k));
                bool_of(self, self.op(cmp), a, c, test)
            }
            Op::Sub(_) if is_equality && c == 0 => {
                let (a, b) = (self.input(x, 1), self.input(x, 2));
                bool_of(self, self.op(cmp), a, b, test)
            }
            _ => None,
        }
    }

    /// IfNode::fold_compares, for constants: two branches in a row that test whether a number is in a
    /// range, and go to the same place if it isn't, are one unsigned comparison.
    fn fold_compares(&mut self, n: NodeId) -> Option<NodeId> {
        if !self.is_complete { return None; }
        // The value that is tested, and those for which control takes the way `which`.
        let tested = |g: &Graph, branch: NodeId, which: bool| {
            let condition = g.input(branch, 1);
            let Op::Bool(test) = g.op(condition) else { return None };
            let cmp = g.input(condition, 1);
            if g.op(cmp) != Op::Cmp(Kind::Int) { return None; }
            let (c, all) = (g.constant(g.input(cmp, 2))?, (i32::MIN as i64, i32::MAX as i64));
            let range = match if which { test } else { test.negate() } {
                Test::Lt => (all.0, c - 1), Test::Le => (all.0, c), Test::Gt => (c + 1, all.1), Test::Ge => (c, all.1),
                Test::Eq | Test::Ne => return None,
            };
            Some((g.input(cmp, 1), range))
        };
        let way = self.input(n, 0);
        let Op::IfProj(first) = self.op(way) else { return None };
        let before = self.input(way, 0);
        if !self.has_one_user(way) || self.op(before) != Op::If { return None; }
        // has_shared_region
        let region = |g: &Graph, way: NodeId| Some(g.outs(way)).filter(|o| o.len() == 1).map(|o| o[0]).filter(|&o| g.op(o) == Op::Region);
        let otherwise = region(self, self.projection_of_branch(before, !first)?)?;
        let leaves = [true, false].map(|which| self.projection_of_branch(n, which).and_then(|way| region(self, way)) == Some(otherwise));
        let inside = match leaves { [true, false] => false, [false, true] => true, _ => return None };
        if self.outs(otherwise).iter().any(|&o| self.op(o) == Op::Phi) { return None; }

        let ((x, a), (y, b)) = (tested(self, before, first)?, tested(self, n, inside)?);
        let (lo, hi) = (a.0.max(b.0), a.1.min(b.1));
        // One of them is a bound below and the other one above. More than half of all numbers could
        // overflow what range check elimination makes of it.
        if x != y || lo == i32::MIN as i64 || hi == i32::MAX as i64 || lo > hi || hi - lo >= i32::MAX as i64 { return None; }
        let (by, count, first) = (self.int(-lo as i32), self.int((hi - lo + 1) as i32), self.int(first as i32));
        let distance = self.math(Op::Add(Kind::Int), Kind::Int, &[x, by]);
        let cmp = self.make(Op::CmpU(Kind::Int), &[NONE, distance, count], Type::CC);
        let condition = self.make(Op::Bool(if inside { Test::Lt } else { Test::Ge }), &[NONE, cmp], Type::BOOL);
        for (branch, condition) in [(before, first), (n, condition)] {
            self.forget(branch);
            self.set_input(branch, 1, condition);
        }
        self.enqueue(before);
        Some(n)
    }

    /// split_if of ifnode.cpp: a branch right where ways meet, on a value that some of them have as
    /// a constant. These get a branch of their own, which goes away.
    fn split_if(&mut self, n: NodeId) -> Option<NodeId> {
        if !self.is_complete { return None; }
        let (region, condition) = (self.input(n, 0), self.input(n, 1));
        if self.op(region) != Op::Region { return None; }
        let cmp = match self.op(condition) { Op::Bool(_) if self.has_one_user(condition) => self.input(condition, 1), _ => NONE };
        // The value may be the condition itself.
        let (value, user) = if !cmp.is_some() { (condition, n) }
            else if matches!(self.op(cmp), Op::Cmp(_) | Op::CmpU(_)) && self.has_one_user(cmp) && self.is_constant(self.input(cmp, 2)) { (self.input(cmp, 1), cmp) }
            else { return None };
        if self.op(value) != Op::Phi || self.input(value, 0) != region { return None; }

        let ways = self.node(region).ins.len();
        let is_predicate = |g: &Graph, c: NodeId| matches!(g.op(c), Op::IfProj(_)) && g.op(g.input(g.input(c, 0), 1)) == Op::ParsePredicate;
        // Dead ways go first, and the branches before a loop stay before it.
        if (1..ways).any(|i| self.ty(self.input(region, i)) == Type::Top || is_predicate(self, self.input(region, i))) { return None; }
        let result = |g: &Graph, v: NodeId| {
            if !cmp.is_some() { return g.constant(v).map(|v| v != 0); }
            let Op::Bool(test) = g.op(condition) else { return None };
            test_result(test, compare(g.op(cmp), g.ty(v), g.ty(g.input(cmp, 2))))
        };
        let (known, holds) = (1..ways).find_map(|i| { let v = self.input(value, i); Some((v, result(self, v)?)) })?;
        let is_known: Vec<bool> = (0..ways).map(|i| i > 0 && self.input(value, i) == known).collect();
        if is_known[1..].iter().all(|&k| k) { return None; }
        let (Some(yes), Some(no)) = (self.projection_of_branch(n, true), self.projection_of_branch(n, false)) else { return None };

        // Where all that is merged here is used: on one of the two ways, or it stays as it is.
        let phis: Vec<_> = self.outs(region).iter().copied().filter(|&o| o != n).collect();
        let mut uses = vec![];
        for &phi in &phis {
            if self.op(phi) != Op::Phi { return None; }
            for &by in self.outs(phi) {
                if by == user && phi == value { continue; }
                for i in (0..self.node(by).ins.len()).filter(|&i| self.input(by, i) == phi) {
                    let control = if self.op(by) == Op::Phi { self.input(self.input(by, 0), i) } else { self.input(by, 0) };
                    if control != yes && control != no { return None; }
                    if !uses.contains(&(by, i, phi, control == yes)) { uses.push((by, i, phi, control == yes)); }
                }
            }
        }

        let add = |g: &mut Graph, op: Op, ins: &[NodeId], declared: Type| { let n = g.add(op, ins, declared); g.enqueue(n); n };
        // The ways with the constant, and the others.
        let split = |g: &mut Graph, merge: NodeId, first: NodeId, of_known: bool| {
            let ins: Vec<_> = std::iter::once(first).chain((1..ways).filter(|&i| is_known[i] == of_known).map(|i| g.input(merge, i))).collect();
            add(g, g.op(merge), &ins, g.node(merge).declared)
        };
        let regions = [split(self, region, NONE, true), split(self, region, NONE, false)];
        let parts: Vec<[NodeId; 2]> = phis.iter().map(|&phi| [split(self, phi, regions[0], true), split(self, phi, regions[1], false)]).collect();
        let part_of = |phi: NodeId| parts[phis.iter().position(|&p| p == phi).expect("a phi of the region")];

        let rest = part_of(value)[1];
        let rest = if !cmp.is_some() { rest } else {
            let with = self.input(cmp, 2);
            let cmp = add(self, self.op(cmp), &[NONE, rest, with], self.node(cmp).declared);
            add(self, self.op(condition), &[NONE, cmp], Type::BOOL)
        };
        let conditions = [self.int(holds as i32), rest];
        let mut exits = [[NONE; 2]; 2];
        for (part, (&region, condition)) in regions.iter().zip(conditions).enumerate() {
            let branch = add(self, Op::If, &[region, condition], self.node(n).declared);
            self.nodes[branch.idx()].extra = self.node(n).extra.clone();
            for (way, exits) in exits.iter_mut().enumerate() { exits[part] = add(self, Op::IfProj(way == 0), &[branch], Type::Control); }
        }
        let merged = exits.map(|[x, y]| add(self, Op::Region, &[NONE, x, y], Type::Control));
        for (by, i, phi, is_yes) in uses {
            let ([x, y], region) = (part_of(phi), merged[!is_yes as usize]);
            let v = self.add_shared(Op::Phi, &[region, x, y], self.node(phi).declared);
            self.forget(by);
            self.set_input(by, i, v);
            self.enqueue(by);
        }
        self.replace(yes, merged[0]);
        self.replace(no, merged[1]);
        for phi in phis { self.enqueue(phi); }
        self.enqueue(region);
        // Nothing comes behind it any more.
        Some(self.top)
    }

    /// RegionNode::Ideal
    fn ideal_region(&mut self, n: NodeId) -> Option<NodeId> {
        // While the graph is built paths are still to come.
        if !self.is_complete || self.value(n) == Type::Top { return None; }
        let phis: Vec<NodeId> = self.outs(n).iter().copied().filter(|&o| self.op(o) == Op::Phi).collect();
        let mut changed = false;
        for i in (1..self.node(n).ins.len()).rev() {
            if self.ty(self.input(n, i)) != Type::Top { continue; }
            for &phi in &phis {
                self.forget(phi);
                self.delete_input(phi, i);
                self.enqueue(phi);
            }
            self.delete_input(n, i);
            changed = true;
        }
        let ins = self.node(n).ins.clone();
        if ins.len() == 2 {
            // Only one path is left.
            for phi in phis {
                let only = self.input(phi, 1);
                self.replace(phi, if only == phi { self.top } else { only });
            }
            // One that only jumps to itself was never entered.
            return Some(if ins[1] == n { self.top } else { ins[1] });
        }
        // Both ways of a branch come here, and nothing depends on which one it was.
        if let (Op::Region, true, &[_, x, y]) = (self.op(n), phis.is_empty(), &ins[..]) {
            if let (Op::IfProj(a), Op::IfProj(b)) = (self.op(x), self.op(y)) {
                let branch = self.input(x, 0);
                // A dead branch is gone before its ways are.
                if a != b && self.op(branch) == Op::If && branch == self.input(y, 0) && self.has_one_user(x) && self.has_one_user(y) { return Some(self.input(branch, 0)); }
            }
        }
        changed.then_some(n)
    }
}

/// magic_int_divide_constants and magic_long_divide_constants: the factor, as a signed number
/// of so many bits, and the shift that divide by `d`, which is at least 3 (Hacker's Delight,
/// chapter 10).
fn magic_divide_constants(d: u64, bits: u32) -> (i64, u32) {
    let two = 1u128 << (bits - 1);
    let d = d as u128;
    let nc = two - 1 - two % d;
    let mut p = bits - 1;
    loop {
        p += 1;
        let power = 1u128 << p;
        let delta = d - power % d;
        if power > nc * delta {
            let magic = (power + delta) / d;
            let magic = if bits == 32 { magic as u32 as i32 as i64 } else { magic as u64 as i64 };
            return (magic, p - bits);
        }
    }
}
