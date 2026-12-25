//! x86-64 assembler (HotSpot's cpu/x86/assembler_x86). Destination first.

pub(crate) use super::operations::*;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Reg { Rax, Rcx, Rdx, Rbx, Rsp, Rbp, Rsi, Rdi, R8, R9, R10, R11, R12, R13, R14, R15 }

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Xmm(pub(crate) u8);

/// `[base + index << scale + disp]`
#[derive(Copy, Clone, Debug)]
pub(crate) struct Mem { base: Reg, index: Option<(Reg, u8)>, disp: i32 }

impl Mem {
    pub(crate) const fn new(base: Reg, disp: i32) -> Self { Mem { base, index: None, disp } }
    /// The index can't be rsp.
    pub(crate) fn indexed(base: Reg, index: Reg, scale: u8, disp: i32) -> Self {
        debug_assert!(index != Reg::Rsp && scale < 4);
        Mem { base, index: Some((index, scale)), disp }
    }
}

/// A position in the code, or a constant after it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Label(usize);

/// The operand in a ModRM byte's r/m field.
#[derive(Copy, Clone, Debug)]
pub(crate) enum Rm { Reg(u8), Mem(Mem), Rip(Label) }

impl From<Reg> for Rm { fn from(r: Reg) -> Self { Rm::Reg(r as u8) } }
impl From<Xmm> for Rm { fn from(x: Xmm) -> Self { Rm::Reg(x.0) } }
impl From<Mem> for Rm { fn from(m: Mem) -> Self { Rm::Mem(m) } }
impl From<Label> for Rm { fn from(l: Label) -> Self { Rm::Rip(l) } }

/// Condition codes.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Cc { Overflow = 0, Below = 2, AboveEqual = 3, Equal = 4, NotEqual = 5, BelowEqual = 6, Above = 7, Sign = 8,
    Parity = 10, NoParity = 11, Less = 12, GreaterEqual = 13, LessEqual = 14, Greater = 15 }

/// An instruction with a VEX prefix. `prefix`: the mandatory one that it stands for. `map`: 1 for
/// opcodes behind 0f, 2 for 0f38, 3 for 0f3a.
#[derive(Copy, Clone, Debug)]
pub(crate) struct VexOp { pub(crate) prefix: Option<u8>, pub(crate) map: u8, pub(crate) opcode: u8 }

impl VexOp { pub(crate) const MOVE: VexOp = VexOp { prefix: Some(0x66), map: 1, opcode: 0x6f }; }

#[derive(Copy, Clone, Debug)]
pub(crate) enum MaskOp { And = 0x54, Xor = 0x57 }

/// UseAVX > 0. Instructions for floating-point values can have the result in a third register then.
pub(crate) fn has_avx() -> bool { std::arch::is_x86_feature_detected!("avx2") }

#[derive(Default)]
pub(crate) struct Assembler {
    code: Vec<u8>,
    /// Positions of labels, once bound.
    labels: Vec<Option<usize>>,
    /// 32-bit displacements to fill in, relative to their end.
    fixups: Vec<(usize, Label)>,
    constants: Vec<(u64, Label)>,
    /// The same in both halves of 16 bytes.
    masks: Vec<(u64, Label)>,
    /// Jumps to labels that weren't bound yet, by ascending address: the end of each, and of those
    /// in two bytes the displacement is still to be filled in.
    forward_jumps: Vec<(usize, Label)>,
    /// By index there: whether two bytes are enough, as found out by `short_jumps`. Without it all
    /// are long.
    is_short: Vec<bool>,
    /// Where the code could be longer once other jumps are short, and by how much at most.
    can_grow: Vec<(usize, usize)>,
    /// UseAVX: instructions for floating-point values get a VEX prefix. Those without one are slow
    /// while something is in the upper halves of the registers.
    has_avx: bool,
}

impl Assembler {
    /// For the same code once more, with what `short_jumps` has found the first time.
    pub(crate) fn with_avx(is_short: Vec<bool>) -> Self { Assembler { has_avx: has_avx(), is_short, ..Default::default() } }
    pub(crate) fn new_label(&mut self) -> Label {
        self.labels.push(None);
        Label(self.labels.len() - 1)
    }
    pub(crate) fn bind(&mut self, l: Label) {
        debug_assert!(self.labels[l.0].is_none());
        self.labels[l.0] = Some(self.code.len());
    }
    /// The place of eight constant bytes after the code.
    pub(crate) fn constant(&mut self, bits: u64) -> Label {
        if let Some(&(_, l)) = self.constants.iter().find(|c| c.0 == bits) { return l; }
        let l = self.new_label();
        self.constants.push((bits, l));
        l
    }

    /// The place of `bits` twice, for an instruction with a VEX prefix: others want it aligned.
    fn mask(&mut self, bits: u64) -> Label {
        if let Some(&(_, l)) = self.masks.iter().find(|c| c.0 == bits) { return l; }
        let l = self.new_label();
        self.masks.push((bits, l));
        l
    }

    /// Bytes of code so far.
    pub(crate) fn position(&self) -> usize { self.code.len() }
    pub(crate) fn position_of(&self, l: Label) -> usize { self.labels[l.0].expect("unbound label") }

    /// The code, with its constants and with all labels resolved.
    pub(crate) fn finish(mut self) -> Vec<u8> {
        for (bits, l) in std::mem::take(&mut self.constants) {
            while !self.code.len().is_multiple_of(8) { self.code.push(0xcc); }
            self.bind(l);
            self.code.extend(bits.to_le_bytes());
        }
        for (bits, l) in std::mem::take(&mut self.masks) {
            self.align_data(8);
            self.bind(l);
            self.data(&[bits; 2]);
        }
        for (at, l) in &self.fixups {
            let target = self.labels[l.0].expect("unbound label");
            let disp = target as i32 - (*at as i32 + 4);
            self.code[*at..at + 4].copy_from_slice(&disp.to_le_bytes());
        }
        for (&(end, l), _) in self.forward_jumps.iter().zip(&self.is_short).filter(|(_, &short)| short) {
            let target = self.labels[l.0].expect("unbound label");
            self.code[end - 1] = u8::try_from(target - end).ok().filter(|&d| d <= i8::MAX as u8).expect("a target as near as it was found to be");
        }
        self.code
    }

