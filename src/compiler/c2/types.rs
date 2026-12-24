//! What is known about a node's value (share/opto/type.hpp): a lattice from Top, no value
//! at all, down to Bottom, anything.
//!
//! HotSpot computes a join as the dual of the meet of the duals. Here both are written out.

use super::graph::Alias;
use crate::class_loader::class_file::ClassFile;
use crate::compiler::ci::signature::BasicType;
use crate::compiler::dependencies::{common_superclass, is_subclass};

/// An element of a vector.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Lane { Byte, Short, Int, Long, Float, Double }

impl Lane {
    pub(super) fn log2_size(self) -> u32 { match self { Lane::Byte => 0, Lane::Short => 1, Lane::Int | Lane::Float => 2, Lane::Long | Lane::Double => 3 } }
    /// Of the values that go into it one by one.
    pub(super) fn kind(self) -> Kind { match self { Lane::Long => Kind::Long, Lane::Float => Kind::Float, Lane::Double => Kind::Double, _ => Kind::Int } }
}

/// The kinds of values that nodes have.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Int,
    Long,
    Float,
    Double,
    /// A reference to an object, or null.
    Ref,
    /// An address outside of the heap, like that of a class.
    Raw,
    /// So many elements, at most 32 bytes (TypeVect).
    Vector(Lane, u8),
}

impl Kind {
    pub(super) fn is_integer(self) -> bool { matches!(self, Kind::Int | Kind::Long) }
    pub(super) fn is_float(self) -> bool { matches!(self, Kind::Float | Kind::Double) }
    /// It takes two slots of the interpreter.
    pub(super) fn is_wide(self) -> bool { matches!(self, Kind::Long | Kind::Double) }
    pub(super) fn bits(self) -> u32 { if self.has_64_bits() { 64 } else { 32 } }
    pub(super) fn has_64_bits(self) -> bool { !matches!(self, Kind::Int | Kind::Float) }
    pub(super) fn min(self) -> i64 { if self == Kind::Int { i32::MIN as i64 } else { i64::MIN } }
    pub(super) fn max(self) -> i64 { if self == Kind::Int { i32::MAX as i64 } else { i64::MAX } }
    pub(super) fn all_bits(self) -> u64 { u64::MAX >> (64 - self.bits()) }
    /// The result of integer arithmetic, without the bits that an int doesn't have.
    pub(super) fn wrap(self, v: i64) -> i64 { if self == Kind::Int { v as i32 as i64 } else { v } }
    pub(super) fn of(ty: BasicType) -> Option<Self> {
        Some(match ty { BasicType::Int => Kind::Int, BasicType::Long => Kind::Long, BasicType::Float => Kind::Float, BasicType::Double => Kind::Double, BasicType::Object => Kind::Ref,
            BasicType::Void => return None })
    }
    pub(super) fn basic_type(self) -> BasicType {
        match self {
            Kind::Int => BasicType::Int,
            Kind::Long | Kind::Raw => BasicType::Long,
            Kind::Float => BasicType::Float,
            Kind::Double => BasicType::Double,
            Kind::Ref => BasicType::Object,
            Kind::Vector(..) => unreachable!("Java has no such values"),
        }
    }
}

/// TypeInt and TypeLong: from `lo` to `hi`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Range {
    pub(super) lo: i64,
    pub(super) hi: i64,
    /// How often the range of a loop's value grew: it doesn't creep up step by step.
    pub(super) widen: u8,
}

/// Type::WidenMax
pub(super) const WIDEN_MAX: u8 = 3;
/// SMALLINT: ranges up to this are left alone.
const SMALL: u64 = 3;

impl Range {
    fn new(num: Kind, lo: i64, hi: i64, widen: u8) -> Self {
        debug_assert!(lo <= hi && lo >= num.min() && hi <= num.max());
        // normalize_int_widen
        let size = hi.wrapping_sub(lo) as u64;
        let widen = if size <= SMALL { 0 } else if (lo, hi) == (num.min(), num.max()) { WIDEN_MAX } else { widen };
        Range { lo, hi, widen }
    }
    pub(super) fn constant(self) -> Option<i64> { (self.lo == self.hi).then_some(self.lo) }
    pub(super) fn contains(self, other: Self) -> bool { self.lo <= other.lo && other.hi <= self.hi }
    fn size(self) -> u64 { self.hi.wrapping_sub(self.lo) as u64 }
}

