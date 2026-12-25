//! Calls from compiled code to methods without any, and from the interpreter to compiled code
//! (HotSpot's AdapterHandlerLibrary). How the arguments are passed is in `stubs`.

use super::stubs::Adapter;
use crate::class_loader::methods::MethodInfo;
use crate::compiler::ci::signature::{BasicType, Signature};
use crate::compiler::{code::nmethod::Nmethod, policy};
use crate::native::native_args::NativeArgs;
use crate::runtime::jvm::JavaThread;
use crate::runtime::types::Slot;
use crate::runtime::jvm::vm;
use color_eyre::eyre::Result;
use parking_lot::Mutex;
use smallvec::SmallVec;
use fxhash::FxHashMap as HashMap;
use std::sync::atomic::Ordering;

/// What calls to the methods with a signature need (AdapterHandlerEntry).
pub(crate) struct AdapterEntry {
    pub(super) signature: Signature,
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(super) machine: Adapter,
}

/// By signature (AdapterHandlerLibrary). An entry stays as long as the library.
#[derive(Default)]
pub(crate) struct AdapterLibrary(Mutex<HashMap<Signature, Box<AdapterEntry>>>);

impl AdapterLibrary {
    /// The entry of a method, which the method keeps.
    pub(crate) fn entry(&self, method: &MethodInfo) -> &AdapterEntry {
        let known = &method.compilation.adapter;
        // SAFETY: from this library: a method and its compile broker are of one VM.
        if let Some(entry) = unsafe { known.load(Ordering::Acquire).as_ref() } { return entry; }
        let entry = self.entry_for(Signature::of(method));
        known.store(entry as *const AdapterEntry as *mut AdapterEntry, Ordering::Release);
        entry
    }

    pub(crate) fn entry_for(&self, signature: Signature) -> &AdapterEntry {
        let mut entries = self.0.lock();
        let entry: *const AdapterEntry = &**entries.entry(signature).or_insert_with_key(|signature| {
            Box::new(AdapterEntry { signature: signature.clone(), machine: Adapter::new(signature) })
        });
        // SAFETY: boxed, and never removed.
        unsafe { &*entry }
    }
}

impl Nmethod {
    /// The result of `call`, as the interpreter keeps it on the stack.
    pub(crate) fn result_slot(&self, bits: u64) -> Slot {
        Slot(if matches!(self.result, BasicType::Int | BasicType::Float) { bits as u32 as u64 } else { bits })
    }
}

impl JavaThread {
    /// Count a call that VM code makes. Returns the method's compiled code to enter if it has
    /// some, maybe because of this call.
    pub(crate) fn count_call(&mut self, method: &MethodInfo) -> Option<&'static Nmethod> {
        let broker = vm!(self, compile_broker).as_ref()?;
        let state = &method.compilation;
        if state.code().is_null() && state.invocations.invoked() { policy::invocation_event(broker, method); }
        // SAFETY: compiled code stays.
        unsafe { state.code().as_ref() }.filter(|nmethod| self.compiled.can_enter(nmethod))
    }

    /// Call compiled code with arguments from the operand stack, and push the result.
    pub(crate) fn call_compiled(&mut self, nmethod: &Nmethod) {
        let frame = self.frames.last_mut().expect("a caller");
        frame.stack_top -= nmethod.size_of_parameters;
        let args = &raw const self.arena.buf()[frame.stack_top];
        // SAFETY: that is where they are.
        let bits = unsafe { nmethod.call(args, self) };
        if self.has_pending() { return; }
        self.push_result(nmethod, bits);
    }

    /// Push the result of `nmethod` for the youngest interpreted frame.
    pub(crate) fn push_result(&mut self, nmethod: &Nmethod, bits: u64) {
        let value = nmethod.result_slot(bits);
        let frame = self.frames.last_mut().expect("the caller");
        for _ in 0..nmethod.result.size() {
            self.arena.buf_mut()[frame.stack_top] = value;
            frame.stack_top += 1;
        }
    }

    /// Call a method that compiled code calls, with its arguments. The bits of the result.
    pub(super) fn call_method(&mut self, method: &MethodInfo, mut args: impl Iterator<Item = (BasicType, Slot)>) -> Result<u64> {
        // SAFETY: the holder outlives its method.
        let class = || unsafe { method.holder().as_ref() }.map_or("?", |c| c.get_name());
        let (name, descriptor) = (method.get_name(), method.get_descriptor());
        // MethodHandles::jump_to_native_invoker
        if method.is_link_to_native() {
            let values: SmallVec<[u64; 16]> = args.map(|(_, value)| value.0).collect();
            return Ok(self.link_to_native(descriptor, &values)?.0);
        }
        // The machine code of MethodHandles::generate_method_handle_intrinsic
        if method.is_method_handle_intrinsic() {
            let mut args = args.collect();
            let Some(target) = self.method_handle_target(method, &mut args)? else { return Ok(0) };
            return self.call_method(target, args.into_iter());
        }
        if method.is_native() {
            let receiver = if method.is_static() { None } else { args.next().map(|a| a.1.as_ref()) };
            // Filled where it stays: a copy right after the writes would have to wait for them.
            let mut native = NativeArgs { receiver, params: SmallVec::new() };
            for (_, value) in args { native.params.push(value); }
            let linked = method.native_link.get_or_link(class(), name, descriptor);
            return Ok(self.run_native(linked, &native, class(), name, descriptor)?.0);
        }
        if method.get_code().is_none() {
            // SAFETY: classes stay as long as the VM.
            let receiver = args.next().filter(|_| !method.is_static()).map(|receiver| unsafe { &*vm!(self, heap).obj_klass(receiver.1.as_ref()) });
            let error = self.abstract_method_error(method, None, receiver);
            self.pending_exception = Some(self.report_to_exception(&error).0);
            return Ok(0);
        }

        let mut slots: SmallVec<[Slot; 16]> = SmallVec::new();
        for (param, value) in args { for _ in 0..param.size() { slots.push(value); } }
        // SAFETY: these are its arguments.
        if let Some(nmethod) = self.count_call(method) { return Ok(unsafe { nmethod.call(slots.as_ptr(), self) }); }

        self.run_interpreted(self.frames.len() + 1, |thread| {
            thread.push_frame_method_ptr(method, &slots)?;
            Ok(true)
        })
    }

    /// Run the interpreted frames that `push` makes, unless that returns false, for a
    /// compiled caller. The first will be the `depth`th. The bits of its result.
    pub(super) fn run_interpreted(&mut self, depth: usize, push: impl FnOnce(&mut Self) -> Result<bool>) -> Result<u64> {
        // The interpreter also leaves the result with the interpreted caller, which
        // here isn't the caller.
        let stack_top = self.frames.last().map(|f| f.stack_top);
        if !push(self)? { return Ok(0); }
        let result = self.run_frames_from(depth);
        if let (Some(f), Some(top)) = (self.frames.last_mut(), stack_top) { f.stack_top = top; }
        Ok(result?.0)
    }
}