    /// PhaseOutput::shorten_branches: which of the jumps forward will reach their target with two
    /// bytes, wherever other jumps and alignments end up. All labels are bound.
    pub(crate) fn short_jumps(&self) -> Vec<bool> {
        self.forward_jumps.iter().map(|&(end, l)| {
            let target = self.position_of(l);
            if target - end > i8::MAX as usize { return false; }
            let first = self.can_grow.partition_point(|g| g.0 < end);
            // Also at the target itself: an alignment before it that takes no bytes yet.
            let growth: usize = self.can_grow[first..].iter().take_while(|g| g.0 <= target).map(|g| g.1).sum();
            target - end + growth <= i8::MAX as usize
        }).collect()
    }

    fn disp_to(&mut self, l: Label) {
        self.fixups.push((self.code.len(), l));
        self.code.extend([0; 4]);
    }

    /// Words behind the code, which nothing runs into.
    pub(crate) fn data(&mut self, words: &[u64]) { self.code.extend(words.iter().flat_map(|w| w.to_le_bytes())); }
    pub(crate) fn align_data(&mut self, n: usize) { self.code.resize(self.code.len().next_multiple_of(n), 0xcc); }
    /// A nop as long as a jump to a label far away.
    pub(crate) fn nop_for_jump(&mut self) { self.code.extend(Self::NOPS[5]); }

    const NOPS: [&[u8]; 8] = [&[], &[0x90], &[0x66, 0x90], &[0x0f, 0x1f, 0x00], &[0x0f, 0x1f, 0x40, 0x00],
        &[0x0f, 0x1f, 0x44, 0x00, 0x00], &[0x66, 0x0f, 0x1f, 0x44, 0x00, 0x00], &[0x0f, 0x1f, 0x80, 0x00, 0x00, 0x00, 0x00]];

    /// Fill up to a multiple of `n` bytes with nops.
    pub(crate) fn align(&mut self, n: usize) {
        self.nops(self.code.len().next_multiple_of(n) - self.code.len());
    }
    /// To align something: as many as it takes.
    fn nops(&mut self, mut bytes: usize) {
        self.can_grow.push((self.code.len(), 15));
        while bytes > 0 {
            let len = bytes.min(Self::NOPS.len() - 1);
            self.code.extend(Self::NOPS[len]);
            bytes -= len;
        }
    }

    /// An instruction with a ModRM byte: mandatory prefix, REX, opcode, operands.
    /// `reg` is a register or an opcode extension. An immediate can't follow a
    /// `Rm::Rip` operand.
    fn emit(&mut self, prefix: Option<u8>, wide: bool, opcode: &[u8], reg: u8, rm: impl Into<Rm>) {
        self.emit_rex(prefix, wide, None, opcode, reg, rm.into());
    }

    /// `byte`: the byte register that is an operand. rsp to rdi need a REX prefix
    /// to mean their low byte.
    fn emit_rex(&mut self, prefix: Option<u8>, wide: bool, byte: Option<Reg>, opcode: &[u8], reg: u8, rm: Rm) {
        let (low, index) = Self::extended(rm);
        self.code.extend(prefix);
        let rex = 0x40 | (wide as u8) << 3 | (reg >> 3) << 2 | (index >> 3) << 1 | low >> 3;
        if rex != 0x40 || byte.is_some_and(|r| r as u8 >= Reg::Rsp as u8) { self.code.push(rex); }
        self.code.extend(opcode);
        self.operands(reg, rm);
    }
    /// The register in the ModRM byte or the base, and the index: a prefix has their fourth bits.
    fn extended(rm: Rm) -> (u8, u8) {
        let low = match rm { Rm::Reg(r) => r, Rm::Mem(m) => m.base as u8, Rm::Rip(_) => 0b101 };
        (low, match rm { Rm::Mem(Mem { index: Some((r, _)), .. }) => r as u8, _ => 0 })
    }

    /// One for floating-point values. `first`: the register that the rest of the result comes from
    /// with a VEX prefix, if the instruction leaves a part as it is.
    fn emit_sse(&mut self, prefix: Option<u8>, wide: bool, opcode: u8, reg: u8, first: Option<Xmm>, rm: impl Into<Rm>) {
        if self.has_avx { self.emit_vex_wide(false, wide, VexOp { prefix, map: 1, opcode }, reg, first.map_or(0, |x| x.0), rm.into()); }
        else { self.emit(prefix, wide, &[0x0f, opcode], reg, rm); }
    }

    /// An instruction with a VEX prefix. `is_long`: on all 32 bytes of the registers. `first`: the
    /// other operand, or 0 if there is none.
    fn emit_vex(&mut self, is_long: bool, op: VexOp, reg: u8, first: u8, rm: impl Into<Rm>) { self.emit_vex_wide(is_long, false, op, reg, first, rm.into()); }
    fn emit_vex_wide(&mut self, is_long: bool, wide: bool, VexOp { prefix, map, opcode }: VexOp, reg: u8, first: u8, rm: Rm) {
        let (low, index) = Self::extended(rm);
        let implied = match prefix { None => 0, Some(0x66) => 1, Some(0xf3) => 2, _ => 3 };
        let operand_and_length = (!first & 15) << 3 | (is_long as u8) << 2 | implied;
        let no_r = (!reg >> 3 & 1) << 7;
        if map == 1 && !wide && low < 8 && index < 8 { self.code.extend([0xc5, no_r | operand_and_length]); }
        else { self.code.extend([0xc4, no_r | (!index >> 3 & 1) << 6 | (!low >> 3 & 1) << 5 | map, (wide as u8) << 7 | operand_and_length]); }
        self.code.push(opcode);
        self.operands(reg, rm);
    }

    /// The ModRM byte and what belongs to it.
    fn operands(&mut self, reg: u8, rm: Rm) {
        let (low, _) = Self::extended(rm);
        let modrm = |mode: u8| mode << 6 | (reg & 7) << 3 | low & 7;
        match rm {
            Rm::Reg(_) => self.code.push(modrm(0b11)),
            Rm::Rip(l) => { self.code.push(modrm(0b00)); self.disp_to(l); }
            Rm::Mem(m) => {
                // Without a displacement rbp and r13 would mean another mode.
                let mode = if m.disp == 0 && low & 7 != Reg::Rbp as u8 { 0b00 }
                    else if i8::try_from(m.disp).is_ok() { 0b01 } else { 0b10 };
                match m.index {
                    Some((index, scale)) => {
                        self.code.push(mode << 6 | (reg & 7) << 3 | 0b100);
                        self.code.push(scale << 6 | (index as u8 & 7) << 3 | low & 7);
                    }
                    None => {
                        self.code.push(modrm(mode));
                        // rsp and r12 as a base need a SIB byte.
                        if low & 7 == Reg::Rsp as u8 { self.code.push(0x24); }
                    }
                }
                match mode {
                    0b00 => {}
                    0b01 => self.code.push(m.disp as u8),
                    _ => self.code.extend(m.disp.to_le_bytes()),
                }
            }
        }
    }

