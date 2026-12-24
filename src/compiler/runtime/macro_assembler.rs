//! What the code of both compilers has in common (macroAssembler_x86.cpp, and stubs of
//! sharedRuntime_x86_64.cpp).

use super::adapters::THREAD;
use super::deoptimization::run_unpacked_frame;
use super::exceptions::{throw_stack_overflow, unwind_exception};
use super::frames::CompiledState;
use super::vm_calls::VmCall;
use super::Environment;
use crate::class_loader::class_file::{ClassFile, PRIMARY_SUPER_LIMIT};
use crate::compiler::asm::x86_64::{Alu, Assembler, Cc, Label, Mem, Reg, ShiftKind, Xmm};
use crate::runtime::arena::{Tlab, INSTANCE_HEADER_SLOTS, MAX_TLAB_SLOTS, OBJ_HEADER_SLOTS};
use crate::runtime::cardtable::{byte_map_base, CARD_SHIFT, DIRTY};
use crate::runtime::compressed_oops;
use crate::runtime::jvm::JavaThread;
use crate::runtime::sync::LockStack;
use crate::runtime::types::{ElemType, Oop, Slot};
use std::mem::{offset_of, size_of};
use std::ops::Range;

/// Neither compiler keeps a value in these.
pub(crate) const SCRATCH: Reg = Reg::R10;
pub(crate) const FPU_SCRATCH: Xmm = Xmm(15);

const EXCEPTION_OOP: Mem = Mem::new(THREAD, (offset_of!(JavaThread, compiled) + offset_of!(CompiledState, exception_oop)) as i32);
pub(crate) const THREAD_OBJECT_OFFSET: i32 = offset_of!(JavaThread, thread_obj) as i32;
const LOCK_STACK: i32 = (offset_of!(JavaThread, lock_stack) + offset_of!(LockStack, elems)) as i32;
const LOCK_STACK_TOP: Mem = Mem::new(THREAD, (offset_of!(JavaThread, lock_stack) + offset_of!(LockStack, top)) as i32);
const MARK_OFFSET: i32 = offset_of!(Oop, hash) as i32;
pub(crate) const KLASS_OFFSET: i32 = offset_of!(Oop, klass) as i32;
pub(crate) const ARRAY_LENGTH_OFFSET: i32 = offset_of!(Oop, len) as i32;
const SUPER_DEPTH_OFFSET: i32 = offset_of!(ClassFile, super_depth) as i32;
pub(crate) const PRIMARY_SUPERS_OFFSET: i32 = offset_of!(ClassFile, primary_supers) as i32;
const SECONDARY_SUPER_CACHE_OFFSET: i32 = offset_of!(ClassFile, secondary_super_cache) as i32;
const TLAB_TOP: Mem = Mem::new(THREAD, (offset_of!(JavaThread, tlab) + offset_of!(Tlab, top)) as i32);
const TLAB_END: Mem = Mem::new(THREAD, (offset_of!(JavaThread, tlab) + offset_of!(Tlab, end)) as i32);
const HEADER_BYTES: i32 = (OBJ_HEADER_SLOTS * size_of::<Slot>()) as i32;
/// Objects take multiples of this. The header of an instance is as large.
const OBJECT_ALIGNMENT: i32 = 1 << compressed_oops::SHIFT;
const INSTANCE_HEADER_BYTES: i32 = (INSTANCE_HEADER_SLOTS * size_of::<Slot>()) as i32;
/// Clear up to this many bytes without a loop.
const UNROLLED_CLEAR: i32 = 64;
/// AllocatePrefetchDistance and AllocatePrefetchStepSize, as VM_Version sets them for Intel.
const PREFETCH_DISTANCE: i32 = 256;
const CACHE_LINE: i32 = 64;
const PAGE_SIZE: i32 = 4096;
const POLLING_PAGE: Mem = Mem::new(THREAD, (offset_of!(JavaThread, compiled) + offset_of!(CompiledState, polling_page)) as i32);
const STACK_LIMIT: Mem = Mem::new(THREAD, (offset_of!(JavaThread, compiled) + offset_of!(CompiledState, stack_limit)) as i32);

impl Assembler {
    /// MacroAssembler::safepoint_poll: a read that faults if the VM wants a safepoint. Gives
    /// where that is (relocInfo::poll_type).
    pub(crate) fn safepoint_poll(&mut self) -> Range<usize> {
        self.mov(true, SCRATCH, POLLING_PAGE);
        let start = self.position();
        // HotSpot has a test with rax: that needs an ALU too, and small loops notice.
        self.mov(false, SCRATCH, Mem::new(SCRATCH, 0));
        start..self.position()
    }

