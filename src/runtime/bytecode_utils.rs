//! The messages of NullPointerExceptions: what could not be done, and what was null (HotSpot's
//! interpreter/bytecodeUtils.cpp).

use super::jni::{external_parameters, parameter_types};
use super::oopmap::bytecodes::*;
use crate::class_loader::attributes::Code;
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use std::fmt::Write;

const BIPUSH: u8 = 0x10;
const SIPUSH: u8 = 0x11;
const ILOAD: u8 = 0x15;
const ALOAD: u8 = 0x19;
const ILOAD_0: u8 = 0x1a;
const ALOAD_0: u8 = 0x2a;
const IALOAD: u8 = 0x2e;
const AALOAD: u8 = 0x32;
const SALOAD: u8 = 0x35;
const IASTORE: u8 = 0x4f;
const LASTORE: u8 = 0x50;
const DASTORE: u8 = 0x52;
const SASTORE: u8 = 0x56;
const GETSTATIC: u8 = 0xb2;
const PUTSTATIC: u8 = 0xb3;
const GETFIELD: u8 = 0xb4;
const PUTFIELD: u8 = 0xb5;
const INVOKEVIRTUAL: u8 = 0xb6;
const INVOKESPECIAL: u8 = 0xb7;
const INVOKESTATIC: u8 = 0xb8;
const INVOKEINTERFACE: u8 = 0xb9;
const INVOKEDYNAMIC: u8 = 0xba;
const ARRAYLENGTH: u8 = 0xbe;
const ATHROW: u8 = 0xbf;
const MONITORENTER: u8 = 0xc2;
const MONITOREXIT: u8 = 0xc3;

/// How deep the expression is that a message shows.
const MAX_CAUSE_DETAIL: usize = 5;
/// The entries of all stacks together, for methods that are too big.
const MAX_ENTRIES: usize = 1_000_000;

/// The size of a value whose descriptor begins with this character.
fn size_of(ty: u8) -> usize { match ty { b'V' => 0, b'J' | b'D' => 2, _ => 1 } }

fn size_of_parameters(descriptor: &str) -> usize { parameter_types(descriptor).into_iter().map(size_of).sum() }

/// The operand stack before an instruction.
#[derive(Clone, Default)]
struct SimulatedStack {
    /// The bci of what pushed each value; None if that depends on the way here.
    slots: Vec<Option<usize>>,
    /// The locals that have been stored to: they need not be the parameters any more.
    written_locals: u64,
}

impl SimulatedStack {
    fn push(&mut self, bci: usize, size: usize) { self.slots.extend(std::iter::repeat_n(Some(bci), size)); }
    fn pop(&mut self, size: usize) { self.slots.truncate(self.slots.len().saturating_sub(size)); }

    /// dup and the like: copies the top `count` slots under the `below` next ones.
    fn dup(&mut self, count: usize, below: usize) {
        let len = self.slots.len();
        if len < count + below { return; }
        let copy = self.slots[len - count..].to_vec();
        let at = len - count - below;
        self.slots.splice(at..at, copy);
    }

    fn merge(&mut self, other: &Self) {
        for (slot, other) in self.slots.iter_mut().zip(&other.slots) {
            if slot != other { *slot = None; }
        }
        self.written_locals |= other.written_locals;
    }

    // Locals above 63 count as written.
    fn write_local(&mut self, index: usize) { if index < 64 { self.written_locals |= 1 << index; } }
    fn is_written(&self, index: usize) -> bool { index >= 64 || self.written_locals & 1 << index != 0 }
}

/// ExceptionMessageBuilder: the stacks of a method, as far as they are known.
struct MessageBuilder<'a> {
    method: &'a MethodInfo,
    holder: &'a ClassFile,
    code: &'a [u8],
    attribute: &'a Code,
    stacks: Vec<Option<SimulatedStack>>,
}

impl<'a> MessageBuilder<'a> {
    /// Runs the analysis until there is a stack for `bci`.
    fn new(method: &'a MethodInfo, holder: &'a ClassFile, attribute: &'a Code, bci: usize) -> Self {
        let code: &[u8] = attribute.get_code_vec();
        let mut stacks = vec![None; code.len() + 1];
        for handler in attribute.handler_pcs() {
            stacks[handler] = Some(SimulatedStack { slots: vec![Some(handler)], written_locals: 0 });
        }
        stacks[0] = Some(SimulatedStack::default());
        let mut builder = MessageBuilder { method, holder, code, attribute, stacks };
        let mut entries = 0;
        loop {
            let (mut all_processed, mut added_one) = (true, false);
            for at in instruction_starts(code) {
                let next = at + instruction_length_at(code, at).max(1) as usize;
                match builder.simulate(at, next, &mut entries) {
                    Some(added) => added_one |= added,
                    None => all_processed = false,
                }
                if next == bci && builder.stacks[next].is_some() { return builder; }
                if entries > MAX_ENTRIES { return builder; }
            }
            if all_processed || !added_one { return builder; }
        }
    }

