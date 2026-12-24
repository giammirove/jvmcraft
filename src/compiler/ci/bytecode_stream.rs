//! The bytecodes of a method as its class file has them (HotSpot's
//! ciBytecodeStream): the interpreter overwrites some with its own.

use crate::runtime::oopmap::bytecodes::{instruction_length_at, java_code};
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Bytecode<'a> {
    pub(crate) bci: usize,
    pub(crate) op: u8,
    /// What follows the opcode, with the padding of a switch.
    pub(crate) operands: &'a [u8],
}

impl Bytecode<'_> {
    /// The opcode without a wide prefix, and the index of the local if it has one as
    /// an operand.
    fn op_and_local(&self) -> (u8, usize) {
        match (self.op, self.operands) {
            (0xc4, [op, high, low, ..]) => (*op, (*high as usize) << 8 | *low as usize),
            (op, [index, ..]) => (op, *index as usize),
            (op, []) => (op, 0),
        }
    }
    /// The locals that it changes.
    pub(crate) fn stored_locals(&self) -> std::ops::Range<usize> {
        let (op, index) = self.op_and_local();
        match op {
            // iinc, istore, fstore, astore; lstore, dstore
            0x84 | 0x36 | 0x38 | 0x3a => index..index + 1,
            0x37 | 0x39 => index..index + 2,
            0x3b..=0x4e => Self::locals_of(op - 0x3b),
            _ => 0..0,
        }
    }
    /// The locals that it reads.
    pub(crate) fn loaded_locals(&self) -> std::ops::Range<usize> {
        let (op, index) = self.op_and_local();
        match op {
            // iinc, iload, fload, aload, ret; lload, dload
            0x84 | 0x15 | 0x17 | 0x19 | 0xa9 => index..index + 1,
            0x16 | 0x18 => index..index + 2,
            0x1a..=0x2d => Self::locals_of(op - 0x1a),
            _ => 0..0,
        }
    }
    /// Of xload_n and xstore_n, for i, l, f, d, a.
    fn locals_of(op: u8) -> std::ops::Range<usize> {
        let (kind, n) = (op / 4, op as usize % 4);
        n..n + if kind == 1 || kind == 3 { 2 } else { 1 }
    }
}

pub(crate) struct BytecodeStream<'a> {
    code: &'a [u8],
    bci: usize,
}

impl<'a> BytecodeStream<'a> {
    pub(crate) fn new(code: &'a [u8]) -> Self { Self::starting_at(code, 0) }
    /// From the instruction at `bci`.
    pub(crate) fn starting_at(code: &'a [u8], bci: usize) -> Self { BytecodeStream { code, bci } }
}

impl<'a> Iterator for BytecodeStream<'a> {
    type Item = Bytecode<'a>;

    fn next(&mut self) -> Option<Bytecode<'a>> {
        let (code, bci) = (self.code, self.bci);
        // SAFETY: a byte of `code`. Java threads may overwrite an opcode at any
        // time (threaded.rs, patch_bytecode); its length and operands stay.
        let op = java_code(unsafe { AtomicU8::from_ptr(code.get(bci)? as *const u8 as *mut u8) }.load(Ordering::Relaxed));
        // The verifier or the first run has checked the instruction.
        let len = usize::try_from(instruction_length_at(code, bci)).ok().filter(|&len| len > 0)?;
        self.bci += len;
        Some(Bytecode { bci, op, operands: &code[bci + 1..self.bci] })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rewritten_bytecodes() {
        // fast_iaccess_0, fast_igetfield #5, bipush 7, iadd, ireturn
        let code = [0xd7, 0xce, 0, 5, 0x10, 7, 0x60, 0xac];
        let all: Vec<_> = BytecodeStream::new(&code).map(|b| (b.bci, b.op, b.operands)).collect();
        assert_eq!(all, [(0, 0x2a, &[][..]), (1, 0xb4, &[0, 5][..]), (4, 0x10, &[7][..]), (6, 0x60, &[][..]), (7, 0xac, &[][..])]);
    }
}
