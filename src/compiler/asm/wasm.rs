//! WebAssembly modules in their binary format: as much of it as the compiler needs.

use parking_lot::Mutex;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub(crate) enum ValType { I32 = 0x7f, I64 = 0x7e, F32 = 0x7d, F64 = 0x7c, V128 = 0x7b }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FuncType { pub(crate) params: Vec<ValType>, pub(crate) result: Option<ValType> }

/// Instructions without immediate operands.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Op {
    Unreachable = 0x00, Else = 0x05, End = 0x0b, Return = 0x0f, Drop = 0x1a, Select = 0x1b,
    I32Eqz = 0x45, I32Eq, I32Ne, I32LtS, I32LtU, I32GtS, I32GtU, I32LeS, I32LeU, I32GeS, I32GeU,
    I64Eqz = 0x50, I64Eq, I64Ne, I64LtS, I64LtU, I64GtS, I64GtU, I64LeS, I64LeU, I64GeS, I64GeU,
    F32Eq = 0x5b, F32Ne, F32Lt, F32Gt, F32Le, F32Ge,
    F64Eq = 0x61, F64Ne, F64Lt, F64Gt, F64Le, F64Ge,
    I32Clz = 0x67, I32Ctz, I32Popcnt,
    I32Add = 0x6a, I32Sub, I32Mul, I32DivS, I32RemS = 0x6f, I32And = 0x71, I32Or, I32Xor, I32Shl, I32ShrS, I32ShrU, I32Rotl,
    I64Clz = 0x79, I64Ctz, I64Popcnt,
    I64Add = 0x7c, I64Sub, I64Mul, I64DivS, I64RemS = 0x81, I64And = 0x83, I64Or, I64Xor, I64Shl, I64ShrS, I64ShrU,
    F32Abs = 0x8b, F32Neg,
    F32Add = 0x92, F32Sub, F32Mul, F32Div,
    F64Abs = 0x99, F64Neg, F64Ceil, F64Floor,
    F64Nearest = 0x9e, F64Sqrt, F64Add, F64Sub, F64Mul, F64Div,
    I32WrapI64 = 0xa7,
    I64ExtendI32S = 0xac, I64ExtendI32U,
    F32ConvertI32S = 0xb2,
    F32ConvertI64S = 0xb4,
    F32DemoteF64 = 0xb6, F64ConvertI32S,
    F64ConvertI64S = 0xb9,
    F64PromoteF32 = 0xbb, I32ReinterpretF32, I64ReinterpretF64, F32ReinterpretI32, F64ReinterpretI64,
    I32Extend8S = 0xc0, I32Extend16S,
}

/// Instructions with the prefix 0xfc.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Truncate { I32F32 = 0, I32F64 = 2, I64F32 = 4, I64F64 = 6 }

/// Accesses of the memory.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Access {
    I32Load = 0x28, I64Load, F32Load, F64Load, I32Load8S, I32Load8U, I32Load16S, I32Load16U,
    I32Store = 0x36, I64Store, F32Store, F64Store, I32Store8, I32Store16,
}