    /// MacroAssembler::verified_entry: `size` bytes, besides the return address and rbp. What
    /// to do if the stack isn't large enough is for `stack_overflow`. What a method takes that
    /// calls no other is part of the zone below the limit.
    pub(crate) fn build_frame(&mut self, size: i32, calls_methods: bool) -> Option<Label> {
        let overflow = (size >= PAGE_SIZE || calls_methods).then(|| {
            let overflow = self.new_label();
            self.alu(true, Alu::Cmp, Reg::Rsp, STACK_LIMIT);
            self.jcc(Cc::Below, overflow);
            overflow
        });
        self.push(Reg::Rbp);
        if size > 0 { self.alu_imm(true, Alu::Sub, Reg::Rsp, size); }
        overflow
    }
    pub(crate) fn remove_frame(&mut self, size: i32) {
        if size > 0 { self.alu_imm(true, Alu::Add, Reg::Rsp, size); }
        self.pop(Reg::Rbp);
    }
    pub(crate) fn jump_to_address(&mut self, address: usize) {
        self.mov_imm(SCRATCH, address as i64);
        self.jmp_to(SCRATCH);
    }
    /// The frame of the method isn't there yet.
    pub(crate) fn stack_overflow(&mut self, overflow: Label) {
        self.bind(overflow);
        self.jump_to_address(throw_stack_overflow as usize);
    }

    /// Where the frame is left if an exception is pending, and where it is left for the
    /// interpreter (emit_deopt_handler).
    pub(crate) fn frame_exits(&mut self, size: i32, env: &Environment) -> (usize, usize) {
        let unwind = self.position();
        self.remove_frame(size);
        self.jump_to_address(unwind_exception as usize);
        let deoptimization = self.position();
        // Any register can have a value of the frame or the result of a call.
        let stub = self.constant(env.stub(VmCall::FetchUnrollInfo) as u64);
        self.call(stub);
        self.remove_frame(size);
        self.jump_to_address(run_unpacked_frame as usize);
        (unwind, deoptimization)
    }

    /// The slow path of a conversion to an integer that got the least number, which is right
    /// for one below zero.
    pub(crate) fn saturate(&mut self, double: bool, w: bool, src: Xmm, dst: Reg, back: Label) {
        let not_nan = self.new_label();
        self.xorps(FPU_SCRATCH, FPU_SCRATCH);
        self.ucomis(double, src, FPU_SCRATCH);
        self.jcc(Cc::NoParity, not_nan);
        self.mov_imm(dst, 0);
        self.jmp(back);
        self.bind(not_nan);
        self.jcc(Cc::Below, back);
        self.mov_imm(dst, if w { i64::MAX } else { i32::MAX as i64 });
        self.jmp(back);
    }

    /// corrected_idivl: rax by `divisor`. The least number divided by -1 overflows, for which
    /// the instruction traps.
    pub(crate) fn divide(&mut self, w: bool, divisor: Reg, can_overflow: bool) {
        let special = self.new_label();
        if can_overflow {
            let normal = self.new_label();
            if w {
                self.mov_imm(SCRATCH, i64::MIN);
                self.alu(true, Alu::Cmp, Reg::Rax, SCRATCH);
            } else {
                self.alu_imm(false, Alu::Cmp, Reg::Rax, i32::MIN);
            }
            self.jcc(Cc::NotEqual, normal);
            self.alu(false, Alu::Xor, Reg::Rdx, Reg::Rdx);
            self.alu_imm(w, Alu::Cmp, divisor, -1);
            self.jcc(Cc::Equal, special);
            self.bind(normal);
        }
        self.cdq(w);
        self.idiv(w, divisor);
        self.bind(special);
    }
}

