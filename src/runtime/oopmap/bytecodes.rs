//! Minimal bytecode walker for GenerateOopMap — instruction lengths, branch
//! targets, fall-through, and "is this a possible GC point". Ported from HotSpot
//! `interpreter/bytecodes.cpp` (`length_for`/`special_length_at`) and
//! `oops/generateOopMap.cpp` (`jump_targets_do`). Self-contained: it reads a
//! `&[u8]` code array directly rather than depending on the interpreter,
//! matching HotSpot's `BytecodeStream`.

/// Read a big-endian u16 (Java u2) at `code[off..off+2]`.
#[inline]
fn u2(code: &[u8], off: usize) -> u16 {
    ((code[off] as u16) << 8) | code[off + 1] as u16
}
/// Read a big-endian i32 (Java u4) at `code[off..off+4]`.
#[inline]
fn i4(code: &[u8], off: usize) -> i32 {
    ((code[off] as i32) << 24)
        | ((code[off + 1] as i32) << 16)
        | ((code[off + 2] as i32) << 8)
        | code[off + 3] as i32
}
/// Read a signed big-endian i16 (Java s2) at `code[off..off+2]`.
#[inline]
fn s2(code: &[u8], off: usize) -> i32 {
    (u2(code, off) as i16) as i32
}

// Opcode constants used here (only those needing special handling or branching).
pub const TABLESWITCH: u8 = 170;
pub const LOOKUPSWITCH: u8 = 171;
pub const WIDE: u8 = 196;
pub const GOTO: u8 = 167;
pub const JSR: u8 = 168;
pub const RET: u8 = 169;
pub const GOTO_W: u8 = 200;
pub const JSR_W: u8 = 201;
pub const IFNULL: u8 = 198;
pub const IFNONNULL: u8 = 199;
// Conditional branch range ifeq(153)..if_acmpne(166).
const IF_FIRST: u8 = 153;
const IF_LAST: u8 = 166;
// Returns / athrow (terminate the basic block, no fall-through, no targets).
const IRETURN: u8 = 172;
const RETURN: u8 = 177;
const ATHROW: u8 = 191;

/// Bytecodes the threaded interpreter writes over a method's own once a field
/// is resolved (HotSpot Bytecodes::_fast_*, installed by patch_bytecode). They
/// have the length and the operands of the bytecode they replace. int and float
/// share one, as do long and double, and char and short stores.
pub mod fast {
    pub const AGETFIELD: u8 = 0xcb;
    pub const BGETFIELD: u8 = 0xcc;
    pub const CGETFIELD: u8 = 0xcd;
    pub const IGETFIELD: u8 = 0xce;
    pub const LGETFIELD: u8 = 0xcf;
    pub const SGETFIELD: u8 = 0xd0;
    pub const APUTFIELD: u8 = 0xd1;
    pub const BPUTFIELD: u8 = 0xd2;
    pub const ZPUTFIELD: u8 = 0xd3;
    pub const CPUTFIELD: u8 = 0xd4;
    pub const IPUTFIELD: u8 = 0xd5;
    pub const LPUTFIELD: u8 = 0xd6;
    pub const FGETFIELD: u8 = 0xda;
    pub const DGETFIELD: u8 = 0xdb;
    pub const FPUTFIELD: u8 = 0xdc;
    pub const DPUTFIELD: u8 = 0xdd;
    /// aload_0 when an int, float or reference getfield follows: does both.
    pub const IACCESS_0: u8 = 0xd7;
    pub const AACCESS_0: u8 = 0xd8;
    pub const FACCESS_0: u8 = 0xde;
    /// aload_0 before anything else.
    pub const ALOAD_0: u8 = 0xd9;
    /// The return of Object's constructor.
    pub const RETURN_REGISTER_FINALIZER: u8 = 0xdf;
}

/// Bytecodes::java_code: the bytecode of the class file that `code` stands for.
/// Whoever reads the bytecodes of a method that may have run goes through it.
#[inline(always)]
pub const fn java_code(code: u8) -> u8 {
    match code {
        fast::AGETFIELD..=fast::SGETFIELD | fast::FGETFIELD | fast::DGETFIELD => 0xb4,
        fast::APUTFIELD..=fast::LPUTFIELD | fast::FPUTFIELD | fast::DPUTFIELD => 0xb5,
        fast::IACCESS_0..=fast::ALOAD_0 | fast::FACCESS_0 => 0x2a,
        fast::RETURN_REGISTER_FINALIZER => RETURN,
        _ => code,
    }
}