    fn short(&mut self, opcode: u8, r: Reg) {
        if r as u8 >= 8 { self.code.push(0x41); }
        self.code.push(opcode | r as u8 & 7);
    }

    pub(crate) fn push(&mut self, r: Reg) { self.short(0x50, r); }
    pub(crate) fn pop(&mut self, r: Reg) { self.short(0x58, r); }
    pub(crate) fn push_mem(&mut self, m: Mem) { self.emit(None, false, &[0xff], 6, m); }
    /// An address relative to rsp is one after the pop.
    pub(crate) fn pop_mem(&mut self, m: Mem) { self.emit(None, false, &[0x8f], 0, m); }
    pub(crate) fn call(&mut self, to: impl Into<Rm>) { self.emit(None, false, &[0xff], 2, to); }
    /// Call a label by a displacement that can be replaced while other threads run the code
    /// (LIR_Assembler::align_call).
    pub(crate) fn call_patchable(&mut self, l: Label) {
        self.nops((self.code.len() + 1).next_multiple_of(4) - (self.code.len() + 1));
        self.code.push(0xe8);
        self.disp_to(l);
    }
    /// Jump to an address in a register or in memory.
    pub(crate) fn jmp_to(&mut self, to: impl Into<Rm>) { self.emit(None, false, &[0xff], 4, to); }
    pub(crate) fn ret(&mut self) { self.code.push(0xc3); }
    pub(crate) fn jmp(&mut self, l: Label) { self.jump(0xeb, &[0xe9], l) }
    pub(crate) fn jcc(&mut self, cc: Cc, l: Label) { self.jump(0x70 | cc as u8, &[0x0f, 0x80 | cc as u8], l) }
    /// In two bytes, if that is known to be enough.
    fn jump(&mut self, short: u8, long: &[u8], l: Label) {
        let is_forward = self.labels[l.0].is_none();
        let near = match self.labels[l.0] {
            Some(target) => i8::try_from(target as i64 - (self.code.len() as i64 + 2)).ok(),
            None => self.is_short.get(self.forward_jumps.len()).filter(|&&short| short).map(|_| 0),
        };
        match near {
            Some(disp) => {
                // An alignment in between can still move the target away.
                if !is_forward { self.can_grow.push((self.code.len(), 4)); }
                self.code.extend([short, disp as u8]);
            }
            None => { self.code.extend(long); self.disp_to(l); }
        }
        if is_forward { self.forward_jumps.push((self.code.len(), l)); }
    }

    // `w`: 64 bits instead of 32.