/// Objects and their locks, as both compilers handle them.
impl Assembler {
    /// C1_MacroAssembler::lock_object, MacroAssembler::lightweight_lock: go to `slow` if the VM
    /// has to do it. Locking an object again is left to it. Changes rax.
    pub(crate) fn lock_object(&mut self, obj: Reg, temp: Reg, slow: Label) {
        let mark = Mem::new(obj, MARK_OFFSET);
        self.mov(true, SCRATCH, LOCK_STACK_TOP);
        self.alu_imm(true, Alu::Cmp, SCRATCH, LockStack::CAPACITY as i32);
        self.jcc(Cc::Equal, slow);
        self.mov(false, Reg::Rax, mark);
        self.mov(false, temp, Reg::Rax);
        self.alu_imm(false, Alu::And, temp, Oop::LOCK_MASK as i32);
        const { assert!(Oop::UNLOCKED == 0) };
        self.jcc(Cc::NotEqual, slow);
        self.mov(false, temp, Reg::Rax);
        self.alu_imm(false, Alu::Or, temp, Oop::FAST_LOCKED as i32);
        self.lock_cmpxchg(false, mark, temp);
        self.jcc(Cc::NotEqual, slow);
        self.store(true, Mem::indexed(THREAD, SCRATCH, 3, LOCK_STACK), obj);
        self.alu_imm(true, Alu::Add, LOCK_STACK_TOP, 1);
    }
    /// C1_MacroAssembler::unlock_object, MacroAssembler::lightweight_unlock, for an object that
    /// is locked last and once. Changes rax.
    pub(crate) fn unlock_object(&mut self, obj: Reg, temp: Reg, slow: Label) {
        let mark = Mem::new(obj, MARK_OFFSET);
        self.mov(true, SCRATCH, LOCK_STACK_TOP);
        self.test(true, SCRATCH, SCRATCH);
        self.jcc(Cc::Equal, slow);
        self.cmp_mem(true, Mem::indexed(THREAD, SCRATCH, 3, LOCK_STACK - 8), obj);
        self.jcc(Cc::NotEqual, slow);
        // If there is only one, this compares something else: whatever it is, the VM
        // knows better.
        self.cmp_mem(true, Mem::indexed(THREAD, SCRATCH, 3, LOCK_STACK - 16), obj);
        self.jcc(Cc::Equal, slow);
        self.mov(false, Reg::Rax, mark);
        self.mov(false, temp, Reg::Rax);
        self.alu_imm(false, Alu::And, temp, Oop::LOCK_MASK as i32);
        self.alu_imm(false, Alu::Cmp, temp, Oop::FAST_LOCKED as i32);
        self.jcc(Cc::NotEqual, slow);
        self.mov(false, temp, Reg::Rax);
        self.alu_imm(false, Alu::And, temp, !Oop::LOCK_MASK as i32);
        self.lock_cmpxchg(false, mark, temp);
        self.jcc(Cc::NotEqual, slow);
        self.alu_imm(true, Alu::Sub, LOCK_STACK_TOP, 1);
    }

    /// PhaseMacroExpand::prefetch_allocation: what comes next will be written soon. SCRATCH is
    /// the new top.
    fn prefetch_allocation(&mut self, lines: i32) {
        for i in 0..lines { self.prefetchw(Mem::new(SCRATCH, PREFETCH_DISTANCE + i * CACHE_LINE)); }
    }

    /// C1_MacroAssembler::allocate_object: go to `slow` if the TLAB has no room.
    pub(crate) fn allocate_object(&mut self, klass: *const ClassFile, dst: Reg, prefetch_lines: i32, slow: Label) {
        // SAFETY: classes stay.
        let slots = unsafe { &*klass }.size_if_known().expect("a class that can have instances");
        let size = JavaThread::bytes_of_slots(slots) as i32;
        self.mov(true, dst, TLAB_TOP);
        self.lea(SCRATCH, Mem::new(dst, size));
        self.alu(true, Alu::Cmp, SCRATCH, TLAB_END);
        self.jcc(Cc::Above, slow);
        self.store(true, TLAB_TOP, SCRATCH);
        self.prefetch_allocation(prefetch_lines);
        let body = size - INSTANCE_HEADER_BYTES;
        if body >= 16 { self.xorps(FPU_SCRATCH, FPU_SCRATCH); }
        if body <= UNROLLED_CLEAR {
            for at in (INSTANCE_HEADER_BYTES..size - 8).step_by(16) { self.movups(Mem::new(dst, at), FPU_SCRATCH); }
            if body % 16 != 0 { self.store_imm(true, Mem::new(dst, size - 8), 0); }
        } else {
            if body % 16 != 0 { self.store_imm(true, Mem::new(dst, INSTANCE_HEADER_BYTES), 0); }
            self.mov_imm(SCRATCH, (size - HEADER_BYTES) as i64);
            self.clear_body(dst);
        }
        self.store_header(klass, dst);
    }

    /// The class, and Oop::PROTOTYPE in the half after it.
    fn store_header(&mut self, klass: *const ClassFile, dst: Reg) {
        match i32::try_from(klass as i64) {
            Ok(klass) => self.store_imm(true, Mem::new(dst, KLASS_OFFSET), klass),
            Err(_) => { self.mov_imm(SCRATCH, klass as i64); self.store(true, Mem::new(dst, KLASS_OFFSET), SCRATCH); }
        }
    }

