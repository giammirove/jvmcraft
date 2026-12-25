//! What the processors have in common. The numbers are those of x86-64, which alone uses all of them.

/// Integer operations with a register or immediate: the opcode extension.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) enum Alu { Add = 0, Or = 1, And = 4, Sub = 5, Xor = 6, Cmp = 7 }

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum ShiftKind { Shl = 4, Shr = 5, Sar = 7 }

/// Scalar operations: the opcode after 0f.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) enum Sse { Sqrt = 0x51, Add = 0x58, Mul = 0x59, Sub = 0x5c, Div = 0x5e }

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum CountBits { Ones = 0xb8, TrailingZeros = 0xbc, LeadingZeros = 0xbd }