    pub(crate) fn mov(&mut self, w: bool, d: Reg, s: impl Into<Rm>) { self.emit(None, w, &[0x8b], d as u8, s); }
    pub(crate) fn store(&mut self, w: bool, d: Mem, s: Reg) { self.emit(None, w, &[0x89], s as u8, d); }
    pub(crate) fn store_imm(&mut self, w: bool, d: Mem, imm: i32) {
        self.emit(None, w, &[0xc7], 0, d);
        self.code.extend(imm.to_le_bytes());
    }
    pub(crate) fn store16(&mut self, d: Mem, s: Reg) { self.emit(Some(0x66), false, &[0x89], s as u8, d); }
    pub(crate) fn store8(&mut self, d: Mem, s: Reg) { self.emit_rex(None, false, Some(s), &[0x88], s as u8, d.into()); }
    pub(crate) fn store16_imm(&mut self, d: Mem, imm: i16) {
        self.emit(Some(0x66), false, &[0xc7], 0, d);
        self.code.extend(imm.to_le_bytes());
    }
    pub(crate) fn store8_imm(&mut self, d: Mem, imm: i8) {
        self.emit(None, false, &[0xc6], 0, d);
        self.code.push(imm as u8);
    }
    /// The shortest load of a constant that leaves the flags alone.
    pub(crate) fn mov_imm(&mut self, d: Reg, v: i64) {
        if let Ok(v) = u32::try_from(v) {
            self.short(0xb8, d);
            self.code.extend(v.to_le_bytes());
        } else if let Ok(v) = i32::try_from(v) {
            self.emit(None, true, &[0xc7], 0, d);
            self.code.extend(v.to_le_bytes());
        } else {
            self.code.push(0x48 | (d as u8) >> 3);
            self.code.push(0xb8 | d as u8 & 7);
            self.code.extend(v.to_le_bytes());
        }
    }
    pub(crate) fn lea(&mut self, d: Reg, s: impl Into<Rm>) { self.lea_w(true, d, s); }
    pub(crate) fn lea_w(&mut self, w: bool, d: Reg, s: impl Into<Rm>) { self.emit(None, w, &[0x8d], d as u8, s); }
    pub(crate) fn ud2(&mut self) { self.code.extend([0x0f, 0x0b]); }
    pub(crate) fn alu(&mut self, w: bool, op: Alu, d: Reg, s: impl Into<Rm>) {
        self.emit(None, w, &[(op as u8) << 3 | 3], d as u8, s);
    }
    pub(crate) fn alu_imm(&mut self, w: bool, op: Alu, d: impl Into<Rm>, imm: i32) {
        if let Ok(imm) = i8::try_from(imm) {
            self.emit(None, w, &[0x83], op as u8, d);
            self.code.push(imm as u8);
        } else {
            self.emit(None, w, &[0x81], op as u8, d);
            self.code.extend(imm.to_le_bytes());
        }
    }
    /// Compare memory with a register.
    pub(crate) fn cmp_mem(&mut self, w: bool, x: Mem, y: Reg) { self.emit(None, w, &[0x39], y as u8, x); }
    pub(crate) fn cmp8_imm(&mut self, x: Mem, imm: i8) {
        self.emit(None, false, &[0x80], Alu::Cmp as u8, x);
        self.code.push(imm as u8);
    }
    /// If what is at `x` is what rax has, atomically replace it with `new`; or else load
    /// it into rax. The flags are those of the comparison.
    pub(crate) fn lock_cmpxchg(&mut self, w: bool, x: Mem, new: Reg) { self.emit(Some(0xf0), w, &[0x0f, 0xb1], new as u8, x); }
    /// Atomically add `r` to what is at `x`, and get what was there.
    pub(crate) fn lock_xadd(&mut self, w: bool, x: Mem, r: Reg) { self.emit(Some(0xf0), w, &[0x0f, 0xc1], r as u8, x); }
    /// Exchange them, atomically.
    pub(crate) fn xchg(&mut self, w: bool, x: Mem, r: Reg) { self.emit(None, w, &[0x87], r as u8, x); }
    /// Assembler::membar(StoreLoad): what is faster than mfence.
    pub(crate) fn store_load_barrier(&mut self) {
        self.code.push(0xf0);
        self.alu_imm(false, Alu::Add, Mem::new(Reg::Rsp, 0), 0);
    }
    pub(crate) fn test(&mut self, w: bool, x: Reg, y: Reg) { self.emit(None, w, &[0x85], y as u8, x); }
    pub(crate) fn test_imm(&mut self, w: bool, x: Reg, imm: i32) {
        self.emit(None, w, &[0xf7], 0, x);
        self.code.extend(imm.to_le_bytes());
    }
    pub(crate) fn imul(&mut self, w: bool, d: Reg, s: impl Into<Rm>) { self.emit(None, w, &[0x0f, 0xaf], d as u8, s); }
    pub(crate) fn imul_imm(&mut self, w: bool, d: Reg, s: Reg, imm: i32) {
        self.emit(None, w, &[0x69], d as u8, s);
        self.code.extend(imm.to_le_bytes());
    }
    /// rax times `s`, into rdx and rax.
    pub(crate) fn imul_wide(&mut self, s: Reg) { self.emit(None, true, &[0xf7], 5, s); }
    pub(crate) fn neg(&mut self, w: bool, d: Reg) { self.emit(None, w, &[0xf7], 3, d); }
    /// lzcnt, tzcnt and popcnt: the opcode after 0f.
    pub(crate) fn count_bits(&mut self, w: bool, op: CountBits, d: Reg, s: impl Into<Rm>) { self.emit(Some(0xf3), w, &[0x0f, op as u8], d as u8, s); }
    pub(crate) fn bswap(&mut self, w: bool, d: Reg) {
        let rex = 0x40 | (w as u8) << 3 | d as u8 >> 3;
        if rex != 0x40 { self.code.push(rex); }
        self.code.extend([0x0f, 0xc8 | d as u8 & 7]);
    }
    /// Sign-extend rax into rdx.
    pub(crate) fn cdq(&mut self, w: bool) { if w { self.code.push(0x48); } self.code.push(0x99); }
    pub(crate) fn idiv(&mut self, w: bool, s: Reg) { self.emit(None, w, &[0xf7], 7, s); }
    pub(crate) fn shift_imm(&mut self, w: bool, k: ShiftKind, d: Reg, n: u8) {
        self.emit(None, w, &[0xc1], k as u8, d);
        self.code.push(n);
    }
    /// Shift by the low bits of rcx.
    pub(crate) fn shift_cl(&mut self, w: bool, k: ShiftKind, d: Reg) { self.emit(None, w, &[0xd3], k as u8, d); }
    pub(crate) fn movsxd(&mut self, d: Reg, s: Reg) { self.emit(None, true, &[0x63], d as u8, s); }
    pub(crate) fn movsx8(&mut self, d: Reg, s: Reg) { self.emit_rex(None, false, Some(s), &[0x0f, 0xbe], d as u8, s.into()); }
    pub(crate) fn movzx8(&mut self, d: Reg, s: Reg) { self.emit_rex(None, false, Some(s), &[0x0f, 0xb6], d as u8, s.into()); }
    pub(crate) fn load_sx8(&mut self, d: Reg, s: Mem) { self.emit(None, false, &[0x0f, 0xbe], d as u8, s); }
    pub(crate) fn load_zx8(&mut self, d: Reg, s: Mem) { self.emit(None, false, &[0x0f, 0xb6], d as u8, s); }
    pub(crate) fn movsx16(&mut self, d: Reg, s: impl Into<Rm>) { self.emit(None, false, &[0x0f, 0xbf], d as u8, s); }
    pub(crate) fn movzx16(&mut self, d: Reg, s: impl Into<Rm>) { self.emit(None, false, &[0x0f, 0xb7], d as u8, s); }
    pub(crate) fn cmov(&mut self, w: bool, cc: Cc, d: Reg, s: impl Into<Rm>) { self.emit(None, w, &[0x0f, 0x40 | cc as u8], d as u8, s); }
    pub(crate) fn setcc(&mut self, cc: Cc, d: Reg) { self.emit_rex(None, false, Some(d), &[0x0f, 0x90 | cc as u8], 0, d.into()); }

    // `double`: f64 instead of f32.

    fn scalar(double: bool) -> Option<u8> { Some(if double { 0xf2 } else { 0xf3 }) }
    pub(crate) fn load_fp(&mut self, double: bool, d: Xmm, s: impl Into<Rm>) { self.emit_sse(Self::scalar(double), false, 0x10, d.0, None, s); }
    pub(crate) fn store_fp(&mut self, double: bool, d: Mem, s: Xmm) { self.emit_sse(Self::scalar(double), false, 0x11, s.0, None, d); }
    /// Store all 16 bytes.
    pub(crate) fn movups(&mut self, d: Mem, s: Xmm) { self.emit_sse(None, false, 0x11, s.0, None, d); }
    pub(crate) fn movaps(&mut self, d: Xmm, s: Xmm) { self.emit_sse(None, false, 0x28, d.0, None, s); }
    pub(crate) fn sse(&mut self, double: bool, op: Sse, d: Xmm, s: impl Into<Rm>) {
        let s = s.into();
        // The root of a value has nothing of the register that it goes to.
        let first = match s { Rm::Reg(x) if op == Sse::Sqrt => Xmm(x), _ => d };
        self.emit_sse(Self::scalar(double), false, op as u8, d.0, Some(first), s);
    }
    /// `d` = `x` op `y`. Without AVX `x` has to be `d`.
    pub(crate) fn sse_to(&mut self, double: bool, op: Sse, d: Xmm, x: Xmm, y: impl Into<Rm>) {
        debug_assert!(self.has_avx || d == x);
        self.emit_sse(Self::scalar(double), false, op as u8, d.0, Some(x), y);
    }
    /// The same with `x` and a mask, for whole registers.
    pub(crate) fn mask_to(&mut self, op: MaskOp, d: Xmm, x: Xmm, mask: u64) {
        debug_assert!(self.has_avx);
        let mask = self.mask(mask);
        self.emit_sse(None, false, op as u8, d.0, Some(x), mask);
    }
    /// Set the flags: all of zero, parity and carry if unordered.
    pub(crate) fn ucomis(&mut self, double: bool, x: Xmm, y: impl Into<Rm>) { self.emit_sse(double.then_some(0x66), false, 0x2e, x.0, None, y); }
    pub(crate) fn andps(&mut self, d: Xmm, s: Xmm) { self.emit_sse(None, false, 0x54, d.0, Some(d), s); }
    /// Round a double to an integer.
    pub(crate) fn roundsd(&mut self, d: Xmm, s: Xmm, mode: u8) {
        if self.has_avx { self.emit_vex(false, VexOp { prefix: Some(0x66), map: 3, opcode: 0x0b }, d.0, s.0, s); }
        else { self.emit(Some(0x66), false, &[0x0f, 0x3a, 0x0b], d.0, s); }
        self.code.push(mode);
    }
    pub(crate) fn xorps(&mut self, d: Xmm, s: Xmm) { self.emit_sse(None, false, 0x57, d.0, Some(d), s); }
    pub(crate) fn cvt_int_to_fp(&mut self, double: bool, w: bool, d: Xmm, s: Reg) { self.emit_sse(Self::scalar(double), w, 0x2a, d.0, Some(d), s); }
    /// Truncate; the smallest integer if the value doesn't fit.
    pub(crate) fn cvt_fp_to_int(&mut self, double: bool, w: bool, d: Reg, s: Xmm) { self.emit_sse(Self::scalar(double), w, 0x2c, d as u8, None, s); }
    /// Convert from a `double` to the other format, or back.
    pub(crate) fn cvt_fp(&mut self, double: bool, d: Xmm, s: Xmm) { self.emit_sse(Self::scalar(double), false, 0x5a, d.0, Some(s), s); }
    pub(crate) fn mov_from_xmm(&mut self, w: bool, d: Reg, s: Xmm) { self.emit_sse(Some(0x66), w, 0x7e, s.0, None, d); }
    pub(crate) fn mov_to_xmm(&mut self, w: bool, d: Xmm, s: Reg) { self.emit_sse(Some(0x66), w, 0x6e, d.0, None, s); }