    /// MacroAssembler::clear_mem: clear as many bytes as SCRATCH says after an array's
    /// header, a multiple of 8 but not 0. If it isn't one of 16, the 8 bytes before them, too.
    /// FPU_SCRATCH is 0.
    fn clear_body(&mut self, obj: Reg) {
        let [more, done] = [self.new_label(), self.new_label()];
        if std::arch::is_x86_feature_detected!("avx2") {
            let large = self.new_label();
            self.alu_imm(true, Alu::Cmp, SCRATCH, UNROLLED_CLEAR);
            self.jcc(Cc::BelowEqual, more);
            self.vpxor(FPU_SCRATCH, FPU_SCRATCH, FPU_SCRATCH);
            self.alu_imm(true, Alu::Sub, SCRATCH, 64);
            self.align(16);
            self.bind(large);
            for at in [32, 0] { self.vmovdqu_store(Mem::indexed(obj, SCRATCH, 0, HEADER_BYTES + at), FPU_SCRATCH); }
            self.alu_imm(true, Alu::Sub, SCRATCH, 64);
            self.jcc(Cc::AboveEqual, large);
            self.vzeroupper();
            self.alu_imm(true, Alu::Add, SCRATCH, 64);
            self.jcc(Cc::Equal, done);
        }
        self.bind(more);
        self.movups(Mem::indexed(obj, SCRATCH, 0, HEADER_BYTES - 16), FPU_SCRATCH);
        self.alu_imm(true, Alu::Sub, SCRATCH, 16);
        self.jcc(Cc::Greater, more);
        self.bind(done);
    }

    /// C1_MacroAssembler::allocate_array. `length` isn't `dst`.
    pub(crate) fn allocate_array(&mut self, klass: *const ClassFile, length: Reg, dst: Reg, prefetch_lines: i32, is_zeroed: bool, slow: Label) {
        // SAFETY: classes stay.
        let elem = unsafe { &*klass }.array_elem;
        let max_length = (MAX_TLAB_SLOTS - OBJ_HEADER_SLOTS) as i32 * size_of::<Slot>() as i32 / size_of_elem(elem);
        // Negative ones are above it as well.
        self.alu_imm(false, Alu::Cmp, length, max_length);
        self.jcc(Cc::Above, slow);
        self.mov(false, SCRATCH, length);
        if elem.log2_size() > 0 { self.shift_imm(true, ShiftKind::Shl, SCRATCH, elem.log2_size() as u8); }
        self.alu_imm(true, Alu::Add, SCRATCH, elem.base_offset() as i32 + OBJECT_ALIGNMENT - 1);
        self.alu_imm(true, Alu::And, SCRATCH, -OBJECT_ALIGNMENT);
        self.mov(true, dst, TLAB_TOP);
        self.alu(true, Alu::Add, SCRATCH, dst);
        self.alu(true, Alu::Cmp, SCRATCH, TLAB_END);
        self.jcc(Cc::Above, slow);
        self.store(true, TLAB_TOP, SCRATCH);
        self.prefetch_allocation(prefetch_lines);
        if is_zeroed {
            self.alu(true, Alu::Sub, SCRATCH, dst);
            let cleared = self.new_label();
            // The first elements can be in the header's second half.
            if (elem.base_offset() as i32) < HEADER_BYTES { self.store_imm(true, Mem::new(dst, INSTANCE_HEADER_BYTES), 0); }
            self.alu_imm(true, Alu::Sub, SCRATCH, HEADER_BYTES);
            self.jcc(Cc::Equal, cleared);
            self.xorps(FPU_SCRATCH, FPU_SCRATCH);
            self.clear_body(dst);
            self.bind(cleared);
        }
        self.store_header(klass, dst);
        self.store(false, Mem::new(dst, ARRAY_LENGTH_OFFSET), length);
    }