/// TypeOopPtr, but for the offset: addresses aren't values here.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Reference {
    pub(super) can_be_null: bool,
    pub(super) can_be_object: bool,
    /// The object's class or a superclass. Null: any. Never an interface, as the verifier
    /// doesn't check those.
    pub(super) class: *const ClassFile,
    /// The class isn't a superclass.
    pub(super) is_exact: bool,
    /// The address of the reference, if the object is a constant, or else 0.
    pub(super) constant: usize,
}

impl Reference {
    const NULL: Self = Reference { can_be_null: true, can_be_object: false, class: std::ptr::null(), is_exact: false, constant: 0 };
    /// SAFETY: classes stay as long as the VM.
    pub(super) fn class<'a>(self) -> Option<&'a ClassFile> { unsafe { self.class.as_ref() } }
    /// The object, if it is a constant.
    pub(super) fn constant(self) -> Option<usize> { (self.constant != 0).then_some(self.constant) }

    fn meet(self, other: Self) -> Self {
        let nulls = |r: Self| Reference { can_be_null: self.can_be_null || other.can_be_null, ..r };
        match (self.can_be_object, other.can_be_object) {
            (_, false) => return nulls(self),
            (false, _) => return nulls(other),
            _ => {}
        }
        let class = match (self.class(), other.class()) {
            (Some(x), Some(y)) => common_superclass(x, y).map_or(std::ptr::null(), |c| c as *const _),
            _ => std::ptr::null(),
        };
        let is_same = self.class == other.class;
        nulls(Reference { class, is_exact: is_same && self.is_exact && other.is_exact, constant: if self.constant == other.constant { self.constant } else { 0 }, ..self })
    }

    /// Of unrelated classes, that of `other`.
    fn join(self, other: Self) -> Option<Self> {
        let (can_be_null, can_be_object) = (self.can_be_null && other.can_be_null, self.can_be_object && other.can_be_object);
        if !can_be_object { return can_be_null.then_some(Self::NULL); }
        let is_below = |x: Self, y: Self| match (x.class(), y.class()) { (_, None) => true, (Some(x), Some(_)) => is_subclass(x, y.class), _ => false };
        let better = if self.class == other.class { if self.is_exact || self.constant != 0 { self } else { other } }
            else if is_below(self, other) { self } else { other };
        Some(Reference { can_be_null, can_be_object, constant: if can_be_null { 0 } else { better.constant }, ..better })
    }
}

/// Floating-point values are compared by their bits.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Type {
    Top,
    Bottom,
    /// A place in the program that can be reached.
    Control,
    /// Of an If: whether control goes on where the condition is false, and where it is true.
    Paths([bool; 2]),
    Int(Range),
    Long(Range),
    /// None: any.
    Float(Option<u32>),
    Double(Option<u64>),
    Ref(Reference),
    /// None: any.
    Raw(Option<u64>),
    Vector(Lane, u8),
    /// What is in this part of the memory.
    Memory(Alias),
}

impl Type {
    pub(super) const INT: Type = Type::Int(Range { lo: i32::MIN as i64, hi: i32::MAX as i64, widen: WIDEN_MAX });
    pub(super) const LONG: Type = Type::Long(Range { lo: i64::MIN, hi: i64::MAX, widen: WIDEN_MAX });
    /// Of a comparison: less, equal or greater.
    pub(super) const CC: Type = Type::Int(Range { lo: -1, hi: 1, widen: 0 });
    pub(super) const BOOL: Type = Type::Int(Range { lo: 0, hi: 1, widen: 0 });

    pub(super) const NULL: Type = Type::Ref(Reference::NULL);
    /// Any object, but not null.
    pub(super) const OBJECT: Type = Type::Ref(Reference { can_be_null: false, can_be_object: true, ..Reference::NULL });