    /// The bytecode at `bci` without a wide prefix, and its operands.
    fn bytecode(&self, bci: usize) -> (u8, bool, &'a [u8]) {
        match java_code(self.code[bci]) {
            WIDE => (self.code[bci + 1], true, &self.code[bci + 2..]),
            op => (op, false, &self.code[bci + 1..]),
        }
    }

    /// The local or constant that an instruction names.
    fn operand(is_wide: bool, operands: &[u8]) -> usize {
        if is_wide { Self::index(operands).into() } else { operands[0].into() }
    }

    fn index(operands: &[u8]) -> u16 { u16::from_be_bytes([operands[0], operands[1]]) }

    /// Class, name and descriptor of the field or method that an instruction refers to.
    fn member(&self, op: u8, operands: &[u8]) -> Option<(String, String, String)> {
        let index = Self::index(operands);
        match op {
            GETSTATIC..=PUTFIELD => self.holder.resolve_field_ref(index).ok(),
            INVOKEDYNAMIC => self.holder.resolve_invokedynamic(index).ok().map(|(_, name, descriptor)| (String::new(), name, descriptor)),
            _ => self.holder.resolve_method_ref(index).ok(),
        }
    }

    /// do_instruction: hands the stack on to what can run after the instruction. None: there is no stack for
    /// it yet. Whether another instruction got its first one.
    fn simulate(&mut self, bci: usize, next: usize, entries: &mut usize) -> Option<bool> {
        let mut stack = self.stacks[bci].clone()?;
        let (op, is_wide, operands) = self.bytecode(bci);
        match op {
            // Constants, and loads of locals.
            0x01..=0x08 | 0x0b..=0x0d | BIPUSH..=0x13 | ILOAD | 0x17 | ALOAD | 0x1a..=0x1d | 0x22..=0x25 | 0x2a..=0x2d | 0xbb => stack.push(bci, 1),
            0x09 | 0x0a | 0x0e | 0x0f | 0x14 | 0x16 | 0x18 | 0x1e..=0x21 | 0x26..=0x29 => stack.push(bci, 2),
            // laload, daload, and those of one slot
            0x2f | 0x31 => { stack.pop(2); stack.push(bci, 2); }
            IALOAD..=SALOAD => { stack.pop(2); stack.push(bci, 1); }
            0x36..=0x3a => { stack.write_local(Self::operand(is_wide, operands)); stack.pop(if matches!(op, 0x37 | 0x39) { 2 } else { 1 }); }
            0x3b..=0x4e => {
                let (kind, index) = ((op - 0x3b) / 4, (op - 0x3b) % 4);
                stack.write_local(index.into());
                stack.pop(if kind == 1 || kind == 3 { 2 } else { 1 });
            }
            LASTORE | DASTORE => stack.pop(4),
            IASTORE..=SASTORE => stack.pop(3),
            // pop, pop2, dup, dup_x1, dup_x2, dup2, dup2_x1, dup2_x2, swap
            0x57 => stack.pop(1),
            0x58 => stack.pop(2),
            0x59..=0x5b => stack.dup(1, (op - 0x59).into()),
            0x5c..=0x5e => stack.dup(2, (op - 0x5c).into()),
            0x5f => if let [.., below, top] = &mut stack.slots[..] { std::mem::swap(below, top); },
            // Arithmetic, of which every second type has two slots; then neg, shifts, and logic of int and long.
            0x60..=0x73 | 0x7e..=0x83 => { let size = 1 + usize::from(op & 1); stack.pop(2 * size); stack.push(bci, size); }
            0x74..=0x77 => { let size = 1 + usize::from(op & 1); stack.pop(size); stack.push(bci, size); }
            0x78..=0x7d => { let size = 1 + usize::from(op & 1); stack.pop(1 + size); stack.push(bci, size); }
            // Conversions: i2l i2d f2l f2d, i2f f2i i2b i2c i2s, l2d d2l, l2i l2f d2i d2f
            0x85 | 0x87 | 0x8c | 0x8d => { stack.pop(1); stack.push(bci, 2); }
            0x86 | 0x8b | 0x91..=0x93 => { stack.pop(1); stack.push(bci, 1); }
            0x8a | 0x8f => { stack.pop(2); stack.push(bci, 2); }
            0x88 | 0x89 | 0x8e | 0x90 => { stack.pop(2); stack.push(bci, 1); }
            // lcmp, dcmp; fcmp
            0x94 | 0x97 | 0x98 => { stack.pop(4); stack.push(bci, 1); }
            0x95 | 0x96 => { stack.pop(2); stack.push(bci, 1); }
            // ifeq .. ifle, ifnull, ifnonnull, the switches; if_icmpeq .. if_acmpne
            0x99..=0x9e | IFNULL | IFNONNULL | TABLESWITCH | LOOKUPSWITCH => stack.pop(1),
            0x9f..=0xa6 => stack.pop(2),
            JSR | JSR_W => stack.push(bci, 1),
            GETSTATIC..=PUTFIELD => {
                let size = self.member(op, operands).map_or(1, |(.., descriptor)| size_of(descriptor.as_bytes()[0]));
                if matches!(op, GETFIELD) { stack.pop(1); }
                match op {
                    GETSTATIC | GETFIELD => stack.push(bci, size),
                    PUTSTATIC => stack.pop(size),
                    _ => stack.pop(size + 1),
                }
            }
            INVOKEVIRTUAL..=INVOKEDYNAMIC => {
                if let Some((.., descriptor)) = self.member(op, operands) {
                    if !matches!(op, INVOKESTATIC | INVOKEDYNAMIC) { stack.pop(1); }
                    stack.pop(size_of_parameters(&descriptor));
                    stack.push(bci, size_of(MethodInfo::result_type_of(&descriptor)));
                }
            }
            // newarray, anewarray, arraylength, instanceof
            0xbc..=ARRAYLENGTH | 0xc1 => { stack.pop(1); stack.push(bci, 1); }
            MONITORENTER | MONITOREXIT => stack.pop(1),
            // multianewarray
            0xc5 => { stack.pop(operands[2].into()); stack.push(bci, 1); }
            // nop, iinc, checkcast, goto; and what nothing follows
            _ => {}
        }

        let is_branch = matches!(op, 0x99..=0xa6 | IFNULL | IFNONNULL);
        let ends = matches!(op, GOTO | GOTO_W | JSR | JSR_W | RET | 0xac..=0xb1 | ATHROW);
        let mut targets = jump_targets(self.code, bci, next - bci).targets;
        if is_branch { targets.truncate(1); }
        let mut added_one = false;
        for target in (!ends).then_some(next).into_iter().chain(targets) {
            match &self.stacks[target] {
                Some(known) => stack.merge(known),
                None => { added_one = true; *entries += stack.slots.len(); }
            }
            self.stacks[target] = Some(stack.clone());
        }
        Some(added_one)
    }