    /// MacroAssembler::check_klass_subtype_fast_path: go to `yes` if the class in
    /// `sub` is a subtype, to `unknown` if the VM has to find out, and on here if it
    /// isn't one.
    pub(crate) fn subtype_check(&mut self, sub: Reg, target: *const ClassFile, yes: Label, unknown: Label) {
        // SAFETY: classes stay.
        let sup = unsafe { &*target };
        self.mov_imm(SCRATCH, target as i64);
        self.alu(true, Alu::Cmp, sub, SCRATCH);
        self.jcc(Cc::Equal, yes);
        if sup.is_array_klass { return self.jmp(unknown); }
        match sup.super_depth_if_built() {
            Some(depth) if (depth as usize) < PRIMARY_SUPER_LIMIT => {
                self.cmp8_imm(Mem::new(sub, SUPER_DEPTH_OFFSET), PRIMARY_SUPER_LIMIT as i8);
                // The supers of the class aren't known yet.
                self.jcc(Cc::Above, unknown);
                self.cmp_mem(true, Mem::new(sub, PRIMARY_SUPERS_OFFSET + 8 * depth as i32), SCRATCH);
                self.jcc(Cc::Equal, yes);
            }
            _ => {
                self.cmp_mem(true, Mem::new(sub, SECONDARY_SUPER_CACHE_OFFSET), SCRATCH);
                self.jcc(Cc::Equal, yes);
                self.jmp(unknown);
            }
        }
    }

    /// The same for a class known at run time only, in `sup`.
    pub(crate) fn klass_subtype_check(&mut self, sub: Reg, sup: Reg, yes: Label, unknown: Label) {
        let (secondary, no) = (self.new_label(), self.new_label());
        self.alu(true, Alu::Cmp, sub, sup);
        self.jcc(Cc::Equal, yes);
        self.cmp8_imm(Mem::new(sup, offset_of!(ClassFile, is_array_klass) as i32), 0);
        self.jcc(Cc::NotEqual, unknown);
        self.cmp8_imm(Mem::new(sub, SUPER_DEPTH_OFFSET), PRIMARY_SUPER_LIMIT as i8);
        self.jcc(Cc::Above, unknown);
        self.load_zx8(SCRATCH, Mem::new(sup, SUPER_DEPTH_OFFSET));
        self.alu_imm(false, Alu::Cmp, SCRATCH, PRIMARY_SUPER_LIMIT as i32);
        self.jcc(Cc::AboveEqual, secondary);
        self.cmp_mem(true, Mem::indexed(sub, SCRATCH, 3, PRIMARY_SUPERS_OFFSET), sup);
        self.jcc(Cc::Equal, yes);
        self.jmp(no);
        self.bind(secondary);
        self.cmp_mem(true, Mem::new(sub, SECONDARY_SUPER_CACHE_OFFSET), sup);
        self.jcc(Cc::Equal, yes);
        self.jmp(unknown);
        self.bind(no);
    }

    /// Whether `value`, which isn't null, can be an element of `array`: go to `yes`, or else to
    /// `unknown`. Changes the other registers.
    pub(crate) fn store_check(&mut self, value: Reg, array: Reg, [sub, sup]: [Reg; 2], yes: Label, unknown: Label) {
        self.mov(false, sub, Mem::new(value, KLASS_OFFSET));
        self.mov(false, sup, Mem::new(array, KLASS_OFFSET));
        self.mov(true, sup, Mem::new(sup, offset_of!(ClassFile, element_klass) as i32));
        self.test(true, sup, sup);
        self.jcc(Cc::Equal, unknown);
        self.klass_subtype_check(sub, sup, yes, unknown);
        self.jmp(unknown);
    }

    /// CardTableBarrierSetAssembler::store_check: a reference was stored there.
    pub(crate) fn card_mark(&mut self, at: Mem) {
        self.lea(SCRATCH, at);
        self.shift_imm(true, ShiftKind::Shr, SCRATCH, CARD_SHIFT as u8);
        let base = self.constant(byte_map_base() as u64);
        self.alu(true, Alu::Add, SCRATCH, base);
        self.store8_imm(Mem::new(SCRATCH, 0), DIRTY as i8);
    }

    /// MacroAssembler::load_heap_oop
    pub(crate) fn load_heap_oop(&mut self, dst: Reg, src: Mem) {
        self.mov(false, dst, src);
        self.shift_imm(true, ShiftKind::Shl, dst, compressed_oops::SHIFT as u8);
    }
    /// MacroAssembler::store_heap_oop, without a barrier.
    pub(crate) fn store_heap_oop(&mut self, dst: Mem, src: Reg) {
        self.mov(true, SCRATCH, src);
        self.shift_imm(true, ShiftKind::Shr, SCRATCH, compressed_oops::SHIFT as u8);
        self.store(false, dst, SCRATCH);
    }

    /// Take the exception that came to a handler.
    pub(crate) fn load_exception(&mut self, dst: Reg) {
        self.mov(true, dst, EXCEPTION_OOP);
        self.store_imm(true, EXCEPTION_OOP, 0);
    }
}

fn size_of_elem(elem: ElemType) -> i32 { 1 << elem.log2_size() }