    pub(super) fn any(num: Kind) -> Type {
        match num {
            Kind::Ref => Type::Ref(Reference { can_be_object: true, ..Reference::NULL }),
            Kind::Raw => Type::Raw(None),
            Kind::Vector(lane, count) => Type::Vector(lane, count),
            Kind::Int => Type::INT, Kind::Long => Type::LONG, Kind::Float => Type::Float(None), Kind::Double => Type::Double(None) }
    }
    pub(super) fn range(num: Kind, lo: i64, hi: i64, widen: u8) -> Type {
        let r = Range::new(num, lo, hi, widen);
        if num == Kind::Int { Type::Int(r) } else { Type::Long(r) }
    }
    pub(super) fn integer(num: Kind, v: i64) -> Type { Type::range(num, v, v, 0) }
    pub(super) fn int(v: i32) -> Type { Type::integer(Kind::Int, v as i64) }

    /// A constant, by its bits in a slot. Not of an object.
    pub(super) fn of_bits(kind: Kind, bits: u64) -> Type {
        match kind {
            Kind::Int => Type::int(bits as i32),
            Kind::Long => Type::integer(Kind::Long, bits as i64),
            Kind::Float => Type::Float(Some(bits as u32)),
            Kind::Double => Type::Double(Some(bits)),
            Kind::Raw => Type::Raw(Some(bits)),
            Kind::Ref => Type::NULL,
            Kind::Vector(..) => unreachable!("a vector as a constant"),
        }
    }

    pub(super) fn kind(self) -> Option<Kind> {
        match self {
            Type::Int(_) => Some(Kind::Int),
            Type::Long(_) => Some(Kind::Long),
            Type::Float(_) => Some(Kind::Float),
            Type::Double(_) => Some(Kind::Double),
            Type::Ref(_) => Some(Kind::Ref),
            Type::Raw(_) => Some(Kind::Raw),
            Type::Vector(lane, count) => Some(Kind::Vector(lane, count)),
            _ => None,
        }
    }
    /// Of an integer of either size.
    pub(super) fn as_range(self) -> Option<Range> { match self { Type::Int(r) | Type::Long(r) => Some(r), _ => None } }
    pub(super) fn as_integer(self) -> Option<i64> { self.as_range()?.constant() }
    /// Type::singleton: one value. Top isn't one here.
    pub(super) fn is_constant(self) -> bool {
        match self { Type::Int(r) | Type::Long(r) => r.lo == r.hi, Type::Float(v) => v.is_some(), Type::Double(v) => v.is_some(),
            Type::Raw(v) => v.is_some(), Type::Ref(r) => !r.can_be_object || r.constant != 0 && !r.can_be_null, _ => false }
    }
    pub(super) fn as_reference(self) -> Option<Reference> { if let Type::Ref(r) = self { Some(r) } else { None } }
    /// The address of the reference to a constant object.
    pub(super) fn as_object(self) -> Option<usize> { self.as_reference().filter(|r| !r.can_be_null)?.constant() }
    pub(super) fn can_be_null(self) -> bool { self.as_reference().is_none_or(|r| r.can_be_null) }

    /// The bits of a constant, as a register has them. Those of an object change.
    pub(super) fn constant_bits(self) -> Option<u64> {
        match self { Type::Float(v) => v.map(u64::from), Type::Double(v) | Type::Raw(v) => v, Type::Ref(r) => (!r.can_be_object).then_some(0),
            _ => self.as_integer().map(|v| v as u64) }
    }