/// Base (non-wide, non-switch) instruction length for opcode `c`, in bytes.
/// 0 means "special" (wide/tableswitch/lookupswitch) — use `instruction_length_at`.
/// Mirrors HotSpot's `Bytecodes::_lengths` fixed table (JVMS §6).
fn base_length(c: u8) -> i32 {
    match c {
        // 1-byte (no operands)
        0 => 1,                         // nop
        1..=15 => 1,                    // aconst_null..dconst_1
        26..=45 => 1,                   // iload_0..aload_3
        46..=53 => 1,                   // iaload..saload
        59..=78 => 1,                   // istore_0..astore_3
        79..=86 => 1,                   // iastore..sastore
        87..=95 => 1,                   // pop..swap
        96..=131 => 1,                  // iadd..lxor (arith) — note iinc(132) is 3
        133..=147 => 1,                 // i2l..i2s (conversions)
        148..=152 => 1,                 // lcmp..dcmpg
        172..=177 => 1,                 // ireturn..return
        190 => 1,                       // arraylength
        191 => 1,                       // athrow
        194 | 195 => 1,                 // monitorenter, monitorexit
        202 => 1,                       // breakpoint
        // 2-byte (one u1 operand)
        16 => 2,                        // bipush
        18 => 2,                        // ldc
        21..=25 => 2,                   // iload..aload
        54..=58 => 2,                   // istore..astore
        169 => 2,                       // ret
        188 => 2,                       // newarray
        // 3-byte (one u2 operand or two u1)
        17 => 3,                        // sipush
        19 | 20 => 3,                   // ldc_w, ldc2_w
        132 => 3,                       // iinc
        153..=168 => 3,                 // ifeq..jsr (branches)
        178..=184 => 3,                 // getstatic/putstatic/getfield/putfield/invokevirtual/invokespecial/invokestatic
        187 => 3,                        // new (newarray=188 is 2-byte, handled above)
        189 => 3,                       // anewarray
        192 | 193 => 3,                 // checkcast, instanceof
        198 | 199 => 3,                 // ifnull, ifnonnull
        // 4-byte
        197 => 4,                       // multianewarray
        // 5-byte
        185 => 5,                       // invokeinterface
        186 => 5,                       // invokedynamic
        200 | 201 => 5,                 // goto_w, jsr_w
        // special (computed)
        170 | 171 | 196 => 0,           // tableswitch, lookupswitch, wide
        _ => -1,                        // unknown/invalid
    }
}

/// `wide`-prefixed instruction length: `wide iinc` (132) is 6 bytes, every other
/// `wide <op>` is 4 bytes. Mirrors HotSpot `wide_length_for`.
fn wide_length_for(op: u8) -> i32 {
    if op == 132 { 6 } else { 4 }
}

/// Length in bytes of the instruction at `bci`, handling wide/tableswitch/
/// lookupswitch. Returns -1 on a malformed/over-end instruction (caller stops).
/// 1:1 with `Bytecodes::length_at` + `special_length_at`.
pub fn instruction_length_at(code: &[u8], bci: usize) -> i32 {
    let c = java_code(code[bci]);
    let base = base_length(c);
    if base != 0 {
        return base;
    }
    match c {
        WIDE => {
            if bci + 1 >= code.len() { return -1; }
            wide_length_for(code[bci + 1])
        }
        TABLESWITCH => {
            // operands start at the next 4-byte-aligned offset after the opcode.
            let aligned = (bci + 1 + 3) & !3;
            if aligned + 3 * 4 > code.len() { return -1; }
            let lo = i4(code, aligned + 4) as i64;
            let hi = i4(code, aligned + 8) as i64;
            let len = (aligned - bci) as i64 + (3 + hi - lo + 1) * 4;
            if lo <= hi && len > 0 && len <= i32::MAX as i64 { len as i32 } else { -1 }
        }
        LOOKUPSWITCH => {
            let aligned = (bci + 1 + 3) & !3;
            if aligned + 2 * 4 > code.len() { return -1; }
            let npairs = i4(code, aligned + 4) as i64;
            let len = (aligned - bci) as i64 + (2 + 2 * npairs) * 4;
            if npairs >= 0 && len > 0 && len <= i32::MAX as i64 { len as i32 } else { -1 }
        }
        _ => -1,
    }
}

