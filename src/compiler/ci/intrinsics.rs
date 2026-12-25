//! Methods that the compilers have instructions for, or calls of C functions
//! (share/classfile/vmIntrinsics.hpp). Those that JDK 25 has as short methods in Java aren't
//! here, like Class.isPrimitive: they are inlined. Reference.get is, as the collector clears
//! the field.

use super::signature::{BasicType, Signature};
use crate::class_loader::methods::MethodInfo;
use crate::runtime::types::ElemType;
use crate::runtime::{math, time};

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum Intrinsic {
    Unsafe(UnsafeAccess),
    /// Of Unsafe, too.
    AllocateInstance,
    AllocateUninitializedArray,
    /// Of Unsafe: `full` also keeps a store before a load behind it.
    Fence { full: bool },
    Sqrt,
    /// Of an int, or a long.
    Bits { op: BitOp, is_long: bool },
    /// Character.reverseBytes and that of Short, which is signed.
    ReverseBytes16 { signed: bool },
    Abs(BasicType),
    /// Of two ints, or longs.
    MinMax { is_max: bool, is_long: bool },
    /// rint, floor and ceil
    Round(Rounding),
    /// A C function of numbers, that does nothing else.
    Math(usize),
    /// One that gives another result each time.
    Time(usize),
    FloatToBits,
    BitsToFloat,
    DoubleToBits,
    BitsToDouble,
    ArrayCopy,
    /// StringLatin1.equals, or Arrays.equals, whose arrays can be null.
    ArraysEqual { elem: ElemType, can_be_null: bool },
    /// ArraysSupport.vectorizedHashCode
    ArrayHash,
    /// DualPivotQuicksort.sort and partition, with the method that does it otherwise.
    ArraySort,
    ArrayPartition,
    GetClass,
    CurrentThread,
    /// Reference.get, refersTo0 and clear0
    ReferenceGet,
    ReferenceRefersTo,
    ReferenceClear,
    IsInstance,
    /// Preconditions.checkIndex of an int, or a long.
    CheckIndex { is_long: bool },
    /// Of StringUTF16: a char in an array of bytes. The caller has checked the index.
    GetChar,
    PutChar,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum BitOp { LeadingZeros, TrailingZeros, Count, ReverseBytes }

/// RoundDoubleModeNode, by the number that roundsd has for each.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub(crate) enum Rounding { Nearest = 0, Floor = 1, Ceil = 2 }

impl Intrinsic {
    /// vmIntrinsics::find_id
    pub(crate) fn of(method: &MethodInfo) -> Option<Self> {
        // SAFETY: the holder outlives its method.
        let class = unsafe { method.holder().as_ref() }?.get_name();
        let (name, descriptor) = (method.get_name(), method.get_descriptor());
        if crate::runtime::vm_intrinsics::is_disabled(class, name, descriptor) { return None; }
        if class == "jdk/internal/misc/Unsafe" { return Self::of_unsafe(name, descriptor); }
        if class == "jdk/internal/util/Preconditions" && name == "checkIndex" { return Some(Self::CheckIndex { is_long: descriptor.starts_with("(JJ") }); }
        match (class, name, descriptor) {
            ("java/util/Arrays", "equals", "([B[B)Z") => return Some(Self::ArraysEqual { elem: ElemType::Byte, can_be_null: true }),
            ("java/util/Arrays", "equals", "([C[C)Z") => return Some(Self::ArraysEqual { elem: ElemType::Char, can_be_null: true }),
            ("jdk/internal/util/ArraysSupport", "vectorizedHashCode", _) => return Some(Self::ArrayHash),
            ("java/util/DualPivotQuicksort", "sort", "(Ljava/lang/Class;Ljava/lang/Object;JIILjava/util/DualPivotQuicksort$SortOperation;)V") => return Some(Self::ArraySort),
            ("java/util/DualPivotQuicksort", "partition", "(Ljava/lang/Class;Ljava/lang/Object;JIIIILjava/util/DualPivotQuicksort$PartitionOperation;)[I") => return Some(Self::ArrayPartition),
            _ => {}
        }
        Some(match (class.strip_prefix("java/lang/")?, name, descriptor) {
            ("Math" | "StrictMath", "sqrt", "(D)D") => Self::Sqrt,
            ("Integer" | "Long", ..) => return Self::of_bits(class == "java/lang/Long", name, descriptor),
            ("Character", "reverseBytes", "(C)C") => Self::ReverseBytes16 { signed: false },
            ("Short", "reverseBytes", "(S)S") => Self::ReverseBytes16 { signed: true },
            ("Math", "abs", "(I)I") => Self::Abs(BasicType::Int),
            ("Math", "abs", "(J)J") => Self::Abs(BasicType::Long),
            ("Math", "abs", "(F)F") => Self::Abs(BasicType::Float),
            ("Math", "abs", "(D)D") => Self::Abs(BasicType::Double),
            ("Math" | "StrictMath", "min" | "max", "(II)I") => Self::MinMax { is_max: name == "max", is_long: false },
            ("Math", "min" | "max", "(JJ)J") => Self::MinMax { is_max: name == "max", is_long: true },
            ("Math", "rint", "(D)D") => Self::Round(Rounding::Nearest),
            ("Math", "floor", "(D)D") => Self::Round(Rounding::Floor),
            ("Math", "ceil", "(D)D") => Self::Round(Rounding::Ceil),
            ("Math", "sin", "(D)D") => Self::Math(math::sin as usize),
            ("Math", "cos", "(D)D") => Self::Math(math::cos as usize),
            ("Math", "tan", "(D)D") => Self::Math(math::tan as usize),
            ("Math", "exp", "(D)D") => Self::Math(math::exp as usize),
            ("Math", "log", "(D)D") => Self::Math(math::log as usize),
            ("Math", "log10", "(D)D") => Self::Math(math::log10 as usize),
            ("Math", "pow", "(DD)D") => Self::Math(math::pow as usize),
            ("Math", "fma", "(DDD)D") if crate::runtime::arguments::flags().UseFMA => Self::Math(math::fma as usize),
            ("Math", "fma", "(FFF)F") if crate::runtime::arguments::flags().UseFMA => Self::Math(math::fmaf as usize),
            ("Float", "floatToRawIntBits", "(F)I") => Self::FloatToBits,
            ("Float", "intBitsToFloat", "(I)F") => Self::BitsToFloat,
            ("Double", "doubleToRawLongBits", "(D)J") => Self::DoubleToBits,
            ("Double", "longBitsToDouble", "(J)D") => Self::BitsToDouble,
            ("System", "nanoTime", "()J") => Self::Time(time::nano_time as usize),
            ("System", "currentTimeMillis", "()J") => Self::Time(time::current_time_millis as usize),
            ("System", "arraycopy", "(Ljava/lang/Object;ILjava/lang/Object;II)V") => Self::ArrayCopy,
            ("Object", "getClass", "()Ljava/lang/Class;") => Self::GetClass,
            ("Thread", "currentThread" | "currentCarrierThread", "()Ljava/lang/Thread;") => Self::CurrentThread,
            ("Class", "isInstance", _) => Self::IsInstance,
            ("ref/Reference", "get", "()Ljava/lang/Object;") => Self::ReferenceGet,
            ("ref/Reference" | "ref/PhantomReference", "refersTo0", "(Ljava/lang/Object;)Z") => Self::ReferenceRefersTo,
            ("ref/Reference" | "ref/PhantomReference", "clear0", "()V") => Self::ReferenceClear,
            ("StringLatin1", "equals", "([B[B)Z") => Self::ArraysEqual { elem: ElemType::Byte, can_be_null: false },
            ("StringUTF16", "getChar", "([BI)C") => Self::GetChar,
            ("StringUTF16", "putChar", "([BII)V") => Self::PutChar,
            _ => return None,
        })
    }
    fn of_bits(is_long: bool, name: &str, descriptor: &str) -> Option<Self> {
        let op = match (name, descriptor) {
            ("numberOfLeadingZeros", "(I)I" | "(J)I") => BitOp::LeadingZeros,
            ("numberOfTrailingZeros", "(I)I" | "(J)I") => BitOp::TrailingZeros,
            ("bitCount", "(I)I" | "(J)I") => BitOp::Count,
            ("reverseBytes", "(I)I" | "(J)J") => BitOp::ReverseBytes,
            _ => return None,
        };
        Some(Self::Bits { op, is_long })
    }
    fn of_unsafe(name: &str, descriptor: &str) -> Option<Self> {
        match (name, descriptor) {
            ("fullFence" | "loadFence" | "storeFence" | "storeStoreFence" | "loadLoadFence", "()V") => Some(Self::Fence { full: name == "fullFence" }),
            ("allocateInstance", "(Ljava/lang/Class;)Ljava/lang/Object;") => Some(Self::AllocateInstance),
            ("allocateUninitializedArray0", "(Ljava/lang/Class;I)Ljava/lang/Object;") => Some(Self::AllocateUninitializedArray),
            _ => UnsafeAccess::of(name, descriptor).map(Self::Unsafe),
        }
    }
}

/// What getAndSet and getAndAdd do.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Update { Set, Add }

/// A method of Unsafe that is an intrinsic.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum UnsafeAccess {
    Get { elem: ElemType, volatile: bool },
    Put { elem: ElemType, volatile: bool },
    CompareAndSet(ElemType),
    GetAndUpdate(ElemType, Update),
}