/// Instructions for vectors without immediate operands, behind the prefix 0xfd.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u16)]
pub(crate) enum Simd {
    I32x4Splat = 0x11, I64x2Splat, F32x4Splat, F64x2Splat, I8x16Splat = 0x0f, I16x8Splat,
    I8x16Eq = 0x23, I8x16GtS = 0x27, I16x8Eq = 0x2d, I16x8GtS = 0x31, I32x4Eq = 0x37, I32x4GtS = 0x3b, I64x2Eq = 0xd6, I64x2GtS = 0xd9,
    And = 0x4e, Or = 0x50, Xor = 0x51, Bitselect = 0x52,
    F64x2PromoteLowF32x4 = 0x5f, F32x4ConvertI32x4S = 0xfa, F64x2ConvertLowI32x4S = 0xfe,
    I8x16Add = 0x6e, I8x16Sub = 0x71,
    I16x8ExtendLowI8x16S = 0x87, I16x8ExtendLowI8x16U = 0x89, I16x8Shl = 0x8b, I16x8ShrS, I16x8ShrU, I16x8Add = 0x8e, I16x8Sub = 0x91, I16x8Mul = 0x95,
    I32x4ExtendLowI16x8S = 0xa7, I32x4ExtendLowI16x8U = 0xa9, I32x4Shl = 0xab, I32x4ShrS, I32x4ShrU, I32x4Add = 0xae, I32x4Sub = 0xb1, I32x4Mul = 0xb5,
    I32x4MinS = 0xb6, I32x4MaxS = 0xb8,
    I64x2ExtendLowI32x4S = 0xc7, I64x2ExtendLowI32x4U = 0xc9, I64x2Shl = 0xcb, I64x2ShrU = 0xcd, I64x2Add = 0xce, I64x2Sub = 0xd1, I64x2Mul = 0xd5,
    /// Relaxed: what doesn't fit becomes the nearest int or the least one, and NaN 0 or the least one.
    I32x4RelaxedTruncF32x4S = 0x101, I32x4RelaxedTruncF64x2SZero = 0x103,
    F32x4Sqrt = 0xe3, F32x4Add, F32x4Sub, F32x4Mul, F32x4Div, F64x2Sqrt = 0xef, F64x2Add, F64x2Sub, F64x2Mul, F64x2Div,
}

/// Those that are atomic, and sequentially consistent.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Atomic {
    I32Load = 0x10, I64Load, I32Load8U, I32Load16U,
    I32Store = 0x17, I64Store, I32Store8, I32Store16,
    I32Add = 0x1e, I64Add,
    I32Xchg = 0x41, I64Xchg,
    I32Cmpxchg = 0x48, I64Cmpxchg,
}

impl Atomic {
    /// The logarithm of the size, which the address has to be a multiple of.
    fn align(self) -> u32 {
        match self {
            Self::I32Load8U | Self::I32Store8 => 0,
            Self::I32Load16U | Self::I32Store16 => 1,
            Self::I64Load | Self::I64Store | Self::I64Add | Self::I64Xchg | Self::I64Cmpxchg => 3,
            _ => 2,
        }
    }
}

fn unsigned(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn signed(out: &mut Vec<u8>, mut value: i64) {
    loop {
        let byte = value as u8 & 0x7f;
        value >>= 7;
        if value == (byte as i64) << 57 >> 63 { return out.push(byte); }
        out.push(byte | 0x80);
    }
}

fn sized(out: &mut Vec<u8>, content: &[u8]) {
    unsigned(out, content.len() as u32);
    out.extend(content);
}

/// Index of a local variable. The parameters are the first.
pub(crate) type Local = u32;

/// The number of a type of functions, which is the same in all modules.
pub(crate) fn function_type(params: &[ValType], result: Option<ValType>) -> u32 {
    let mut types = TYPES.lock();
    let index = types.iter().position(|t| t.params == params && t.result == result).unwrap_or_else(|| {
        types.push(FuncType { params: params.to_vec(), result });
        types.len() - 1
    });
    index as u32
}
static TYPES: Mutex<Vec<FuncType>> = Mutex::new(vec![]);

/// A function that is called directly, whose number is known once there is the module.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Callee {
    /// `Functions::body`
    Body,
    /// Of `Functions::shared`: that of this kind and type.
    Shared(Shared, u32),
}

/// Functions that the methods of a module have in common, so that each is there once.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shared {
    /// Calls a method without linked code: (thread, caller, arguments, method).
    Caller,
    /// (thread, frame), for a frame whose return address isn't that of its call any more.
    LeaveFrame,
    /// (thread, frame, return address, call, x, y): call the VM, and leave the frame.
    LeaveByVm,
    /// The same, but it comes back with the bits of the result.
    CallVm,
    /// (object, cells). The other one counts nulls as well.
    ProfileType,
    ProfileTypeCheck,
    /// (thread, counter, mask, method, code): count, and tell the policy now and then.
    CountInvocation,
    /// (thread, object): whether that was enough, or else the VM has to do it.
    Lock,
    Unlock,
}

