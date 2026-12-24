//! What an nmethod keeps of the `DebugInfo` of its calls: packed into bytes, with equal parts
//! only once (HotSpot's PcDesc, DebugInformationRecorder and CompressedStream).

use super::nmethod::{BoxCache, DebugInfo, FrameState, ObjectValue, Resume, ValueSource};
use crate::class_loader::{class_file::ClassFile, methods::MethodInfo};
use crate::compiler::ci::signature::BasicType;
use std::collections::HashMap;

/// Of a call: where in the stream the parts of its information are.
struct PcDesc {
    pc_offset: u32,
    /// The number of positions, each with its method and bci, and then each lock.
    scopes: u32,
    oops: u32,
    handlers: u32,
    /// The number of states and where each is, and then the objects.
    states: u32,
}

pub(crate) struct DebugInformation {
    /// By ascending address.
    pcs: Box<[PcDesc]>,
    stream: Box<[u8]>,
    /// The methods and classes in the stream.
    metadata: Box<[*const ()]>,
}

#[derive(Default)]
struct Recorder {
    stream: Vec<u8>,
    /// Where a part is.
    parts: HashMap<Box<[u8]>, u32>,
    metadata: Vec<*const ()>,
    metadata_index: HashMap<*const (), usize>,
}

/// UNSIGNED5's purpose: small numbers in few bytes. Seven bits each, the lowest first.
fn write(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn write_signed(out: &mut Vec<u8>, value: i32) { write(out, ((value << 1) ^ (value >> 31)) as u32 as u64) }

const TYPES: [BasicType; 6] = [BasicType::Int, BasicType::Long, BasicType::Float, BasicType::Double, BasicType::Object, BasicType::Void];

fn type_code(ty: BasicType) -> u8 { TYPES.iter().position(|&t| t == ty).expect("a type") as u8 }

/// No value: a dead local.
const NONE: u8 = 0;
const CONSTANT: u8 = 1;
const FRAME: u8 = 2;
const OBJECT: u8 = 3;

fn write_value(out: &mut Vec<u8>, value: Option<(BasicType, ValueSource)>) {
    let Some((ty, source)) = value else { return out.push(NONE) };
    let mut tag = |kind| out.push(kind | type_code(ty) << 2);
    match source {
        ValueSource::Constant(bits) => { tag(CONSTANT); write(out, bits) }
        ValueSource::Frame(offset) => { tag(FRAME); write_signed(out, offset) }
        ValueSource::Object(i) => { tag(OBJECT); write(out, i as u64) }
    }
}

impl Recorder {
    fn metadata(&mut self, pointer: *const ()) -> u64 {
        *self.metadata_index.entry(pointer).or_insert_with(|| {
            self.metadata.push(pointer);
            self.metadata.len() - 1
        }) as u64
    }

    /// find_sharable_decode_offset
    fn part(&mut self, bytes: Vec<u8>) -> u32 {
        *self.parts.entry(bytes.into()).or_insert_with_key(|bytes| {
            let at = self.stream.len() as u32;
            self.stream.extend_from_slice(bytes);
            at
        })
    }

    fn scopes(&mut self, info: &DebugInfo) -> u32 {
        let mut out = vec![];
        write(&mut out, info.positions.len() as u64);
        for &(method, bci) in &info.positions {
            write(&mut out, self.metadata(method as *const ()));
            write(&mut out, bci as u64);
        }
        for lock in &info.locks {
            out.push(lock.is_some() as u8);
            if let Some(offset) = lock { write_signed(&mut out, *offset); }
        }
        self.part(out)
    }

    fn state(&mut self, state: &FrameState) -> u32 {
        let mut out = vec![];
        write(&mut out, state.locals.len() as u64);
        for &local in &state.locals { write_value(&mut out, local); }
        write(&mut out, state.stack.len() as u64);
        for &value in &state.stack { write_value(&mut out, Some(value)); }
        match state.resume {
            Resume::Reexecute => out.push(0),
            Resume::After { result, in_vm_result } => out.extend([1, type_code(result), in_vm_result as u8]),
            Resume::Return => out.push(2),
            Resume::Call => out.push(3),
            Resume::Throw => out.push(4),
        }
        write(&mut out, state.locked.len() as u64);
        for &(is_method, object) in &state.locked {
            out.push(is_method as u8);
            write(&mut out, object as u64);
        }
        self.part(out)
    }

    fn states(&mut self, info: &DebugInfo) -> u32 {
        let mut out = vec![];
        write(&mut out, info.states.len() as u64);
        for state in &info.states { write(&mut out, self.state(state) as u64); }
        write(&mut out, info.objects.len() as u64);
        for object in &info.objects {
            write(&mut out, self.metadata(object.class as *const ()));
            write(&mut out, object.length.map_or(0, |length| length as u64 + 1));
            write(&mut out, object.fields.len() as u64);
            for &(i, ty, source) in &object.fields {
                write(&mut out, i as u64);
                write_value(&mut out, Some((ty, source)));
            }
            write(&mut out, object.cache.is_some() as u64);
            if let Some(BoxCache { array, class, low }) = object.cache {
                write(&mut out, self.metadata(array as *const ()));
                write(&mut out, self.metadata(class as *const ()));
                write(&mut out, low as u64);
            }
        }
        self.part(out)
    }
}

impl DebugInformation {
    pub(super) fn new(calls: &[DebugInfo]) -> Self {
        let mut r = Recorder::default();
        let pcs = calls.iter().map(|info| {
            let mut oops = vec![];
            write(&mut oops, info.oops.len() as u64);
            for &offset in &info.oops { write_signed(&mut oops, offset); }
            let mut handlers = vec![];
            write(&mut handlers, info.handlers.len() as u64);
            for &((depth, bci), entry) in &info.handlers { for n in [depth, bci, entry] { write(&mut handlers, n as u64); } }
            PcDesc { pc_offset: info.pc_offset as u32, scopes: r.scopes(info), oops: r.part(oops), handlers: r.part(handlers), states: r.states(info) }
        }).collect();
        let packed = DebugInformation { pcs, stream: r.stream.into(), metadata: r.metadata.into() };
        if cfg!(debug_assertions) { for (info, desc) in calls.iter().zip(&packed.pcs) { assert_eq!(*info, CallInfo { of: &packed, desc }.unpack()); } }
        packed
    }

    pub(super) fn at(&self, pc_offset: usize) -> CallInfo<'_> {
        let i = self.pcs.binary_search_by_key(&pc_offset, |d| d.pc_offset as usize).expect("a call without debug information");
        CallInfo { of: self, desc: &self.pcs[i] }
    }
}

