//! Loops over arrays with vectors of 32 bytes (C2_MacroAssembler::arrays_equals and
//! arrays_hashcode, c2_MacroAssembler_x86.cpp). They need AVX2.

use crate::compiler::asm::x86_64::{Alu, Assembler, Cc, Mem, Reg, ShiftKind, VexOp, Xmm};
use crate::compiler::runtime::macro_assembler::{ARRAY_LENGTH_OFFSET, FPU_SCRATCH, SCRATCH};
use crate::runtime::types::{array_base_offset, ElemType};

/// Where `Callee::ArraysEqual` takes the arrays. They and rcx are overwritten.
pub(super) const EQUAL_PLACES: [Reg; 2] = [Reg::Rdi, Reg::Rsi];
/// Where `Callee::ArrayHash` takes an array, the first index, how many elements, and the hash of
/// what comes before them.
pub(super) const HASH_PLACES: [Reg; 4] = [Reg::Rdi, Reg::Rsi, Reg::Rdx, Reg::Rax];

const fn int_op(map: u8, opcode: u8) -> VexOp { VexOp { prefix: Some(0x66), map, opcode } }
const VPXOR: VexOp = int_op(1, 0xef);
const VPTEST: VexOp = int_op(2, 0x17);
const VPADDD: VexOp = int_op(1, 0xfe);
const VPMULLD: VexOp = int_op(2, 0x40);
const VPBROADCASTD: VexOp = int_op(2, 0x58);
const VPSHUFD: VexOp = int_op(1, 0x70);
const VEXTRACTI128: VexOp = int_op(3, 0x39);

/// StubRoutines::x86::arrays_hashcode_powers_of_31: 31^32, 31^31, .., 1.
static POWERS_OF_31: [i32; 33] = {
    let (mut powers, mut i) = ([1i32; 33], 32);
    while i > 0 { powers[i - 1] = powers[i].wrapping_mul(31); i -= 1; }
    powers
};

/// Whether two arrays have the same length and elements, in rax.
pub(super) fn arrays_equal(a: &mut Assembler, log2_size: u8, can_be_null: bool) {
    let ([x, y], size, result) = (EQUAL_PLACES, Reg::Rcx, Reg::Rax);
    let body = array_base_offset(log2_size as usize) as i32;
    let [done, below_32, below_16, below_8, below_4, last, more, wide_done, no] = std::array::from_fn(|_| a.new_label());
    // From here on the flags say whether they are equal.
    a.alu(true, Alu::Cmp, x, y);
    a.jcc(Cc::Equal, done);
    if can_be_null { for r in [x, y] { a.test(true, r, r); a.jcc(Cc::Equal, no); } }
    a.mov(false, size, Mem::new(x, ARRAY_LENGTH_OFFSET));
    a.cmp_mem(false, Mem::new(y, ARRAY_LENGTH_OFFSET), size);
    a.jcc(Cc::NotEqual, done);
    if log2_size > 0 { a.shift_imm(true, ShiftKind::Shl, size, log2_size); }

    // Loads two parts that together have everything: from the start, and up to the end.
    let vectors_differ = |a: &mut Assembler, is_long: bool, x: Mem, y: Mem| {
        a.load_vector(if is_long { 32 } else { 16 }, FPU_SCRATCH, x);
        a.vector_with_memory(is_long, VPXOR, FPU_SCRATCH, FPU_SCRATCH, y);
        a.vector(is_long, VPTEST, FPU_SCRATCH, Xmm(0), FPU_SCRATCH);
    };
    let end = |array: Reg, before: i32| Mem::indexed(array, Reg::Rcx, 0, body - before);
    a.alu_imm(true, Alu::Cmp, size, 32);
    a.jcc(Cc::Below, below_32);
    // From the last 32 bytes backwards to the first.
    for r in [x, y] { a.lea(r, end(r, 32)); }
    a.neg(true, size);
    a.alu_imm(true, Alu::Add, size, 32);
    a.jcc(Cc::Equal, last);
    a.align(16);
    a.bind(more);
    vectors_differ(a, true, Mem::indexed(x, size, 0, 0), Mem::indexed(y, size, 0, 0));
    a.jcc(Cc::NotEqual, wide_done);
    a.alu_imm(true, Alu::Add, size, 32);
    a.jcc(Cc::Sign, more);
    a.bind(last);
    vectors_differ(a, true, Mem::new(x, 0), Mem::new(y, 0));
    a.bind(wide_done);
    a.vzeroupper();
    a.jmp(done);

    a.bind(below_32);
    a.alu_imm(false, Alu::Cmp, size, 16);
    a.jcc(Cc::Below, below_16);
    vectors_differ(a, false, Mem::new(x, body), Mem::new(y, body));
    a.jcc(Cc::NotEqual, done);
    vectors_differ(a, false, end(x, 16), end(y, 16));
    a.jmp(done);

    a.bind(below_16);
    for (is_long, bytes, less) in [(true, 8, below_8), (false, 4, below_4)] {
        a.alu_imm(false, Alu::Cmp, size, bytes);
        a.jcc(Cc::Below, less);
        a.mov(is_long, SCRATCH, Mem::new(x, body));
        a.cmp_mem(is_long, Mem::new(y, body), SCRATCH);
        a.jcc(Cc::NotEqual, done);
        a.mov(is_long, SCRATCH, end(x, bytes));
        a.cmp_mem(is_long, end(y, bytes), SCRATCH);
        a.jmp(done);
        a.bind(less);
    }
    if ARRAY_LENGTH_OFFSET + 4 == body {
        // Up to three bytes, with the end of the length before them: that is the same.
        a.mov(false, SCRATCH, end(x, 4));
        a.cmp_mem(false, end(y, 4), SCRATCH);
    } else {
        // Elements of 8 bytes, so there are none.
        a.alu(true, Alu::Cmp, SCRATCH, SCRATCH);
    }
    if can_be_null {
        a.jmp(done);
        a.bind(no);
        a.alu_imm(true, Alu::Cmp, Reg::Rsp, 0);
    }
    a.bind(done);
    a.setcc(Cc::Equal, result);
    a.movzx8(result, result);
}