/// The code of a function.
#[derive(Default)]
pub(crate) struct Function {
    ty: u32,
    params: u32,
    locals: Vec<ValType>,
    code: Vec<u8>,
    /// Where in the code the numbers of these belong.
    calls: Vec<(usize, Callee)>,
    /// Where there is an `if` or `br_if` whose condition nearly always holds, or never does.
    hints: Vec<(usize, bool)>,
}
/// The bytes of such a number, whatever it is.
const CALLEE_BYTES: usize = 5;

impl Function {
    pub(crate) fn new(params: &[ValType], result: Option<ValType>) -> Self { Function { ty: function_type(params, result), params: params.len() as u32, ..Function::default() } }
    pub(crate) fn ty(&self) -> u32 { self.ty }
    /// What runs before the code that there is so far.
    pub(crate) fn prepend(&mut self, before: impl FnOnce(&mut Self)) {
        let (code, calls, hints) = (std::mem::take(&mut self.code), std::mem::take(&mut self.calls), std::mem::take(&mut self.hints));
        before(self);
        let start = self.code.len();
        self.calls.extend(calls.into_iter().map(|(at, callee)| (start + at, callee)));
        self.hints.extend(hints.into_iter().map(|(at, is_likely)| (start + at, is_likely)));
        self.code.extend(code);
    }
    /// The local variables, as a function in a module begins with them.
    fn declared_locals(&self) -> Vec<u8> {
        let (mut out, groups) = (vec![], self.locals.chunk_by(|a, b| a == b));
        unsigned(&mut out, groups.clone().count() as u32);
        for group in groups {
            unsigned(&mut out, group.len() as u32);
            out.push(group[0] as u8);
        }
        out
    }
    pub(crate) fn op(&mut self, op: Op) { self.code.push(op as u8); }
    pub(crate) fn ops(&mut self, ops: &[Op]) { for &op in ops { self.op(op); } }
    fn op_with(&mut self, op: u8, index: u32) {
        self.code.push(op);
        unsigned(&mut self.code, index);
    }
    pub(crate) fn new_local(&mut self, ty: ValType) -> Local {
        self.locals.push(ty);
        self.params + self.locals.len() as u32 - 1
    }
    pub(crate) fn local_count(&self) -> usize { self.params as usize + self.locals.len() }
    pub(crate) fn get(&mut self, local: Local) { self.op_with(0x20, local); }
    pub(crate) fn set(&mut self, local: Local) { self.op_with(0x21, local); }
    pub(crate) fn tee(&mut self, local: Local) { self.op_with(0x22, local); }

    pub(crate) fn i32(&mut self, value: i32) { self.code.push(0x41); signed(&mut self.code, value as i64); }
    /// An address, or an index in the table of functions.
    pub(crate) fn address(&mut self, value: usize) { self.i32(value as u32 as i32); }
    pub(crate) fn i64(&mut self, value: i64) { self.code.push(0x42); signed(&mut self.code, value); }
    pub(crate) fn f32(&mut self, value: f32) { self.code.push(0x43); self.code.extend(value.to_bits().to_le_bytes()); }
    pub(crate) fn f64(&mut self, value: f64) { self.code.push(0x44); self.code.extend(value.to_bits().to_le_bytes()); }