    /// Store all 32 bytes.
    pub(crate) fn vmovdqu_store(&mut self, d: Mem, s: Xmm) { self.store_vector(32, d, s); }
    pub(crate) fn vpxor(&mut self, d: Xmm, x: Xmm, y: Xmm) { self.vector(true, VexOp { prefix: Some(0x66), map: 1, opcode: 0xef }, d, x, y); }
    /// Of vectors of up to 16 bytes, or of 32. `x`: xmm0 if there is only `y`.
    pub(crate) fn vector(&mut self, is_long: bool, op: VexOp, d: Xmm, x: Xmm, y: Xmm) { self.emit_vex(is_long, op, d.0, x.0, Rm::Reg(y.0)); }
    pub(crate) fn vector_with_memory(&mut self, is_long: bool, op: VexOp, d: Xmm, x: Xmm, y: Mem) { self.emit_vex(is_long, op, d.0, x.0, y); }
    pub(crate) fn vector_from_constant(&mut self, is_long: bool, op: VexOp, d: Xmm, from: Label) { self.emit_vex(is_long, op, d.0, 0, from); }
    /// `reg`: a register, or a part of the opcode.
    pub(crate) fn vector_imm(&mut self, is_long: bool, op: VexOp, reg: u8, first: Xmm, y: Xmm, imm: u8) {
        self.emit_vex(is_long, op, reg, first.0, Rm::Reg(y.0));
        self.code.push(imm);
    }
    /// 4, 8, 16 or 32 bytes, wherever they are.
    pub(crate) fn load_vector(&mut self, bytes: u32, d: Xmm, from: Mem) {
        let (prefix, opcode) = match bytes { 4 => (0x66, 0x6e), 8 => (0xf3, 0x7e), _ => (0xf3, 0x6f) };
        self.emit_vex(bytes == 32, VexOp { prefix: Some(prefix), map: 1, opcode }, d.0, 0, from);
    }
    pub(crate) fn store_vector(&mut self, bytes: u32, to: Mem, s: Xmm) {
        let (prefix, opcode) = match bytes { 4 => (0x66, 0x7e), 8 => (0x66, 0xd6), _ => (0xf3, 0x7f) };
        self.emit_vex(bytes == 32, VexOp { prefix: Some(prefix), map: 1, opcode }, s.0, 0, to);
    }
    /// Instructions without a VEX prefix are slow while upper halves aren't zero.
    pub(crate) fn vzeroupper(&mut self) { self.code.extend([0xc5, 0xf8, 0x77]); }
    /// Get a cache line that will be written.
    pub(crate) fn prefetchw(&mut self, at: Mem) { self.emit(None, false, &[0x0f, 0x0d], 1, at); }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The second time the code is shorter, and a target that was aligned already gets padding.
    #[test]
    fn short_jumps_reach_targets_that_move() {
        for between in 90..140 {
            for before in 0..16 {
                let emit = |is_short| {
                    let mut a = Assembler { is_short, ..Default::default() };
                    let (near, aligned) = (a.new_label(), a.new_label());
                    a.jmp(near);
                    a.data(&[0; 2]);
                    a.bind(near);
                    a.code.resize(a.code.len() + before, 0x90);
                    a.jmp(aligned);
                    a.code.resize(a.code.len() + between, 0x90);
                    a.align(16);
                    a.bind(aligned);
                    a
                };
                emit(emit(vec![]).short_jumps()).finish();
            }
        }
    }

