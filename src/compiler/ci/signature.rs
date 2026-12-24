//! Method signatures as compiled code sees them.

use crate::class_loader::{class_file::TosState, methods::MethodInfo};
use crate::runtime::types::ElemType;

/// HotSpot's BasicType, with the sub-int types as the ints they are computed in.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum BasicType { Int, Long, Float, Double, Object, Void }

impl BasicType {
    fn of(descriptor: u8) -> Self {
        match descriptor {
            b'J' => Self::Long,
            b'F' => Self::Float,
            b'D' => Self::Double,
            b'L' | b'[' => Self::Object,
            b'V' => Self::Void,
            _ => Self::Int,
        }
    }

    /// Of a value loaded from an array or a field.
    pub(crate) fn of_element(ty: ElemType) -> Self {
        match ty {
            ElemType::Long => Self::Long,
            ElemType::Float => Self::Float,
            ElemType::Double => Self::Double,
            ElemType::Ref => Self::Object,
            _ => Self::Int,
        }
    }
    /// Of a field with this descriptor.
    pub(crate) fn of_field(descriptor: &str) -> Self { Self::of(descriptor.as_bytes()[0]) }
    pub(crate) fn of_state(state: TosState) -> Self {
        match state {
            TosState::Int => Self::Int,
            TosState::Long => Self::Long,
            TosState::Float => Self::Float,
            TosState::Double => Self::Double,
            TosState::Ref => Self::Object,
        }
    }

    /// Interpreter slots.
    pub(crate) fn size(self) -> usize {
        match self { Self::Void => 0, Self::Long | Self::Double => 2, _ => 1 }
    }
}

/// The types of a method's parameters, with its receiver, and of its result.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Signature {
    pub(crate) params: Vec<BasicType>,
    pub(crate) result: BasicType,
}

impl Signature {
    pub(crate) fn of(method: &MethodInfo) -> Self { Self::parse(method.get_descriptor(), !method.is_static()) }

    /// Of a method's code. That for on-stack replacement takes the address of the
    /// OSR buffer instead of the arguments.
    pub(crate) fn of_code(method: &MethodInfo, osr_bci: Option<usize>) -> Self {
        let signature = Self::of(method);
        if osr_bci.is_some() { Signature { params: vec![BasicType::Long], ..signature } } else { signature }
    }

    pub(crate) fn parse(descriptor: &str, has_receiver: bool) -> Self {
        let desc = descriptor.as_bytes();
        let mut params = if has_receiver { vec![BasicType::Object] } else { vec![] };
        let mut i = 1;
        while desc[i] != b')' {
            params.push(BasicType::of(desc[i]));
            while desc[i] == b'[' { i += 1; }
            if desc[i] == b'L' { while desc[i] != b';' { i += 1; } }
            i += 1;
        }
        Signature { params, result: BasicType::of(desc[i + 1]) }
    }
}