    /// The address is on the stack, and above it what is stored. It needn't be aligned.
    pub(crate) fn access(&mut self, access: Access, offset: u32) {
        self.code.extend([access as u8, 0]);
        unsigned(&mut self.code, offset);
    }
    fn vector(&mut self, opcode: u32) {
        self.code.push(0xfd);
        unsigned(&mut self.code, opcode);
    }
    pub(crate) fn simd(&mut self, op: Simd) { self.vector(op as u32); }
    /// So many bytes, of 4, 8 and 16. The others are 0.
    pub(crate) fn load_vector(&mut self, bytes: u32, offset: u32) {
        self.vector(match bytes { 4 => 0x5c, 8 => 0x5d, 16 => 0, _ => unreachable!("a vector of {bytes} bytes") });
        self.code.push(0);
        unsigned(&mut self.code, offset);
    }
    /// The first ones.
    pub(crate) fn store_vector(&mut self, bytes: u32, offset: u32) {
        self.vector(match bytes { 4 => 0x5a, 8 => 0x5b, 16 => 0x0b, _ => unreachable!("a vector of {bytes} bytes") });
        self.code.push(0);
        unsigned(&mut self.code, offset);
        if bytes < 16 { self.code.push(0); }
    }
    pub(crate) fn v128(&mut self, bytes: [u8; 16]) {
        self.vector(0x0c);
        self.code.extend(bytes);
    }
    /// By byte: which one of the two vectors goes there.
    pub(crate) fn shuffle(&mut self, bytes: [u8; 16]) {
        self.vector(0x0d);
        self.code.extend(bytes);
    }
    /// The first element, of ints, longs, floats or doubles.
    pub(crate) fn first_lane(&mut self, ty: ValType) {
        self.vector(match ty { ValType::I32 => 0x1b, ValType::I64 => 0x1d, ValType::F32 => 0x1f, ValType::F64 => 0x21, ValType::V128 => unreachable!("not an element") });
        self.code.push(0);
    }
    pub(crate) fn atomic(&mut self, access: Atomic, offset: u32) {
        self.code.extend([0xfe, access as u8, access.align() as u8]);
        unsigned(&mut self.code, offset);
    }
    /// The same as `access`, in one order with all others of these.
    pub(crate) fn atomic_load(&mut self, access: Access, offset: u32) {
        let (atomic, then): (_, &[Op]) = match access {
            Access::I32Load8S => (Atomic::I32Load8U, &[Op::I32Extend8S]),
            Access::I32Load8U => (Atomic::I32Load8U, &[]),
            Access::I32Load16S => (Atomic::I32Load16U, &[Op::I32Extend16S]),
            Access::I32Load16U => (Atomic::I32Load16U, &[]),
            Access::I32Load => (Atomic::I32Load, &[]),
            Access::I64Load => (Atomic::I64Load, &[]),
            Access::F32Load => (Atomic::I32Load, &[Op::F32ReinterpretI32]),
            Access::F64Load => (Atomic::I64Load, &[Op::F64ReinterpretI64]),
            _ => unreachable!("{access:?} as a load"),
        };
        self.atomic(atomic, offset);
        self.ops(then);
    }
    pub(crate) fn atomic_store(&mut self, access: Access, offset: u32) {
        let (before, atomic) = match access {
            Access::I32Store8 => (None, Atomic::I32Store8),
            Access::I32Store16 => (None, Atomic::I32Store16),
            Access::I32Store => (None, Atomic::I32Store),
            Access::I64Store => (None, Atomic::I64Store),
            Access::F32Store => (Some(Op::I32ReinterpretF32), Atomic::I32Store),
            Access::F64Store => (Some(Op::I64ReinterpretF64), Atomic::I64Store),
            _ => unreachable!("{access:?} as a store"),
        };
        if let Some(op) = before { self.op(op); }
        self.atomic(atomic, offset);
    }
    pub(crate) fn fence(&mut self) { self.code.extend([0xfe, 0x03, 0]); }
    /// (address, byte, length)
    pub(crate) fn fill_memory(&mut self) { self.code.extend([0xfc, 11, 0]); }
    /// (to, from, length), which may overlap.
    pub(crate) fn copy_memory(&mut self) { self.code.extend([0xfc, 10, 0, 0]); }
    /// To an integer. What doesn't fit becomes the nearest one, and NaN 0.
    pub(crate) fn truncate(&mut self, truncate: Truncate) { self.code.extend([0xfc, truncate as u8]); }