impl UnsafeAccess {
    /// Those with an object and an offset; the others are in Java.
    fn of(name: &str, descriptor: &str) -> Option<Self> {
        let elem_of = |name: &str| Some(match name {
            "Reference" => ElemType::Ref,
            "Boolean" => ElemType::Boolean,
            "Byte" => ElemType::Byte,
            "Short" => ElemType::Short,
            "Char" => ElemType::Char,
            "Int" => ElemType::Int,
            "Long" => ElemType::Long,
            "Float" => ElemType::Float,
            "Double" => ElemType::Double,
            _ => return None,
        });
        // All values that they take are of the type.
        let (access, values) = if let Some(rest) = name.strip_prefix("getAndAdd") {
            (Self::GetAndUpdate(elem_of(rest).filter(|e| matches!(e, ElemType::Int | ElemType::Long))?, Update::Add), 1)
        } else if let Some(rest) = name.strip_prefix("getAndSet") {
            (Self::GetAndUpdate(elem_of(rest).filter(|e| matches!(e, ElemType::Int | ElemType::Long | ElemType::Ref))?, Update::Set), 1)
        } else if let Some(rest) = name.strip_prefix("compareAndSet") {
            (Self::CompareAndSet(elem_of(rest).filter(|e| matches!(e, ElemType::Int | ElemType::Long | ElemType::Ref))?), 2)
        } else {
            let (rest, volatile) = match name.strip_suffix("Volatile") { Some(rest) => (rest, true), None => (name, false) };
            // x86 can do it at any address.
            let rest = rest.strip_suffix("Unaligned").unwrap_or(rest);
            match rest.strip_prefix("get") {
                Some(ty) => (Self::Get { elem: elem_of(ty)?, volatile }, 0),
                None => (Self::Put { elem: elem_of(rest.strip_prefix("put")?)?, volatile }, 1),
            }
        };
        // Another one with the name can take an address, or a byte order.
        let params = descriptor.strip_prefix("(Ljava/lang/Object;J")?.split(')').next()?;
        let expected = Signature::parse(&format!("({params})V"), false).params;
        let same_name = |ty: &BasicType| *ty == BasicType::of_element(access.elem());
        (expected.len() == values && expected.iter().all(same_name)).then_some(access)
    }

