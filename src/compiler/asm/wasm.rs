//! WebAssembly modules in their binary format: as much of it as the compiler needs.

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub(crate) enum ValType { I32 = 0x7f, I64 = 0x7e, F32 = 0x7d, F64 = 0x7c }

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
    I32Add = 0x6a, I32Sub, I32Mul, I32DivS, I32DivU, I32RemS, I32RemU, I32And, I32Or, I32Xor, I32Shl, I32ShrS, I32ShrU,
    I64Add = 0x7c, I64Sub, I64Mul, I64DivS, I64DivU, I64RemS, I64RemU, I64And, I64Or, I64Xor, I64Shl, I64ShrS, I64ShrU,
    F32Neg = 0x8c,
    F32Add = 0x92, F32Sub, F32Mul, F32Div,
    F64Neg = 0x9a,
    F64Sqrt = 0x9f, F64Add, F64Sub, F64Mul, F64Div,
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

/// The code of a function.
pub(crate) struct Function {
    ty: u32,
    params: u32,
    locals: Vec<ValType>,
    code: Vec<u8>,
}

impl Function {
    pub(crate) fn take_code(&mut self) -> Vec<u8> { std::mem::take(&mut self.code) }
    pub(crate) fn append_code(&mut self, code: Vec<u8>) { self.code.extend(code); }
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
    pub(crate) fn atomic(&mut self, access: Atomic, offset: u32) {
        self.code.extend([0xfe, access as u8, access.align() as u8]);
        unsigned(&mut self.code, offset);
    }
    pub(crate) fn fence(&mut self) { self.code.extend([0xfe, 0x03, 0]); }
    /// (address, byte, length)
    pub(crate) fn fill_memory(&mut self) { self.code.extend([0xfc, 11, 0]); }
    /// To an integer. What doesn't fit becomes the nearest one, and NaN 0.
    pub(crate) fn truncate(&mut self, truncate: Truncate) { self.code.extend([0xfc, truncate as u8]); }

    // Until `End`:
    pub(crate) fn block(&mut self) { self.code.extend([0x02, 0x40]); }
    pub(crate) fn loop_(&mut self) { self.code.extend([0x03, 0x40]); }
    pub(crate) fn if_(&mut self) { self.code.extend([0x04, 0x40]); }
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
    pub(crate) fn call(&mut self, function: u32) { self.op_with(0x10, function); }
    /// The function whose index in the table is on top of the stack.
    pub(crate) fn call_indirect(&mut self, ty: u32) { self.op_with(0x11, ty); self.code.push(0); }
}

/// It uses the memory and the table of functions of the main module, which it imports as `e.m` and `e.t`.
#[derive(Default)]
pub(crate) struct Module {
    types: Vec<FuncType>,
    /// None: not there yet.
    functions: Vec<Option<Function>>,
}

impl Module {
    pub(crate) fn ty(&mut self, params: &[ValType], result: Option<ValType>) -> u32 {
        let index = self.types.iter().position(|t| t.params == params && t.result == result).unwrap_or_else(|| {
            self.types.push(FuncType { params: params.to_vec(), result });
            self.types.len() - 1
        });
        index as u32
    }
    pub(crate) fn function(&self, ty: u32) -> Function {
        Function { ty, params: self.types[ty as usize].params.len() as u32, locals: vec![], code: vec![] }
    }
    /// The number of a function that `define` is called for later.
    pub(crate) fn declare(&mut self) -> u32 {
        self.functions.push(None);
        self.functions.len() as u32 - 1
    }
    pub(crate) fn define(&mut self, index: u32, function: Function) { self.functions[index as usize] = Some(function); }

    /// Exports the first `exports` functions.
    pub(crate) fn finish(self, name: &str, exports: u8) -> Vec<u8> {
        let functions: Vec<_> = self.functions.into_iter().map(|f| f.expect("a function that was declared is defined")).collect();
        let mut out = b"\0asm\x01\0\0\0".to_vec();
        let mut section = |id: u8, count: usize, content: &dyn Fn(&mut Vec<u8>)| {
            let mut bytes = vec![];
            unsigned(&mut bytes, count as u32);
            content(&mut bytes);
            out.push(id);
            sized(&mut out, &bytes);
        };
        section(1, self.types.len(), &|s| for t in &self.types {
            s.push(0x60);
            unsigned(s, t.params.len() as u32);
            s.extend(t.params.iter().map(|&p| p as u8));
            unsigned(s, t.result.is_some() as u32);
            s.extend(t.result.map(|r| r as u8));
        });
        section(2, 2, &|s| {
            // Shared, of up to 65536 pages.
            s.extend(b"\x01e\x01m\x02\x03\x00\x80\x80\x04");
            s.extend(b"\x01e\x01t\x01\x70\x00\x00");
        });
        section(3, functions.len(), &|s| for f in &functions { unsigned(s, f.ty); });
        section(7, exports as usize, &|s| for i in 0..exports { s.extend([1, b'a' + i, 0, i]); });
        section(10, functions.len(), &|s| for f in &functions {
            let mut body = vec![];
            let groups: Vec<_> = f.locals.chunk_by(|a, b| a == b).collect();
            unsigned(&mut body, groups.len() as u32);
            for group in groups {
                unsigned(&mut body, group.len() as u32);
                body.push(group[0] as u8);
            }
            body.extend(&f.code);
            body.push(Op::End as u8);
            sized(s, &body);
        });
        // That of function 0, for the tools of browsers.
        let mut names = vec![1, 0];
        sized(&mut names, name.as_bytes());
        let mut section = b"\x04name\x01".to_vec();
        sized(&mut section, &names);
        out.push(0);
        sized(&mut out, &section);
        out
    }
}

unsafe extern "C" {
    fn jvmcraft_link(code: *const u8, size: usize) -> u32;
}
/// Links a module for this thread. The index of its first exported function in the thread's table;
/// the others follow.
///
/// # Safety
/// Its functions do what they should with the memory.
pub(crate) unsafe fn link(module: &[u8]) -> u32 { unsafe { jvmcraft_link(module.as_ptr(), module.len()) } }