/// Iterate the bcis of every instruction start in `code`, in order. Stops if a
/// malformed instruction (length <= 0) is hit. The basis for `mark_bbheaders`
/// and the per-bci dataflow walk. Equivalent to driving HotSpot's BytecodeStream.
pub fn instruction_starts(code: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut bci = 0usize;
    while bci < code.len() {
        out.push(bci);
        let len = instruction_length_at(code, bci);
        if len <= 0 { break; }
        bci += len as usize;
    }
    out
}

/// RetTable: where each subroutine starts, with each place that it returns to.
pub fn subroutine_returns(code: &[u8]) -> Vec<(usize, usize)> {
    instruction_starts(code).into_iter().filter(|&bci| matches!(java_code(code[bci]), JSR | JSR_W)).flat_map(|bci| {
        let next = bci + instruction_length_at(code, bci) as usize;
        jump_targets(code, bci, next - bci).targets.into_iter().map(move |start| (start, next))
    }).collect()
}

/// The local variable that a `ret` at `bci` jumps to.
pub fn ret_variable(code: &[u8], bci: usize) -> Option<usize> {
    match (java_code(code[bci]), code.get(bci + 1)) {
        (RET, Some(&index)) => Some(index as usize),
        (WIDE, Some(&RET)) => Some(u16::from_be_bytes([code[bci + 2], code[bci + 3]]) as usize),
        _ => None,
    }
}

/// Whether the bytecode `c` can throw an exception (`Bytecodes::can_trap`).
/// 1:1 with HotSpot's bytecode-table `can_trap` flag for the STANDARD opcode
/// set (the `_fast_*`/`_nofast_*`/`_breakpoint` rewrite forms don't exist in
/// our interpreter). Used by the oop-map exception-edge merge: at every
/// trappable bytecode inside a try-range, the live locals must be merged into
/// the covering handler block(s), or a local stored inside the try-block is
/// dropped from the handler's — and downstream — oop map. Being PRECISE here
/// matters: merging at a bci BEFORE a local is assigned would fold that local's
/// UNINIT state into the handler and could drop a genuine root later, so we
/// mirror HotSpot's exact trap set rather than over-approximating.
pub fn can_trap(c: u8) -> bool {
    matches!(c,
        18 | 19 | 20                 // ldc, ldc_w, ldc2_w
        | 42                          // aload_0 (traps for rewriting; do_exception_edge skips it)
        | 46..=53                     // iaload..saload
        | 79..=86                     // iastore..sastore
        | 108 | 109 | 112 | 113       // idiv, ldiv, irem, lrem
        | 172..=177                   // ireturn..return
        | 178..=186                   // getstatic..invokedynamic
        | 187 | 188 | 189 | 190       // new, newarray, anewarray, arraylength
        | 191 | 192 | 193             // athrow, checkcast, instanceof
        | 194 | 195                   // monitorenter, monitorexit
        | 197                         // multianewarray
    )
}

/// Result of analysing one instruction's control flow.
pub struct Flow {
    /// Explicit branch / switch / jsr targets (bcis).
    pub targets: Vec<usize>,
    /// True if control may fall through to the next instruction (bci + length).
    pub fell_through: bool,
}