/// ((hash * 31 + a[i]) * 31 + a[i + 1]) * 31 + .., in rax.
pub(super) fn array_hash(a: &mut Assembler, elem: ElemType) {
    let ([array, index, count, hash], powers, bound) = (HASH_PLACES, Reg::R8, Reg::Rcx);
    let scale = elem.log2_size() as u8;
    let size = 1 << scale;
    // Eight elements as ints.
    let load = |a: &mut Assembler, d: Xmm, at: Mem| match elem {
        ElemType::Int => a.load_vector(32, d, at),
        _ => a.vector_with_memory(true, int_op(2, match elem {
            ElemType::Boolean => 0x31,
            ElemType::Byte => 0x21,
            ElemType::Char => 0x33,
            _ => 0x23,
        }), d, Xmm(0), at),
    };
    let load_one = |a: &mut Assembler, d: Reg, at: Mem| match elem {
        ElemType::Boolean => a.load_zx8(d, at),
        ElemType::Byte => a.load_sx8(d, at),
        ElemType::Char => a.movzx16(d, at),
        ElemType::Short => a.movsx16(d, at),
        _ => a.mov(false, d, at),
    };
    let [below_32, more_32, more_2, below_2, done] = std::array::from_fn(|_| a.new_label());

    a.mov(false, index, index);
    a.lea(array, Mem::indexed(array, index, scale, elem.base_offset() as i32));
    // Short ones were often written just before, element by element: a load of several would wait.
    a.alu_imm(false, Alu::Cmp, count, 32);
    a.jcc(Cc::Less, below_32);
    a.mov_imm(powers, POWERS_OF_31.as_ptr() as i64);

    let (sums, elements, next) = ([0, 1, 2, 3].map(Xmm), [4, 5, 6, 7].map(Xmm), Xmm(8));
    for v in sums { a.vector(true, VPXOR, v, v, v); }
    a.vector_with_memory(true, VPBROADCASTD, next, Xmm(0), Mem::new(powers, 0));
    a.mov(false, bound, count);
    a.alu_imm(false, Alu::And, bound, !31);
    a.alu(false, Alu::Sub, count, bound);
    a.align(16);
    a.bind(more_32);
    a.imul(false, hash, Mem::new(powers, 0));
    for (i, v) in elements.into_iter().enumerate() { load(a, v, Mem::new(array, 8 * i as i32 * size)); }
    for (sum, v) in sums.into_iter().zip(elements) {
        a.vector(true, VPMULLD, sum, sum, next);
        a.vector(true, VPADDD, sum, sum, v);
    }
    a.alu_imm(true, Alu::Add, array, 32 * size);
    a.alu_imm(false, Alu::Sub, bound, 32);
    a.jcc(Cc::NotEqual, more_32);
    for (i, v) in sums.into_iter().enumerate() { a.vector_with_memory(true, VPMULLD, v, v, Mem::new(powers, 4 + 32 * i as i32)); }
    for (x, y) in [(0, 1), (2, 3), (0, 2)] { a.vector(true, VPADDD, sums[x], sums[x], sums[y]); }
    // The sum of the eight ints that are left.
    let (v, temp) = (sums[0], sums[1]);
    a.vector_imm(true, VEXTRACTI128, v.0, Xmm(0), temp, 1);
    a.vector(false, VPADDD, v, v, temp);
    for order in [0b01_00_11_10, 0b10_11_00_01] {
        a.vector_imm(false, VPSHUFD, temp.0, Xmm(0), v, order);
        a.vector(false, VPADDD, v, v, temp);
    }
    a.mov_from_xmm(false, SCRATCH, v);
    a.alu(false, Alu::Add, hash, SCRATCH);
    a.vzeroupper();

    a.bind(below_32);
    a.alu_imm(false, Alu::Sub, count, 2);
    a.jcc(Cc::Less, below_2);
    let times_31 = |a: &mut Assembler, r: Reg| {
        a.mov(false, SCRATCH, r);
        a.shift_imm(false, ShiftKind::Shl, r, 5);
        a.alu(false, Alu::Sub, r, SCRATCH);
    };
    a.bind(more_2);
    a.imul_imm(false, hash, hash, 31 * 31);
    load_one(a, bound, Mem::new(array, 0));
    times_31(a, bound);
    a.alu(false, Alu::Add, hash, bound);
    load_one(a, bound, Mem::new(array, size));
    a.alu(false, Alu::Add, hash, bound);
    a.alu_imm(true, Alu::Add, array, 2 * size);
    a.alu_imm(false, Alu::Sub, count, 2);
    a.jcc(Cc::GreaterEqual, more_2);
    a.bind(below_2);
    a.alu_imm(false, Alu::Cmp, count, -1);
    a.jcc(Cc::NotEqual, done);
    times_31(a, hash);
    load_one(a, bound, Mem::new(array, 0));
    a.alu(false, Alu::Add, hash, bound);
    a.bind(done);
}