    /// Encodings as GNU as produces them.
    #[test]
    fn test_encodings() {
        let check = |emit: &dyn Fn(&mut Assembler), bytes: &[u8]| {
            let mut a = Assembler::default();
            emit(&mut a);
            assert_eq!(a.finish(), bytes);
        };
        use Reg::*;
        check(&|a| a.count_bits(false, CountBits::Ones, Rax, R9), &[0xf3, 0x41, 0x0f, 0xb8, 0xc1]);
        check(&|a| a.count_bits(true, CountBits::TrailingZeros, R8, Rcx), &[0xf3, 0x4c, 0x0f, 0xbc, 0xc1]);
        check(&|a| a.count_bits(true, CountBits::LeadingZeros, Rdx, Rsi), &[0xf3, 0x48, 0x0f, 0xbd, 0xd6]);
        check(&|a| a.bswap(false, Rdi), &[0x0f, 0xcf]);
        check(&|a| a.bswap(false, R10), &[0x41, 0x0f, 0xca]);
        check(&|a| a.bswap(true, R10), &[0x49, 0x0f, 0xca]);
        check(&|a| a.andps(Xmm(1), Xmm(9)), &[0x41, 0x0f, 0x54, 0xc9]);
        check(&|a| a.roundsd(Xmm(9), Xmm(1), 2), &[0x66, 0x44, 0x0f, 0x3a, 0x0b, 0xc9, 0x02]);
        check(&|a| a.imul_wide(R9), &[0x49, 0xf7, 0xe9]);
        check(&|a| a.test_imm(false, Rbx, 16), &[0xf7, 0xc3, 0x10, 0, 0, 0]);
        check(&|a| a.test_imm(true, R12, -8), &[0x49, 0xf7, 0xc4, 0xf8, 0xff, 0xff, 0xff]);
        check(&|a| a.push(R12), &[0x41, 0x54]);
        check(&|a| a.pop(R15), &[0x41, 0x5f]);
        check(&|a| a.call(R11), &[0x41, 0xff, 0xd3]);
        check(&|a| a.call(Mem::new(Rbx, 0x120)), &[0xff, 0x93, 0x20, 0x01, 0x00, 0x00]);
        check(&|a| a.jmp_to(R10), &[0x41, 0xff, 0xe2]);
        check(&|a| a.jmp_to(Mem::new(Rbx, 8)), &[0xff, 0x63, 0x08]);
        check(&|a| a.push_mem(Mem::new(Rsp, 24)), &[0xff, 0x74, 0x24, 0x18]);
        check(&|a| a.pop_mem(Mem::new(Rsp, 32)), &[0x8f, 0x44, 0x24, 0x20]);
        check(&|a| a.lock_cmpxchg(false, Mem::new(Rsi, 8), R11), &[0xf0, 0x44, 0x0f, 0xb1, 0x5e, 0x08]);
        check(&|a| a.lock_cmpxchg(true, Mem::indexed(Rsi, Rdx, 0, 0), Rcx), &[0xf0, 0x48, 0x0f, 0xb1, 0x0c, 0x16]);
        check(&|a| a.lock_xadd(false, Mem::new(Rsi, 8), R11), &[0xf0, 0x44, 0x0f, 0xc1, 0x5e, 0x08]);
        check(&|a| a.xchg(true, Mem::new(Rsi, 8), Rax), &[0x48, 0x87, 0x46, 0x08]);
        check(&|a| a.mov(true, R15, Rdx), &[0x4c, 0x8b, 0xfa]);
        check(&|a| a.mov(false, Rsi, Mem::new(Rax, 0)), &[0x8b, 0x30]);
        check(&|a| a.mov(true, R8, Mem::new(Rax, 24)), &[0x4c, 0x8b, 0x40, 0x18]);
        check(&|a| a.mov(true, Rax, Mem::new(R13, 0)), &[0x49, 0x8b, 0x45, 0x00]);
        check(&|a| a.mov(true, Rax, Mem::new(R12, 0)), &[0x49, 0x8b, 0x04, 0x24]);
        check(&|a| a.store(true, Mem::new(Rsp, 8), R13), &[0x4c, 0x89, 0x6c, 0x24, 0x08]);
        check(&|a| a.store_imm(false, Mem::new(Rsp, 8), 7), &[0xc7, 0x44, 0x24, 0x08, 0x07, 0x00, 0x00, 0x00]);
        check(&|a| a.mov(true, Rax, Mem::new(Rbx, 256)), &[0x48, 0x8b, 0x83, 0x00, 0x01, 0x00, 0x00]);
        check(&|a| a.mov_imm(R9, 5), &[0x41, 0xb9, 0x05, 0x00, 0x00, 0x00]);
        check(&|a| a.mov_imm(Rax, -1), &[0x48, 0xc7, 0xc0, 0xff, 0xff, 0xff, 0xff]);
        check(&|a| a.mov_imm(R10, 1 << 40), &[0x49, 0xba, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00]);
        check(&|a| a.lea(Rsp, Mem::new(Rbp, -40)), &[0x48, 0x8d, 0x65, 0xd8]);
        check(&|a| a.alu(false, Alu::Add, Rax, Mem::new(Rsp, 16)), &[0x03, 0x44, 0x24, 0x10]);
        check(&|a| a.alu(true, Alu::Cmp, R9, Mem::new(Rsp, 16)), &[0x4c, 0x3b, 0x4c, 0x24, 0x10]);
        check(&|a| a.alu_imm(true, Alu::Sub, Rsp, 32), &[0x48, 0x83, 0xec, 0x20]);
        check(&|a| a.alu_imm(false, Alu::And, Rcx, 1000), &[0x81, 0xe1, 0xe8, 0x03, 0x00, 0x00]);
        check(&|a| a.alu_imm(false, Alu::Cmp, Mem::new(R10, 0), 0), &[0x41, 0x83, 0x3a, 0x00]);
        check(&|a| a.test(true, R8, R8), &[0x4d, 0x85, 0xc0]);
        check(&|a| a.imul(false, R14, Mem::new(Rsp, 0)), &[0x44, 0x0f, 0xaf, 0x34, 0x24]);
        check(&|a| a.imul_imm(true, Rdx, R9, 1000), &[0x49, 0x69, 0xd1, 0xe8, 0x03, 0x00, 0x00]);
        check(&|a| a.neg(false, R11), &[0x41, 0xf7, 0xdb]);
        check(&|a| a.cdq(true), &[0x48, 0x99]);
        check(&|a| a.idiv(true, R9), &[0x49, 0xf7, 0xf9]);
        check(&|a| a.shift_imm(false, ShiftKind::Shl, Rbx, 3), &[0xc1, 0xe3, 0x03]);
        check(&|a| a.shift_cl(true, ShiftKind::Sar, R13), &[0x49, 0xd3, 0xfd]);
        check(&|a| a.movsxd(R8, Rcx), &[0x4c, 0x63, 0xc1]);
        check(&|a| a.movsx8(Rax, Rsi), &[0x40, 0x0f, 0xbe, 0xc6]);
        check(&|a| a.movsx8(Rax, Rcx), &[0x0f, 0xbe, 0xc1]);
        check(&|a| a.movzx8(R9, Rdi), &[0x44, 0x0f, 0xb6, 0xcf]);
        check(&|a| a.movsx16(R9, Rsi), &[0x44, 0x0f, 0xbf, 0xce]);
        check(&|a| a.movzx16(Rdi, R8), &[0x41, 0x0f, 0xb7, 0xf8]);
        check(&|a| a.setcc(Cc::NotEqual, Rdi), &[0x40, 0x0f, 0x95, 0xc7]);
        check(&|a| a.load_fp(false, Xmm(1), Mem::new(Rax, 8)), &[0xf3, 0x0f, 0x10, 0x48, 0x08]);
        check(&|a| a.store_fp(true, Mem::new(Rsp, 8), Xmm(9)), &[0xf2, 0x44, 0x0f, 0x11, 0x4c, 0x24, 0x08]);
        check(&|a| a.movaps(Xmm(9), Xmm(2)), &[0x44, 0x0f, 0x28, 0xca]);
        check(&|a| a.sse(true, Sse::Sub, Xmm(3), Xmm(12)), &[0xf2, 0x41, 0x0f, 0x5c, 0xdc]);
        check(&|a| a.sse(false, Sse::Mul, Xmm(10), Mem::new(Rsp, 8)), &[0xf3, 0x44, 0x0f, 0x59, 0x54, 0x24, 0x08]);
        check(&|a| a.ucomis(true, Xmm(1), Xmm(8)), &[0x66, 0x41, 0x0f, 0x2e, 0xc8]);
        check(&|a| a.ucomis(false, Xmm(1), Xmm(2)), &[0x0f, 0x2e, 0xca]);
        check(&|a| a.xorps(Xmm(4), Xmm(15)), &[0x41, 0x0f, 0x57, 0xe7]);
        check(&|a| a.vmovdqu_store(Mem::new(Rax, 16), Xmm(15)), &[0xc5, 0x7e, 0x7f, 0x78, 0x10]);
        check(&|a| a.vmovdqu_store(Mem::indexed(Rax, R10, 0, 48), Xmm(15)), &[0xc4, 0x21, 0x7e, 0x7f, 0x7c, 0x10, 0x30]);
        check(&|a| a.vpxor(Xmm(15), Xmm(15), Xmm(15)), &[0xc4, 0x41, 0x05, 0xef, 0xff]);
        check(&|a| a.vpxor(Xmm(1), Xmm(2), Xmm(3)), &[0xc5, 0xed, 0xef, 0xcb]);
        check(&|a| a.prefetchw(Mem::new(R10, 256)), &[0x41, 0x0f, 0x0d, 0x8a, 0x00, 0x01, 0x00, 0x00]);
        check(&|a| a.cvt_int_to_fp(true, true, Xmm(8), Rdi), &[0xf2, 0x4c, 0x0f, 0x2a, 0xc7]);
        check(&|a| a.cvt_int_to_fp(false, false, Xmm(0), R9), &[0xf3, 0x41, 0x0f, 0x2a, 0xc1]);
        check(&|a| a.cvt_fp_to_int(true, true, R9, Xmm(3)), &[0xf2, 0x4c, 0x0f, 0x2c, 0xcb]);
        check(&|a| a.cvt_fp(false, Xmm(2), Xmm(9)), &[0xf3, 0x41, 0x0f, 0x5a, 0xd1]);
        check(&|a| a.mov_from_xmm(true, Rax, Xmm(0)), &[0x66, 0x48, 0x0f, 0x7e, 0xc0]);
        check(&|a| a.mov_to_xmm(true, Xmm(15), R10), &[0x66, 0x4d, 0x0f, 0x6e, 0xfa]);
        check(&|a| a.load_zx8(R10, Mem::new(Rsi, 64)), &[0x44, 0x0f, 0xb6, 0x56, 0x40]);
        check(&|a| a.load_sx8(Rax, Mem::indexed(Rdx, R9, 0, 16)), &[0x42, 0x0f, 0xbe, 0x44, 0x0a, 0x10]);
        check(&|a| a.movzx16(Rcx, Mem::indexed(R13, Rbx, 1, 0)), &[0x41, 0x0f, 0xb7, 0x4c, 0x5d, 0x00]);
        check(&|a| a.movsx16(R8, Mem::indexed(Rbp, Rax, 1, 16)), &[0x44, 0x0f, 0xbf, 0x44, 0x45, 0x10]);
        check(&|a| a.mov(true, R12, Mem::indexed(R12, R12, 3, 300)), &[0x4f, 0x8b, 0xa4, 0xe4, 0x2c, 0x01, 0x00, 0x00]);
        check(&|a| a.mov(false, Rax, Mem::indexed(Rax, Rcx, 2, 0)), &[0x8b, 0x04, 0x88]);
        check(&|a| a.store8(Mem::new(Rsi, 12), Rdi), &[0x40, 0x88, 0x7e, 0x0c]);
        check(&|a| a.store8(Mem::new(Rsi, 12), Rax), &[0x88, 0x46, 0x0c]);
        check(&|a| a.store8(Mem::indexed(R8, Rcx, 0, 16), R11), &[0x45, 0x88, 0x5c, 0x08, 0x10]);
        check(&|a| a.store16(Mem::new(Rsp, 2), R9), &[0x66, 0x44, 0x89, 0x4c, 0x24, 0x02]);
        check(&|a| a.store8_imm(Mem::new(R10, 0), 1), &[0x41, 0xc6, 0x02, 0x01]);
        check(&|a| a.store16_imm(Mem::new(Rdi, 14), -300), &[0x66, 0xc7, 0x47, 0x0e, 0xd4, 0xfe]);
        check(&|a| a.store_imm(true, Mem::new(Rbx, 8), 0), &[0x48, 0xc7, 0x43, 0x08, 0x00, 0x00, 0x00, 0x00]);
        check(&|a| a.cmp_mem(false, Mem::new(Rsi, 12), R9), &[0x44, 0x39, 0x4e, 0x0c]);
        check(&|a| a.cmp_mem(true, Mem::indexed(Rdx, R10, 3, 400), Rcx), &[0x4a, 0x39, 0x8c, 0xd2, 0x90, 0x01, 0x00, 0x00]);
        check(&|a| a.cmp8_imm(Mem::new(R11, 200), 8), &[0x41, 0x80, 0xbb, 0xc8, 0x00, 0x00, 0x00, 0x08]);
        check(&|a| a.store_load_barrier(), &[0xf0, 0x83, 0x04, 0x24, 0x00]);
        check(&|a| a.movups(Mem::indexed(Rax, R10, 0, 0), Xmm(15)), &[0x46, 0x0f, 0x11, 0x3c, 0x10]);
        check(&|a| a.movups(Mem::new(R13, 16), Xmm(15)), &[0x45, 0x0f, 0x11, 0x7d, 0x10]);
        check(&|a| a.lea(R10, Mem::indexed(R14, R11, 2, 16)), &[0x4f, 0x8d, 0x54, 0x9e, 0x10]);
    }