/// Enumerate the control-flow targets of the instruction at `bci` and whether it
/// falls through. 1:1 with `GenerateOopMap::jump_targets_do` (which returns the
/// fall-through flag and calls jmpFct on each target). `len` is the instruction's
/// length (from `instruction_length_at`).
pub fn jump_targets(code: &[u8], bci: usize, len: usize) -> Flow {
    let c = java_code(code[bci]);
    let mut targets = Vec::new();

    // Conditional branches (ifeq..if_acmpne, ifnull, ifnonnull). 1:1 with
    // HotSpot jump_targets_do: BOTH the branch target AND the fall-through
    // successor (bci + len) are control-flow targets, and the function returns
    // fellThrough=FALSE — i.e. a conditional branch ENDS its basic block (its
    // fall-through successor starts a new block). Modeling the fall-through as a
    // mid-block continuation would skip merging state into the branch target.
    if (IF_FIRST..=IF_LAST).contains(&c) || c == IFNULL || c == IFNONNULL {
        let dest = (bci as i64 + s2(code, bci + 1) as i64) as usize;
        targets.push(dest);
        if bci + len < code.len() {
            targets.push(bci + len);
        }
        return Flow { targets, fell_through: false };
    }

    match c {
        GOTO => {
            targets.push((bci as i64 + s2(code, bci + 1) as i64) as usize);
            Flow { targets, fell_through: false }
        }
        GOTO_W => {
            targets.push((bci as i64 + i4(code, bci + 1) as i64) as usize);
            Flow { targets, fell_through: false }
        }
        JSR => {
            targets.push((bci as i64 + s2(code, bci + 1) as i64) as usize);
            // jsr does not "fall through" in the BB sense; the return point is
            // marked separately by the caller (see mark_bbheaders).
            Flow { targets, fell_through: false }
        }
        JSR_W => {
            targets.push((bci as i64 + i4(code, bci + 1) as i64) as usize);
            Flow { targets, fell_through: false }
        }
        TABLESWITCH => {
            let aligned = (bci + 1 + 3) & !3;
            let default = i4(code, aligned) as i64;
            let lo = i4(code, aligned + 4) as i64;
            let hi = i4(code, aligned + 8) as i64;
            targets.push((bci as i64 + default) as usize);
            let n = (hi - lo + 1).max(0);
            for k in 0..n {
                let off = i4(code, aligned + 12 + (k as usize) * 4) as i64;
                targets.push((bci as i64 + off) as usize);
            }
            Flow { targets, fell_through: false }
        }
        LOOKUPSWITCH => {
            let aligned = (bci + 1 + 3) & !3;
            let default = i4(code, aligned) as i64;
            let npairs = i4(code, aligned + 4) as i64;
            targets.push((bci as i64 + default) as usize);
            for k in 0..npairs.max(0) {
                // each pair: (match u4, offset u4); offset at +4 within the pair.
                let poff = aligned + 8 + (k as usize) * 8 + 4;
                let off = i4(code, poff) as i64;
                targets.push((bci as i64 + off) as usize);
            }
            Flow { targets, fell_through: false }
        }
        // Returns / athrow / ret: terminate the block, no targets, no fall-through.
        IRETURN..=RETURN | ATHROW | RET => Flow { targets, fell_through: false },
        WIDE if code[bci + 1] == RET => Flow { targets, fell_through: false },
        // Everything else: straight-line, falls through, no targets.
        _ => {
            let _ = len;
            Flow { targets, fell_through: true }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fixed_lengths() {
        assert_eq!(base_length(0), 1);      // nop
        assert_eq!(base_length(16), 2);     // bipush
        assert_eq!(base_length(17), 3);     // sipush
        assert_eq!(base_length(132), 3);    // iinc
        assert_eq!(base_length(167), 3);    // goto
        assert_eq!(base_length(185), 5);    // invokeinterface
        assert_eq!(base_length(197), 4);    // multianewarray
        assert_eq!(base_length(177), 1);    // return
        assert_eq!(base_length(170), 0);    // tableswitch (special)
    }

    #[test]
    fn test_wide_length() {
        // wide iload (21): [196, 21, idx_hi, idx_lo] = 4 bytes
        let code = [WIDE, 21, 0, 5];
        assert_eq!(instruction_length_at(&code, 0), 4);
        // wide iinc: [196, 132, idx2, const2] = 6 bytes
        let code = [WIDE, 132, 0, 1, 0, 9];
        assert_eq!(instruction_length_at(&code, 0), 6);
    }

    #[test]
    fn test_goto_target_and_no_fallthrough() {
        // goto +5 at bci 0: [167, 0, 5]
        let code = [GOTO, 0, 5];
        let len = instruction_length_at(&code, 0) as usize;
        assert_eq!(len, 3);
        let f = jump_targets(&code, 0, len);
        assert_eq!(f.targets, vec![5]);
        assert!(!f.fell_through);
    }

    #[test]
    fn test_if_branch_targets_both_and_ends_block() {
        // ifeq +7 at bci 0, with code long enough that bci+3 is in range.
        // 1:1 HotSpot: targets = [branch dest, fall-through bci]; ends the block.
        let code = [153u8, 0, 7, 0, 0, 0, 0, 1]; // pad so bci+3=3 < len
        let f = jump_targets(&code, 0, 3);
        assert_eq!(f.targets, vec![7, 3]);
        assert!(!f.fell_through, "conditional branch ends its basic block");
    }

    #[test]
    fn test_return_terminates() {
        let code = [RETURN];
        let f = jump_targets(&code, 0, 1);
        assert!(f.targets.is_empty());
        assert!(!f.fell_through);
    }

    #[test]
    fn test_tableswitch_length_and_targets() {
        // tableswitch at bci 0. Pad to 4-align: opcode at 0, operands at 4.
        // default=+40, lo=1, hi=2 → 2 entries. len = (4-0) + (3+2-1+1)*4 = 4+20 = 24.
        let mut code = vec![0u8; 64];
        code[0] = TABLESWITCH;
        // aligned = 4
        let put = |c: &mut [u8], off: usize, v: i32| {
            c[off] = (v >> 24) as u8; c[off + 1] = (v >> 16) as u8;
            c[off + 2] = (v >> 8) as u8; c[off + 3] = v as u8;
        };
        put(&mut code, 4, 40);  // default offset
        put(&mut code, 8, 1);   // lo
        put(&mut code, 12, 2);  // hi
        put(&mut code, 16, 50); // case lo
        put(&mut code, 20, 60); // case lo+1
        assert_eq!(instruction_length_at(&code, 0), 24);
        let f = jump_targets(&code, 0, 24);
        assert_eq!(f.targets, vec![40, 50, 60]); // default + 2 cases
        assert!(!f.fell_through);
    }

    #[test]
    fn test_instruction_starts_tiles_exactly() {
        // A realistic straight-line + branch mix; the walk must tile to code.len().
        //   0: iconst_0       (1)
        //   1: istore_1       (1)
        //   2: iload_1        (1)
        //   3: bipush 10      (2)
        //   5: if_icmpge +9   (3)  -> target 14, falls through to 8
        //   8: iinc 1, 1      (3)
        //  11: goto -9        (3)  -> target 2, no fall-through
        //  14: return         (1)
        let code = [
            3,          // iconst_0
            60,         // istore_1
            27,         // iload_1
            16, 10,     // bipush 10
            162, 0, 9,  // if_icmpge +9
            132, 1, 1,  // iinc 1,1
            167, 0xFF, 0xF7, // goto -9 (to bci 2)
            177,        // return
        ];
        let starts = instruction_starts(&code);
        assert_eq!(starts, vec![0, 1, 2, 3, 5, 8, 11, 14]);
        // last instruction (return@14, len 1) tiles to exactly code.len().
        let last = *starts.last().unwrap();
        assert_eq!(last + instruction_length_at(&code, last) as usize, code.len());

        // if_icmpge@5: targets [branch 14, fall-through 8]; ends the block.
        let f = jump_targets(&code, 5, 3);
        assert_eq!(f.targets, vec![14, 8]);
        assert!(!f.fell_through);
        // goto@11: target 2 (backward), no fall-through.
        let f = jump_targets(&code, 11, 3);
        assert_eq!(f.targets, vec![2]);
        assert!(!f.fell_through);
    }

    #[test]
    fn test_lookupswitch_length_and_targets() {
        // lookupswitch at bci 0, aligned operands at 4. default=+30, npairs=1.
        // len = (4-0) + (2 + 2*1)*4 = 4 + 16 = 20.
        let mut code = vec![0u8; 64];
        code[0] = LOOKUPSWITCH;
        let put = |c: &mut [u8], off: usize, v: i32| {
            c[off] = (v >> 24) as u8; c[off + 1] = (v >> 16) as u8;
            c[off + 2] = (v >> 8) as u8; c[off + 3] = v as u8;
        };
        put(&mut code, 4, 30);   // default
        put(&mut code, 8, 1);    // npairs
        put(&mut code, 12, 99);  // pair0 match key
        put(&mut code, 16, 70);  // pair0 offset
        assert_eq!(instruction_length_at(&code, 0), 20);
        let f = jump_targets(&code, 0, 20);
        assert_eq!(f.targets, vec![30, 70]);
        assert!(!f.fell_through);
    }
}
