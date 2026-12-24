//! Simpler forms of new instructions (c1_Canonicalizer).

use super::ir::*;

/// What `node` can be replaced with: an existing value, or another node.
pub(crate) enum Canonical { Value(Value), Node(Node) }

pub(crate) fn canonicalize(instrs: &[Instr], node: Node) -> Canonical {
    let constant = |v: Value| match instrs[v.idx()].node { Node::Const(c) => Some(c), _ => None };
    let folded = |c: Const| Canonical::Node(Node::Const(c));
    match node {
        Node::Arith { op, x, y } => {
            if let (Some(a), Some(b)) = (constant(x), constant(y)) {
                if let Some(c) = fold_arith(op, a, b) { return folded(c); }
            }
            // move_const_to_right
            let commutes = matches!(op, ArithOp::Add | ArithOp::Mul | ArithOp::And | ArithOp::Or | ArithOp::Xor);
            let (x, y) = if commutes && constant(x).is_some() { (y, x) } else { (x, y) };
            match (op, constant(y).and_then(Const::as_integer)) {
                (ArithOp::Add | ArithOp::Sub | ArithOp::Or | ArithOp::Xor, Some(0))
                | (ArithOp::Mul | ArithOp::Div, Some(1))
                | (ArithOp::And, Some(-1)) => Canonical::Value(x),
                (ArithOp::Mul | ArithOp::And, Some(0)) => Canonical::Value(y),
                _ => Canonical::Node(Node::Arith { op, x, y }),
            }
        }
        Node::Negate(x) => match constant(x) {
            Some(Const::Int(v)) => folded(Const::Int(v.wrapping_neg())),
            Some(Const::Long(v)) => folded(Const::Long(v.wrapping_neg())),
            Some(Const::Float(v)) => folded(Const::Float(-v)),
            Some(Const::Double(v)) => folded(Const::Double(-v)),
            Some(Const::Null) | None => Canonical::Node(node),
        },
        Node::Shift { op, x, count } => match (constant(x), constant(count)) {
            (Some(Const::Int(v)), Some(Const::Int(n))) => folded(Const::Int(match op {
                ShiftOp::Shl => v.wrapping_shl(n as u32),
                ShiftOp::Shr => v.wrapping_shr(n as u32),
                ShiftOp::Ushr => (v as u32).wrapping_shr(n as u32) as i32,
            })),
            (Some(Const::Long(v)), Some(Const::Int(n))) => folded(Const::Long(match op {
                ShiftOp::Shl => v.wrapping_shl(n as u32),
                ShiftOp::Shr => v.wrapping_shr(n as u32),
                ShiftOp::Ushr => (v as u64).wrapping_shr(n as u32) as i64,
            })),
            (_, Some(Const::Int(0))) => Canonical::Value(x),
            _ => Canonical::Node(node),
        },
        Node::Convert { op, x } => match constant(x) {
            Some(c) => folded(fold_conversion(op, c)),
            None => Canonical::Node(node),
        },
        Node::Sqrt(x) => match constant(x) {
            Some(Const::Double(v)) => folded(Const::Double(v.sqrt())),
            _ => Canonical::Node(node),
        },
        Node::Compare { op, x, y } => match (constant(x), constant(y)) {
            (Some(a), Some(b)) => folded(Const::Int(compare(op, a, b))),
            _ => Canonical::Node(node),
        },
        Node::CheckCast { obj, .. } if constant(obj) == Some(Const::Null) => Canonical::Value(obj),
        Node::InstanceOf { obj, .. } if constant(obj) == Some(Const::Null) => folded(Const::Int(0)),
        node => Canonical::Node(node),
    }
}