    /// get_NPE_null_slot: from the top. None: nothing here can be null, or `new` made the exception.
    fn null_slot(&self, bci: usize) -> Option<usize> {
        let (op, _, operands) = self.bytecode(bci);
        Some(match op {
            GETFIELD | ARRAYLENGTH | ATHROW | MONITORENTER | MONITOREXIT => 0,
            IALOAD..=SALOAD => 1,
            LASTORE | DASTORE => 3,
            IASTORE..=SASTORE => 2,
            PUTFIELD => size_of(self.member(op, operands)?.2.as_bytes()[0]),
            INVOKEVIRTUAL | INVOKESPECIAL | INVOKEINTERFACE => match self.member(op, operands) {
                Some((_, name, descriptor)) if name != "<init>" => size_of_parameters(&descriptor),
                _ => return None,
            },
            _ => return None,
        })
    }

    /// print_NPE_failed_action
    fn failed_action(&self, bci: usize) -> String {
        const ARRAYS: [&str; 8] = ["int", "long", "float", "double", "object", "byte/boolean", "char", "short"];
        let (op, _, operands) = self.bytecode(bci);
        let member = || self.member(op, operands).unwrap_or_default();
        match op {
            IALOAD..=SALOAD => format!("Cannot load from {} array", ARRAYS[usize::from(op - IALOAD)]),
            IASTORE..=SASTORE => format!("Cannot store to {} array", ARRAYS[usize::from(op - IASTORE)]),
            ARRAYLENGTH => "Cannot read the array length".to_owned(),
            ATHROW => "Cannot throw exception".to_owned(),
            MONITORENTER => "Cannot enter synchronized block".to_owned(),
            MONITOREXIT => "Cannot exit synchronized block".to_owned(),
            GETFIELD => format!("Cannot read field \"{}\"", member().1),
            PUTFIELD => format!("Cannot assign field \"{}\"", member().1),
            _ => format!("Cannot invoke \"{}\"", method_name(&member())),
        }
    }