    /// Type::meet: what covers both.
    pub(super) fn meet(self, other: Type) -> Type {
        match (self, other) {
            (Type::Top, t) | (t, Type::Top) => t,
            (x, y) if x == y => x,
            (Type::Int(x), Type::Int(y)) => Type::range(Kind::Int, x.lo.min(y.lo), x.hi.max(y.hi), x.widen.max(y.widen)),
            (Type::Long(x), Type::Long(y)) => Type::range(Kind::Long, x.lo.min(y.lo), x.hi.max(y.hi), x.widen.max(y.widen)),
            (Type::Float(_), Type::Float(_)) => Type::Float(None),
            (Type::Double(_), Type::Double(_)) => Type::Double(None),
            (Type::Raw(_), Type::Raw(_)) => Type::Raw(None),
            (Type::Ref(x), Type::Ref(y)) => Type::Ref(x.meet(y)),
            (Type::Memory(_), Type::Memory(_)) => Type::Memory(Alias::ALL),
            (Type::Paths(x), Type::Paths(y)) => Type::Paths([x[0] || y[0], x[1] || y[1]]),
            _ => Type::Bottom,
        }
    }

    /// Type::join (and filter): what both allow.
    pub(super) fn join(self, other: Type) -> Type {
        match (self, other) {
            (Type::Bottom, t) | (t, Type::Bottom) => t,
            (x, y) if x == y => x,
            (Type::Int(x), Type::Int(y)) => Self::intersection(Kind::Int, x, y),
            (Type::Long(x), Type::Long(y)) => Self::intersection(Kind::Long, x, y),
            (Type::Float(x), Type::Float(y)) if x.is_none() || y.is_none() => Type::Float(x.or(y)),
            (Type::Double(x), Type::Double(y)) if x.is_none() || y.is_none() => Type::Double(x.or(y)),
            (Type::Raw(x), Type::Raw(y)) if x.is_none() || y.is_none() => Type::Raw(x.or(y)),
            (Type::Ref(x), Type::Ref(y)) => x.join(y).map_or(Type::Top, Type::Ref),
            (Type::Memory(Alias::ALL), t) | (t, Type::Memory(Alias::ALL)) => t,
            _ => Type::Top,
        }
    }
    fn intersection(num: Kind, x: Range, y: Range) -> Type {
        let (lo, hi) = (x.lo.max(y.lo), x.hi.min(y.hi));
        if lo > hi { Type::Top } else { Type::range(num, lo, hi, x.widen.min(y.widen)) }
    }

    /// Type::higher_equal: every value of this type is one of `other`.
    pub(super) fn is_within(self, other: Type) -> bool {
        match (self.as_range(), other.as_range()) {
            (Some(x), Some(y)) => self.kind() == other.kind() && y.contains(x),
            _ => self.meet(other) == other,
        }
    }

    /// TypeInt::narrow, for pessimistic analysis: `old`, unless this is much narrower. A
    /// range doesn't shrink from 2^31 one by one.
    pub(super) fn narrow(self, old: Type) -> Type {
        let (Some(new), Some(before), Some(num)) = (self.as_range(), old.as_range(), self.kind()) else { return self };
        if old.kind() != Some(num) || new.lo >= new.hi { return self; }
        if (new.lo, new.hi) == (before.lo, before.hi) { return old; }
        if (before.lo, before.hi) == (num.min(), num.max()) || !before.contains(new) { return self; }
        let is_small = new.size() <= (before.size() >> 1) + 2 * SMALL;
        if is_small { self } else { old }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int(lo: i64, hi: i64) -> Type { Type::range(Kind::Int, lo, hi, 0) }

    #[test]
    fn meet_and_join() {
        assert_eq!(int(1, 5).meet(int(9, 20)), int(1, 20));
        assert_eq!(int(1, 9).join(int(5, 20)), int(5, 9));
        assert_eq!(int(1, 5).join(int(9, 20)), Type::Top);
        assert_eq!(int(1, 5).meet(Type::LONG), Type::Bottom);
        assert_eq!(Type::Top.meet(int(1, 5)), int(1, 5));
        // 0.0 and -0.0
        assert_eq!(Type::Double(Some(0)).meet(Type::Double(Some(1 << 63))), Type::Double(None));
        assert_eq!(Type::Double(Some(7)).join(Type::Double(None)), Type::Double(Some(7)));
        assert!(int(1, 5).is_within(int(0, 9)) && !int(0, 9).is_within(int(1, 5)));
        assert!(Type::Top.is_within(int(1, 5)) && int(1, 5).is_within(Type::Bottom));
    }
}