/// Canonicalizer::do_If. A comparison with 0 of the result of a compare
/// instruction becomes one of its operands, and a known condition a Goto.
pub(crate) fn canonicalize_if(instrs: &[Instr], cond: Cond, x: Value, y: Value, then: BlockId, otherwise: BlockId) -> End {
    if then == otherwise { return End::Goto(then); }
    let constant = |v: Value| match instrs[v.idx()].node { Node::Const(c) => Some(c), _ => None };
    match (constant(x), constant(y), &instrs[x.idx()].node) {
        (Some(Const::Int(a)), Some(Const::Int(b)), _) => End::Goto(if cond.holds(a, b) { then } else { otherwise }),
        (Some(Const::Null), Some(Const::Null), _) => End::Goto(if cond == Cond::Eq { then } else { otherwise }),
        (Some(_), None, _) => End::If { cond: cond.mirror(), x: y, y: x, unordered: false, then, otherwise, profile: None },
        (_, Some(Const::Int(0)), &Node::Compare { op, x, y }) => {
            let unordered = cond.holds(if op == CompareOp::NanIsLess { -1 } else { 1 }, 0);
            End::If { cond, x, y, unordered, then, otherwise, profile: None }
        }
        _ => End::If { cond, x, y, unordered: false, then, otherwise, profile: None },
    }
}

fn compare(op: CompareOp, x: Const, y: Const) -> i32 {
    let order = match (x, y) {
        (Const::Long(x), Const::Long(y)) => Some(x.cmp(&y)),
        (Const::Float(x), Const::Float(y)) => x.partial_cmp(&y),
        (Const::Double(x), Const::Double(y)) => x.partial_cmp(&y),
        _ => unreachable!("compare of different types"),
    };
    order.map_or(if op == CompareOp::NanIsLess { -1 } else { 1 }, |o| o as i32)
}

fn fold_arith(op: ArithOp, x: Const, y: Const) -> Option<Const> {
    use ArithOp::*;
    macro_rules! integer {
        ($kind:ident, $x:expr, $y:expr) => {
            Const::$kind(match op {
                Add => $x.wrapping_add($y),
                Sub => $x.wrapping_sub($y),
                Mul => $x.wrapping_mul($y),
                // Throws.
                Div | Rem if $y == 0 => return None,
                Div => $x.wrapping_div($y),
                Rem => $x.wrapping_rem($y),
                And => $x & $y,
                Or => $x | $y,
                Xor => $x ^ $y,
            })
        };
    }
    macro_rules! float {
        ($kind:ident, $x:expr, $y:expr) => {
            Const::$kind(match op { Add => $x + $y, Sub => $x - $y, Mul => $x * $y, Div => $x / $y, Rem => $x % $y, _ => return None })
        };
    }
    Some(match (x, y) {
        (Const::Int(x), Const::Int(y)) => integer!(Int, x, y),
        (Const::Long(x), Const::Long(y)) => integer!(Long, x, y),
        (Const::Float(x), Const::Float(y)) => float!(Float, x, y),
        (Const::Double(x), Const::Double(y)) => float!(Double, x, y),
        _ => return None,
    })
}

/// Rust's `as` rounds, saturates and treats NaN as Java does.
fn fold_conversion(op: Conversion, c: Const) -> Const {
    use Conversion::*;
    match (op, c) {
        (I2l, Const::Int(v)) => Const::Long(v as i64),
        (I2f, Const::Int(v)) => Const::Float(v as f32),
        (I2d, Const::Int(v)) => Const::Double(v as f64),
        (I2b, Const::Int(v)) => Const::Int(v as i8 as i32),
        (I2c, Const::Int(v)) => Const::Int(v as u16 as i32),
        (I2s, Const::Int(v)) => Const::Int(v as i16 as i32),
        (L2i, Const::Long(v)) => Const::Int(v as i32),
        (L2f, Const::Long(v)) => Const::Float(v as f32),
        (L2d, Const::Long(v)) => Const::Double(v as f64),
        (F2i, Const::Float(v)) => Const::Int(v as i32),
        (F2l, Const::Float(v)) => Const::Long(v as i64),
        (F2d, Const::Float(v)) => Const::Double(v as f64),
        (D2i, Const::Double(v)) => Const::Int(v as i32),
        (D2l, Const::Double(v)) => Const::Long(v as i64),
        (D2f, Const::Double(v)) => Const::Float(v as f32),
        (FloatToBits, Const::Float(v)) => Const::Int(v.to_bits() as i32),
        (BitsToFloat, Const::Int(v)) => Const::Float(f32::from_bits(v as u32)),
        (DoubleToBits, Const::Double(v)) => Const::Long(v.to_bits() as i64),
        (BitsToDouble, Const::Long(v)) => Const::Double(f64::from_bits(v as u64)),
        _ => unreachable!("{op:?} of {c:?}"),
    }
}