/// CompressedReadStream
struct Reader<'a> { of: &'a DebugInformation, at: usize }

impl Reader<'_> {
    fn byte(&mut self) -> u8 {
        self.at += 1;
        self.of.stream[self.at - 1]
    }

    fn number(&mut self) -> u64 {
        let (mut value, mut shift) = (0, 0);
        loop {
            let byte = self.byte();
            value |= ((byte & 0x7f) as u64) << shift;
            if byte < 0x80 { return value; }
            shift += 7;
        }
    }

    fn count(&mut self) -> usize { self.number() as usize }

    fn signed(&mut self) -> i32 {
        let n = self.number() as u32;
        (n >> 1) as i32 ^ -((n & 1) as i32)
    }

    fn metadata<T>(&mut self) -> *const T {
        let i = self.count();
        self.of.metadata[i] as *const T
    }

    fn position(&mut self) -> (*const MethodInfo, usize) { (self.metadata(), self.count()) }

    fn value(&mut self) -> Option<(BasicType, ValueSource)> {
        let tag = self.byte();
        let source = match tag & 3 {
            NONE => return None,
            CONSTANT => ValueSource::Constant(self.number()),
            FRAME => ValueSource::Frame(self.signed()),
            _ => ValueSource::Object(self.count()),
        };
        Some((TYPES[tag as usize >> 2], source))
    }

    fn state(&mut self) -> FrameState {
        FrameState {
            locals: (0..self.count()).map(|_| self.value()).collect(),
            stack: (0..self.count()).map(|_| self.value().expect("a value")).collect(),
            resume: match self.byte() {
                0 => Resume::Reexecute,
                1 => Resume::After { result: TYPES[self.byte() as usize], in_vm_result: self.byte() != 0 },
                2 => Resume::Return,
                3 => Resume::Call,
                _ => Resume::Throw,
            },
            locked: (0..self.count()).map(|_| (self.byte() != 0, self.count())).collect(),
        }
    }

    fn object(&mut self) -> ObjectValue {
        ObjectValue {
            class: self.metadata::<ClassFile>(),
            length: self.count().checked_sub(1),
            fields: (0..self.count()).map(|_| {
                let i = self.count();
                let (ty, source) = self.value().expect("a value");
                (i, ty, source)
            }).collect(),
            cache: (self.count() != 0).then(|| BoxCache { array: self.metadata::<()>() as usize, class: self.metadata(), low: self.number() as i64 }),
        }
    }
}

/// The debug information of a call. As in `DebugInfo`, of which each function reads a part.
#[derive(Copy, Clone)]
pub(crate) struct CallInfo<'a> { of: &'a DebugInformation, desc: &'a PcDesc }

impl<'a> CallInfo<'a> {
    fn read(&self, at: u32) -> Reader<'a> { Reader { of: self.of, at: at as usize } }

    pub(crate) fn positions(&self) -> impl ExactSizeIterator<Item = (*const MethodInfo, usize)> + use<'a> {
        let mut r = self.read(self.desc.scopes);
        (0..r.count()).map(move |_| r.position())
    }

    /// The innermost position.
    pub(crate) fn position(&self) -> (*const MethodInfo, usize) { self.positions().next().expect("at least the method itself") }

    pub(crate) fn locks(&self) -> Vec<Option<i32>> {
        let mut r = self.read(self.desc.scopes);
        let count = r.count();
        for _ in 0..count { r.position(); }
        (0..count).map(|_| (r.byte() != 0).then(|| r.signed())).collect()
    }

    pub(crate) fn oops(&self) -> impl Iterator<Item = i32> + use<'a> {
        let mut r = self.read(self.desc.oops);
        (0..r.count()).map(move |_| r.signed())
    }

    pub(crate) fn handlers(&self) -> impl ExactSizeIterator<Item = ((usize, usize), usize)> + use<'a> {
        let mut r = self.read(self.desc.handlers);
        (0..r.count()).map(move |_| ((r.count(), r.count()), r.count()))
    }

    pub(crate) fn has_states(&self) -> bool { self.read(self.desc.states).count() != 0 }

    pub(crate) fn unpack(&self) -> DebugInfo {
        let mut r = self.read(self.desc.states);
        let states = (0..r.count()).map(|_| { let at = r.number() as u32; self.read(at).state() }).collect();
        DebugInfo {
            pc_offset: self.desc.pc_offset as usize,
            positions: self.positions().collect(),
            locks: self.locks().into(),
            oops: self.oops().collect(),
            handlers: self.handlers().collect(),
            states,
            objects: (0..r.count()).map(|_| r.object()).collect(),
        }
    }
}