    /// print_NPE_cause0: the expression of `slot` before the instruction at `bci`. False if there is none.
    fn cause(&self, out: &mut String, bci: usize, slot: usize, detail: usize, is_inner: bool, prefix: &str) -> bool {
        if detail == 0 { return false; }
        let Some(stack) = &self.stacks[bci] else { return false };
        let source = stack.slots.len().checked_sub(slot + 1).and_then(|at| stack.slots[at]);
        let Some(source) = source else { return false };
        let (op, is_wide, operands) = self.bytecode(source);
        let is_call = matches!(op, INVOKEVIRTUAL..=INVOKEINTERFACE);
        if detail == MAX_CAUSE_DETAIL && !is_call { out.push_str(prefix); }
        match op {
            ILOAD_0..=0x1d | ALOAD_0..=0x2d | ILOAD | ALOAD => {
                let index = match op {
                    ILOAD | ALOAD => Self::operand(is_wide, operands),
                    _ => usize::from((op - ILOAD_0) % 4),
                };
                out.push_str(&self.local_variable(source, index, !stack.is_written(index)));
            }
            0x01 => out.push_str("null"),
            // iconst_m1 ..= iconst_5
            0x02..=0x08 => _ = write!(out, "{}", i32::from(op) - 3),
            BIPUSH => _ = write!(out, "{}", operands[0] as i8),
            // Without a sign, as in HotSpot.
            SIPUSH => _ = write!(out, "{}", Self::index(operands)),
            IALOAD | AALOAD => {
                if !self.cause(out, source, 1, detail - 1, is_inner, "") { out.push_str("<array>"); }
                out.push('[');
                if !self.cause(out, source, 0, detail, true, "") { out.push_str("..."); }
                out.push(']');
            }
            GETSTATIC => {
                let (class, name, _) = self.member(op, operands).unwrap_or_default();
                _ = write!(out, "{}.{name}", class_name(&class));
            }
            GETFIELD => {
                if self.cause(out, source, 0, detail - 1, is_inner, "") { out.push('.'); }
                out.push_str(&self.member(op, operands).unwrap_or_default().1);
            }
            _ if is_call => {
                if detail == MAX_CAUSE_DETAIL && !is_inner { out.push_str(" because the return value of \""); }
                out.push_str(&method_name(&self.member(op, operands).unwrap_or_default()));
            }
            _ => return false,
        }
        true
    }

    /// print_local_var
    fn local_variable(&self, bci: usize, slot: usize, is_parameter: bool) -> String {
        let name = self.attribute.local_variable_name(bci, slot).and_then(|index| self.holder.resolve_name(index).ok());
        if let Some(name) = name { return name; }
        let is_static = self.method.is_static();
        if !is_static && slot == 0 && is_parameter { return "this".to_owned(); }
        let mut at = usize::from(!is_static);
        let position = parameter_types(self.method.get_descriptor()).into_iter().position(|ty| {
            let start = at;
            at += size_of(ty);
            (start..at).contains(&slot)
        });
        match position {
            Some(position) if is_parameter => format!("<parameter{}>", position + 1),
            _ => format!("<local{slot}>"),
        }
    }
}

/// print_klass_name
fn class_name(class: &str) -> String {
    match class {
        "java/lang/Object" => "Object".to_owned(),
        "java/lang/String" => "String".to_owned(),
        _ => class.replace('/', "."),
    }
}

/// print_method_name
fn method_name((class, name, descriptor): &(String, String, String)) -> String {
    let mut parameters = external_parameters(descriptor);
    for parameter in &mut parameters {
        // This also shortens java.lang.StringBuilder.
        if parameter.starts_with("java.lang.Object") || parameter.starts_with("java.lang.String") { parameter.drain(.."java.lang.".len()); }
    }
    format!("{}.{name}({})", class_name(class), parameters.join(", "))
}

/// BytecodeUtils::get_NPE_message_at
pub(crate) fn null_pointer_message(method: &MethodInfo, bci: usize) -> Option<String> {
    // SAFETY: the holder outlives its method.
    let holder = unsafe { method.holder().as_ref()? };
    if holder.get_name() == "jdk/internal/reflect/DirectConstructorHandleAccessor$NativeAccessor" { return None; }
    let builder = MessageBuilder::new(method, holder, method.get_code()?, bci);
    let slot = builder.null_slot(bci)?;
    let mut message = builder.failed_action(bci);
    if builder.cause(&mut message, bci, slot, MAX_CAUSE_DETAIL, false, " because \"") { message.push_str("\" is null"); }
    Some(message)
}