    #[test]
    fn test_labels() {
        let mut a = Assembler::default();
        let (back, forward) = (a.new_label(), a.new_label());
        a.bind(back);
        a.jcc(Cc::Equal, forward);
        a.jmp(back);
        let c = a.constant(0x1122334455667788);
        a.load_fp(true, Xmm(1), c);
        a.bind(forward);
        a.ret();
        assert_eq!(a.finish(), [0x0f, 0x84, 10, 0, 0, 0, 0xeb, 0xf8, 0xf2, 0x0f, 0x10, 0x0d, 8, 0, 0, 0, 0xc3,
            0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11]);
    }

    #[test]
    fn vectors() {
        use Reg::*;
        let check = |emit: &dyn Fn(&mut Assembler), bytes: &[u8]| { let mut a = Assembler::default(); emit(&mut a); assert_eq!(a.finish(), bytes); };
        check(&|a| a.vector(true, VexOp { prefix: Some(0x66), map: 2, opcode: 0x40 }, Xmm(9), Xmm(2), Xmm(12)), &[0xc4, 0x42, 0x6d, 0x40, 0xcc]);
        check(&|a| a.vector(false, VexOp { prefix: None, map: 1, opcode: 0x58 }, Xmm(1), Xmm(2), Xmm(3)), &[0xc5, 0xe8, 0x58, 0xcb]);
        check(&|a| a.vector(true, VexOp { prefix: Some(0x66), map: 2, opcode: 0x25 }, Xmm(10), Xmm(0), Xmm(3)), &[0xc4, 0x62, 0x7d, 0x25, 0xd3]);
        check(&|a| a.vector(true, VexOp::MOVE, Xmm(1), Xmm(0), Xmm(3)), &[0xc5, 0xfd, 0x6f, 0xcb]);
        check(&|a| a.vector_imm(true, VexOp { prefix: Some(0x66), map: 1, opcode: 0x72 }, 6, Xmm(9), Xmm(3), 5), &[0xc5, 0xb5, 0x72, 0xf3, 0x05]);
        check(&|a| a.vector_imm(true, VexOp { prefix: Some(0x66), map: 1, opcode: 0x73 }, 2, Xmm(1), Xmm(12), 7), &[0xc4, 0xc1, 0x75, 0x73, 0xd4, 0x07]);
        check(&|a| a.vector_imm(true, VexOp { prefix: Some(0x66), map: 3, opcode: 0x39 }, 9, Xmm(0), Xmm(2), 1), &[0xc4, 0x63, 0x7d, 0x39, 0xca, 0x01]);
        check(&|a| a.vector_imm(false, VexOp { prefix: Some(0x66), map: 1, opcode: 0x70 }, 3, Xmm(0), Xmm(9), 14), &[0xc4, 0xc1, 0x79, 0x70, 0xd9, 0x0e]);
        check(&|a| a.load_vector(4, Xmm(9), Mem::new(Rax, 8)), &[0xc5, 0x79, 0x6e, 0x48, 0x08]);
        check(&|a| a.load_vector(8, Xmm(1), Mem::indexed(Rax, R10, 0, 48)), &[0xc4, 0xa1, 0x7a, 0x7e, 0x4c, 0x10, 0x30]);
        check(&|a| a.load_vector(16, Xmm(1), Mem::new(Rax, 8)), &[0xc5, 0xfa, 0x6f, 0x48, 0x08]);
        check(&|a| a.load_vector(32, Xmm(1), Mem::new(R9, 8)), &[0xc4, 0xc1, 0x7e, 0x6f, 0x49, 0x08]);
        check(&|a| a.store_vector(4, Mem::new(Rax, 8), Xmm(1)), &[0xc5, 0xf9, 0x7e, 0x48, 0x08]);
        check(&|a| a.store_vector(8, Mem::new(Rax, 8), Xmm(9)), &[0xc5, 0x79, 0xd6, 0x48, 0x08]);
        check(&|a| a.store_vector(16, Mem::new(Rax, 8), Xmm(1)), &[0xc5, 0xfa, 0x7f, 0x48, 0x08]);
        // The instructions for single values with a VEX prefix.
        let check = |emit: &dyn Fn(&mut Assembler), bytes: &[u8]| { let mut a = Assembler { has_avx: true, ..Default::default() }; emit(&mut a); assert_eq!(a.finish(), bytes); };
        check(&|a| a.load_fp(false, Xmm(1), Mem::new(Rax, 8)), &[0xc5, 0xfa, 0x10, 0x48, 0x08]);
        check(&|a| a.store_fp(true, Mem::new(Rsp, 8), Xmm(9)), &[0xc5, 0x7b, 0x11, 0x4c, 0x24, 0x08]);
        check(&|a| a.movaps(Xmm(9), Xmm(2)), &[0xc5, 0x78, 0x28, 0xca]);
        check(&|a| a.sse(true, Sse::Sub, Xmm(3), Xmm(12)), &[0xc4, 0xc1, 0x63, 0x5c, 0xdc]);
        check(&|a| a.sse(true, Sse::Sqrt, Xmm(3), Xmm(2)), &[0xc5, 0xeb, 0x51, 0xda]);
        check(&|a| a.sse(false, Sse::Mul, Xmm(10), Mem::new(Rsp, 8)), &[0xc5, 0x2a, 0x59, 0x54, 0x24, 0x08]);
        check(&|a| a.ucomis(true, Xmm(1), Xmm(8)), &[0xc4, 0xc1, 0x79, 0x2e, 0xc8]);
        check(&|a| a.xorps(Xmm(4), Xmm(15)), &[0xc4, 0xc1, 0x58, 0x57, 0xe7]);
        check(&|a| a.andps(Xmm(1), Xmm(9)), &[0xc4, 0xc1, 0x70, 0x54, 0xc9]);
        check(&|a| a.roundsd(Xmm(9), Xmm(1), 2), &[0xc4, 0x63, 0x71, 0x0b, 0xc9, 0x02]);
        check(&|a| a.cvt_int_to_fp(true, true, Xmm(8), Rdi), &[0xc4, 0x61, 0xbb, 0x2a, 0xc7]);
        check(&|a| a.cvt_int_to_fp(false, false, Xmm(0), R9), &[0xc4, 0xc1, 0x7a, 0x2a, 0xc1]);
        check(&|a| a.cvt_fp_to_int(true, true, R9, Xmm(3)), &[0xc4, 0x61, 0xfb, 0x2c, 0xcb]);
        check(&|a| a.cvt_fp(false, Xmm(2), Xmm(9)), &[0xc4, 0xc1, 0x32, 0x5a, 0xd1]);
        check(&|a| a.mov_from_xmm(true, Rax, Xmm(0)), &[0xc4, 0xe1, 0xf9, 0x7e, 0xc0]);
        check(&|a| a.mov_to_xmm(false, Xmm(15), R10), &[0xc4, 0x41, 0x79, 0x6e, 0xfa]);
        check(&|a| a.mov_to_xmm(true, Xmm(1), Rax), &[0xc4, 0xe1, 0xf9, 0x6e, 0xc8]);
    }
}