    // Until `End`:
    pub(crate) fn block(&mut self) { self.code.extend([0x02, 0x40]); }
    pub(crate) fn loop_(&mut self) { self.code.extend([0x03, 0x40]); }
    pub(crate) fn if_(&mut self) { self.code.extend([0x04, 0x40]); }
    /// Browsers keep what such a branch needs out of the way of the others.
    pub(crate) fn if_rarely(&mut self) { self.hint(false); self.if_(); }
    /// Whether the next instruction, an `if` or a `br_if`, is likely to find that its condition holds.
    pub(crate) fn hint(&mut self, is_likely: bool) { self.hints.push((self.code.len(), is_likely)); }
    /// With a value from each branch.
    pub(crate) fn if_with(&mut self, ty: ValType) { self.code.extend([0x04, ty as u8]); }

    /// `depth`: how many of the blocks around it are inside the one to leave, or the loop to
    /// begin anew.
    pub(crate) fn br(&mut self, depth: u32) { self.op_with(0x0c, depth); }
    pub(crate) fn br_if(&mut self, depth: u32) { self.op_with(0x0d, depth); }
    pub(crate) fn br_table(&mut self, depths: &[u32], default: u32) {
        self.op_with(0x0e, depths.len() as u32);
        for &depth in depths { unsigned(&mut self.code, depth); }
        unsigned(&mut self.code, default);
    }
    pub(crate) fn call(&mut self, callee: Callee) {
        self.code.push(0x10);
        self.calls.push((self.code.len(), callee));
        self.code.extend([0; CALLEE_BYTES]);
    }
    /// The function whose index in the table is on top of the stack.
    pub(crate) fn call_indirect(&mut self, ty: u32) { self.op_with(0x11, ty); self.code.push(0); }
}

/// What a method is compiled to.
#[derive(Default)]
pub(crate) struct Functions {
    pub(crate) name: String,
    pub(crate) body: Function,
    /// For the interpreter.
    pub(crate) entry: Function,
    pub(crate) shared: Vec<(Shared, Function)>,
}

impl Functions {
    pub(crate) fn len(&self) -> usize { self.body.code.len() + self.entry.code.len() }
}

/// A module of several methods. It exports the body and the entry of each, in this order.
pub(crate) fn module_of_methods(methods: &[&Functions]) -> Vec<u8> {
    let mut shared: Vec<&(Shared, Function)> = vec![];
    for s in methods.iter().flat_map(|m| &m.shared) { if shared.iter().all(|known| (known.0, known.1.ty) != (s.0, s.1.ty)) { shared.push(s); } }
    let exports: Vec<_> = methods.iter().flat_map(|m| [(&m.name[..], &m.body), ("", &m.entry)]).collect();
    module(&exports, &shared)
}

/// How large the memory is now.
fn pages_of_memory() -> u32 {
    #[cfg(target_family = "wasm")]
    return std::arch::wasm32::memory_size::<0>() as u32;
    #[cfg(not(target_family = "wasm"))]
    0
}