    pub(crate) fn elem(self) -> ElemType {
        match self { Self::Get { elem, .. } | Self::Put { elem, .. } | Self::CompareAndSet(elem) | Self::GetAndUpdate(elem, _) => elem }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unsafe_access() {
        let of = UnsafeAccess::of;
        assert_eq!(of("getInt", "(Ljava/lang/Object;J)I"), Some(UnsafeAccess::Get { elem: ElemType::Int, volatile: false }));
        assert_eq!(of("getLongUnaligned", "(Ljava/lang/Object;J)J"), Some(UnsafeAccess::Get { elem: ElemType::Long, volatile: false }));
        assert_eq!(of("putReferenceVolatile", "(Ljava/lang/Object;JLjava/lang/Object;)V"), Some(UnsafeAccess::Put { elem: ElemType::Ref, volatile: true }));
        assert_eq!(of("compareAndSetLong", "(Ljava/lang/Object;JJJ)Z"), Some(UnsafeAccess::CompareAndSet(ElemType::Long)));
        assert_eq!(of("getAndAddInt", "(Ljava/lang/Object;JI)I"), Some(UnsafeAccess::GetAndUpdate(ElemType::Int, Update::Add)));
        for (name, descriptor) in [("getInt", "(J)I"), ("getIntUnaligned", "(Ljava/lang/Object;JZ)I"), ("putIntUnaligned", "(Ljava/lang/Object;JIZ)V"),
            ("getAndAddByte", "(Ljava/lang/Object;JB)B"), ("getIntAcquire", "(Ljava/lang/Object;J)I"), ("getAddress", "(Ljava/lang/Object;J)J")] {
            assert_eq!(of(name, descriptor), None, "{name}{descriptor}");
        }
    }
}