/// A module, which uses the memory and the table of functions of the main module: it imports them as `e.m` and
/// `e.t`. `exports`: with their names, if they have any. An entry comes behind its body.
pub(crate) fn module(exports: &[(&str, &Function)], shared: &[&(Shared, Function)]) -> Vec<u8> {
    let functions: Vec<_> = exports.iter().map(|e| e.1).chain(shared.iter().map(|s| &s.1)).collect();
    let types = TYPES.lock();
    let mut out = b"\0asm\x01\0\0\0".to_vec();
    let mut section = |id: u8, count: Option<usize>, content: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = vec![];
        if let Some(count) = count { unsigned(&mut bytes, count as u32); }
        content(&mut bytes);
        out.push(id);
        sized(&mut out, &bytes);
    };
    section(1, Some(types.len()), &|s| for t in &*types {
        s.push(0x60);
        unsigned(s, t.params.len() as u32);
        s.extend(t.params.iter().map(|&p| p as u8));
        unsigned(s, t.result.is_some() as u32);
        s.extend(t.result.map(|r| r as u8));
    });
    section(2, Some(2), &|s| {
        // Shared, of up to 65536 pages. It never shrinks, and browsers don't have to check addresses that
        // are constants below its least size.
        s.extend(b"\x01e\x01m\x02\x03");
        unsigned(s, pages_of_memory());
        unsigned(s, 1 << 16);
        s.extend(b"\x01e\x01t\x01\x70\x00\x00");
    });
    section(3, Some(functions.len()), &|s| for f in &functions { unsigned(s, f.ty); });
    section(7, Some(exports.len()), &|s| for i in 0..exports.len() {
        // No numbers: browsers would sort them.
        sized(s, format!("f{i}").as_bytes());
        s.push(0);
        unsigned(s, i as u32);
    });
    // The section before that of the code: https://webassembly.github.io/spec/metadata/code
    let mut hints = b"\x19metadata.code.branch_hint".to_vec();
    let hinted = || functions.iter().enumerate().filter(|(_, f)| !f.hints.is_empty());
    unsigned(&mut hints, hinted().count() as u32);
    for (number, f) in hinted() {
        unsigned(&mut hints, number as u32);
        unsigned(&mut hints, f.hints.len() as u32);
        let start = f.declared_locals().len();
        for &(at, is_likely) in &f.hints {
            unsigned(&mut hints, (start + at) as u32);
            hints.extend([1, is_likely as u8]);
        }
    }
    section(0, None, &|s| s.extend(&hints));
    section(10, Some(functions.len()), &|s| for (number, f) in functions.iter().enumerate() {
        let mut body = f.declared_locals();
        let start = body.len();
        body.extend(&f.code);
        for &(at, callee) in &f.calls {
            let callee = match callee {
                Callee::Body => number - 1,
                Callee::Shared(kind, ty) => exports.len() + shared.iter().position(|s| (s.0, s.1.ty) == (kind, ty)).expect("a function that a method has"),
            };
            for (i, byte) in body[start + at..][..CALLEE_BYTES].iter_mut().enumerate() { *byte = (callee >> (7 * i)) as u8 & 0x7f | if i + 1 < CALLEE_BYTES { 0x80 } else { 0 }; }
        }
        body.push(Op::End as u8);
        sized(s, &body);
    });
    // For the tools of browsers.
    let mut names = vec![];
    let named = || exports.iter().enumerate().filter(|(_, (name, _))| !name.is_empty());
    unsigned(&mut names, named().count() as u32);
    for (i, (name, _)) in named() {
        unsigned(&mut names, i as u32);
        sized(&mut names, name.as_bytes());
    }
    let mut section = b"\x04name\x01".to_vec();
    sized(&mut section, &names);
    out.push(0);
    sized(&mut out, &section);
    out
}

unsafe extern "C" {
    fn jvmcraft_link(code: *const u8, size: usize) -> u32;
    fn jvmcraft_validates(code: *const u8, size: usize) -> bool;
}
/// Whether the browser has the relaxed instructions for vectors.
#[cfg(target_family = "wasm")]
pub(crate) fn has_relaxed_simd() -> bool {
    static HAS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HAS.get_or_init(|| {
        let mut f = Function::new(&[ValType::F64], Some(ValType::I32));
        f.get(0);
        f.simd(Simd::F64x2Splat);
        f.simd(Simd::I32x4RelaxedTruncF64x2SZero);
        f.first_lane(ValType::I32);
        let module = module(&[("", &f)], &[]);
        // SAFETY: it only reads the module.
        unsafe { jvmcraft_validates(module.as_ptr(), module.len()) }
    })
}
/// Links a module for this thread. The index of its first exported function in the thread's table;
/// the others follow. None: the browser has no room for more code.
///
/// # Safety
/// Its functions do what they should with the memory.
pub(crate) unsafe fn link(module: &[u8]) -> Option<u32> {
    let first = unsafe { jvmcraft_link(module.as_ptr(), module.len()) };
    (first != 0).then_some(first)
}
