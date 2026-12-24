//! From compiled code back to the interpreter (HotSpot's Deoptimization and
//! SharedRuntime::generate_deopt_blob).
//!
//! `deoptimize` replaces the return address into a frame by the deoptimization handler of
//! its code. When the call that the frame waits for returns, or an exception comes that
//! has a handler in the method, the handler
//!  1. reads the values of the frame (`fetch_unroll_info`),
//!  2. leaves the frame, and
//!  3. continues in `run_unpacked_frame`, as if the caller had called that. It makes
//!     interpreted frames from the values, one for each inlined method too, and runs
//!     them, and their result is that of the method.
//!
//! No collection can happen in between: the values are nowhere else.

use super::adapters::THREAD;
use super::exceptions::entry_for_caller;
use super::frames::CompiledFrame;
use super::vm_calls::{saved_float_register_offset, saved_register_offset, TrapReason, RESULT};
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use crate::compiler::asm::x86_64::{Reg, Xmm};
use crate::compiler::ci::bytecode_stream::BytecodeStream;
use crate::compiler::ci::signature::BasicType;
use crate::compiler::ci::objects::ObjectConstant;
use crate::compiler::code::nmethod::{BoxCache, FrameState, Nmethod, ObjectValue, Resume, ValueSource};
use crate::compiler::dependencies::join_hierarchy;
use crate::compiler::options::Options;
use crate::compiler::policy;
use crate::runtime::jvm::JavaThread;
use crate::runtime::oopmap::bytecodes::instruction_length_at;
use crate::runtime::types::{ElemType, FieldRef, KlassPtr, Oop, Slot};
use crate::runtime::jvm::vm_direct;
use crate::utils::ju4;
use crate::vm;
use color_eyre::eyre::{eyre, Result};
use std::sync::atomic::{AtomicU64, Ordering};

/// The values of a method in a frame that has been left (vframeArrayElement).
pub(crate) struct UnpackedFrame {
    pub(crate) method: *const MethodInfo,
    /// The bytecode to go on with, or the one that threw the pending exception.
    pub(crate) bci: usize,
    pub(crate) locals: Vec<Slot>,
    pub(crate) stack: Vec<Slot>,
    /// Of a synchronized method, which holds it: the object.
    pub(crate) locked_object: u64,
    /// The slots, of the locals or else of the stack, that get one of `unpacked_objects`.
    missing: Vec<(bool, usize, usize)>,
    /// As in `FrameState`.
    locked: Vec<(bool, usize)>,
}

/// An object that compiled code has done without.
pub(super) struct UnpackedObject {
    class: *const ClassFile,
    length: Option<usize>,
    fields: Vec<(usize, UnpackedValue)>,
    cache: Option<BoxCache>,
}
enum UnpackedValue {
    Bits(Slot),
    /// While others are allocated the collector can move it.
    Reference(ObjectConstant),
    /// Another one that isn't there.
    Missing(usize),
}

const _: () = assert!(matches!(THREAD, Reg::R15));

entry_for_caller!(
    /// Where the deoptimization handler goes once it has left the frame.
    run_unpacked_frame, |thread| thread.run_unpacked_frame().unwrap_or_else(|e| {
        thread.set_pending_report(&e);
        0
    }));

fn describe(method: &MethodInfo, bci: usize) -> String {
    // SAFETY: a class outlives its methods.
    let class = unsafe { method.holder().as_ref() }.map_or("?", |c| c.get_name());
    format!("{class}::{}{} @ {bci}", method.get_name(), method.get_descriptor())
}

impl UnpackedObject {
    /// Deoptimization::get_cached_box. Nothing collects as long as it is used.
    fn cached_box(&self) -> Option<ju4> {
        let (BoxCache { array, low, .. }, [(_, UnpackedValue::Bits(value))]) = (self.cache?, &self.fields[..]) else { return None };
        // SAFETY: classes stay as long as the VM.
        let is_long = unsafe { &*self.class }.get_name() == "java/lang/Long";
        let value = if is_long { value.0 as i64 } else { value.0 as i32 as i64 };
        // SAFETY: a static field with an array of references.
        unsafe {
            let array = (*(array as *const AtomicU64)).load(Ordering::Acquire);
            let index = usize::try_from(value.checked_sub(low)?).ok().filter(|&i| i < (*(array as *const Oop)).len as usize)?;
            Some(FieldRef::load_at(array as usize + ElemType::Ref.base_offset() + (index << ElemType::Ref.log2_size()), ElemType::Ref, Ordering::Acquire).as_ref())
        }
    }
}

impl CompiledFrame<'_> {
    /// Go on in the interpreter once the frame is returned to (frame::deoptimize). Does
    /// nothing for a frame that only an exception without a handler can return to.
    ///
    /// # Safety
    /// The frame's thread doesn't run compiled code meanwhile.
    pub(crate) unsafe fn deoptimize(&self) {
        if !self.info.has_states() || self.is_deoptimized() { return; }
        // SAFETY: parts of a frame that is still active.
        unsafe {
            let return_address = self.sp.sub(1);
            *self.sp.byte_add(self.nmethod.original_pc) = *return_address;
            *return_address = self.nmethod.deoptimization_entry();
        }
    }
}

impl Nmethod {
    fn unpack(&self, sp: *const u64, method: &MethodInfo, bci: usize, state: &FrameState, is_throwing: bool) -> UnpackedFrame {
        let FrameState { locals, stack, resume, locked } = state;
        // A dead one is null, for the collector.
        let mut frame = UnpackedFrame { method, bci, locals: vec![Slot::NONE; locals.len()], stack: vec![], locked_object: 0, missing: vec![], locked: locked.to_vec() };
        for (i, local) in locals.iter().enumerate() {
            if let Some((_, ValueSource::Object(o))) = local { frame.missing.push((true, i, *o)); }
            if let Some((ty, source)) = local { frame.locals[i..i + ty.size()].fill(self.read(sp, source, *ty)); }
        }
        // The method that throws has no stack.
        if !is_throwing || *resume == Resume::Call {
            assert_ne!(*resume, Resume::Throw, "deoptimized in a leaf call");
            for (ty, source) in stack {
                if let ValueSource::Object(o) = source { frame.missing.push((false, frame.stack.len(), *o)); }
                frame.stack.extend(std::iter::repeat_n(self.read(sp, source, *ty), ty.size()));
            }
            if let Resume::After { result, in_vm_result } = *resume {
                // AbstractInterpreter::deopt_continue_after_entry
                let place = match result {
                    _ if in_vm_result => saved_register_offset(RESULT),
                    BasicType::Float | BasicType::Double => saved_float_register_offset(Xmm(0)),
                    _ => saved_register_offset(Reg::Rax),
                };
                let value = self.read(sp, &ValueSource::Frame(place), result);
                frame.stack.extend(std::iter::repeat_n(value, result.size()));
            }
            if *resume != Resume::Reexecute {
                let code = method.get_code().expect("a method with code").get_code_vec();
                frame.bci += instruction_length_at(code, bci) as usize;
            }
        }
        if Options::get().trace_deoptimization {
            eprintln!("Unpacking {}: {resume:x?}, locals {:x?}, stack {:x?}", describe(method, bci), frame.locals, frame.stack);
        }
        frame
    }

    /// A value of the frame, as the interpreter has it in a slot.
    fn read(&self, sp: *const u64, source: &ValueSource, ty: BasicType) -> Slot {
        let bits = match *source {
            ValueSource::Constant(bits) => bits,
            // Until it is there.
            ValueSource::Object(_) => 0,
            // SAFETY: in the frame, its caller's, or where a stub saved the registers.
            ValueSource::Frame(offset) => unsafe { *sp.byte_offset(offset as isize) },
        };
        Slot(if matches!(ty, BasicType::Int | BasicType::Float) { bits as u32 as u64 } else { bits })
    }

}

impl JavaThread {
    /// Deoptimization::fetch_unroll_info. `sp`: that of the frame, whose handler has
    /// called the stub that saved the registers.
    pub(super) fn fetch_unroll_info(&mut self, sp: *const u64) {
        // SAFETY: a deoptimized frame; compiled code stays.
        let (nmethod, info) = unsafe {
            let handler = *sp.sub(1) as usize;
            let broker = vm!(self, compile_broker).as_ref().expect("a compiler");
            let nmethod = broker.find_nmethod(handler).expect("called by compiled code");
            (nmethod, nmethod.debug_info_at(*sp.byte_add(nmethod.original_pc) as usize).unpack())
        };
        let is_throwing = self.has_pending();
        self.compiled.unpacked_objects = info.objects.iter().map(|o| self.unpack_object(nmethod, sp, o)).collect();
        self.compiled.unpacked_frames = info.positions.iter().zip(&info.states).enumerate().map(|(i, (&(method, bci), state))| {
            // SAFETY: a method outlives its code.
            let method = unsafe { &*method };
            let frame = nmethod.unpack(sp, method, bci, state, is_throwing);
            // SAFETY: a slot of the frame.
            UnpackedFrame { locked_object: info.locks[i].map_or(0, |offset| unsafe { *sp.byte_offset(offset as isize) }), ..frame }
        }).collect();
        // TemplateInterpreter::deopt_reexecute_return_entry: the innermost method only had to
        // return, without a result.
        if !is_throwing && info.states.first().is_some_and(|s| s.resume == Resume::Return) { self.compiled.unpacked_frames.remove(0); }
    }

    fn unpack_object(&self, nmethod: &Nmethod, sp: *const u64, object: &ObjectValue) -> UnpackedObject {
        let broker = vm!(self, compile_broker).as_ref().expect("a compiler");
        let value = |ty: BasicType, source: &ValueSource| match (source, nmethod.read(sp, source, ty)) {
            (&ValueSource::Object(other), _) => UnpackedValue::Missing(other),
            (_, oop) if ty == BasicType::Object && oop.0 != 0 => UnpackedValue::Reference(broker.keep(oop.0)),
            (_, bits) => UnpackedValue::Bits(bits),
        };
        let fields = object.fields.iter().map(|(i, ty, source)| (*i, value(*ty, source))).collect();
        UnpackedObject { class: object.class, length: object.length, fields, cache: object.cache }
    }

    /// Deoptimization::realloc_objects and reassign_fields, once the interpreter's frames are
    /// there for the collector. None: there is no memory for them, and an exception is pending.
    fn reallocate_objects(&mut self, objects: &[UnpackedObject]) -> Option<Vec<ju4>> {
        // SAFETY: classes stay as long as the VM.
        let class = |o: &UnpackedObject| unsafe { &*o.class };
        let slots = |o: &UnpackedObject| o.length.map_or_else(|| class(o).size_if_known().expect("a class that has instances"), |length| class(o).array_elem.array_slots(length));
        let bytes = objects.iter().map(|o| Self::bytes_of_slots(slots(o))).sum();
        // The interpreter is before the bytecode that it goes on with.
        let frame = self.frames.last_mut().expect("just pushed");
        frame.last_opcode_pc = frame.pc;
        if !self.ensure_heap_capacity_in_call(bytes) { return None; }
        // From here on nothing collects.
        let oops: Vec<ju4> = objects.iter().map(|o| {
            if let Some(cached) = o.cached_box() { return cached; }
            let klass = KlassPtr::from_ref(class(o));
            match o.length { Some(length) => self.tlab_alloc_array(klass, length), None => self.alloc_obj_fast(klass, slots(o)) }
        }).collect();
        for (o, &oop) in objects.iter().zip(&oops).filter(|(o, _)| o.cached_box().is_none()) {
            for (i, value) in &o.fields {
                let elem = class(o).array_elem;
                let field = if o.length.is_some() { FieldRef::new((elem.base_offset() + (i << elem.log2_size())) as u32, elem) }
                    else { class(o).field_layout_if_built().expect("a class that has instances").entries[*i].field };
                let value = match value { UnpackedValue::Bits(bits) => *bits, UnpackedValue::Reference(object) => Slot::obj_ref(object.oop()), UnpackedValue::Missing(other) => Slot::obj_ref(oops[*other]) };
                // SAFETY: a field of the new object.
                unsafe { field.store(oop, value, Ordering::Relaxed); }
            }
        }
        Some(oops)
    }

    /// Deoptimization::unpack_frames, and then the interpreter. The bits of the
    /// method's result.
    fn run_unpacked_frame(&mut self) -> Result<u64> {
        let mut frames = std::mem::take(&mut self.compiled.unpacked_frames);
        if frames.is_empty() { return Ok(0); }
        let objects = std::mem::take(&mut self.compiled.unpacked_objects);
        let missing: Vec<_> = frames.iter_mut().rev().map(|f| (std::mem::take(&mut f.missing), std::mem::take(&mut f.locked))).collect();
        let depth = self.frames.len() + 1;
        self.run_interpreted(depth, |thread| {
            // The outermost first.
            for frame in frames.into_iter().rev() { thread.push_unpacked_frame(frame); }
            let is_throwing = thread.pending_exception.is_some();
            if let Some(exception) = thread.pending_exception.take() {
                // Its bytecode is the one before the pc.
                thread.frames.last_mut().expect("just pushed").pc += 1;
                if thread.handle_java_exception(exception, depth)?.is_none() {
                    thread.pending_exception = Some(exception);
                    return Ok(false);
                }
            }
            if objects.is_empty() { return Ok(true); }
            let Some(oops) = thread.reallocate_objects(&objects) else {
                while thread.frames.len() >= depth { thread.pop_frame(); }
                return Ok(false);
            };
            // The exception has left some of the frames, and is all that the last one has on its stack.
            let last = thread.frames.len() - depth;
            for (i, (missing, locked)) in missing.iter().enumerate().take(last + 1) {
                let (locals, stack) = { let f = &thread.frames[depth - 1 + i]; (f.local_start, f.stack_start) };
                for &(is_local, slot, object) in missing.iter().filter(|m| m.0 || !is_throwing || i < last) {
                    thread.arena.buf_mut()[if is_local { locals } else { stack } + slot] = Slot::obj_ref(oops[object]);
                }
                // Deoptimization::relock_objects. Nobody else knows them.
                for &(is_method, object) in locked {
                    if is_method { thread.frames.iter_mut().nth(depth - 1 + i).expect("pushed above").sync_obj_ref = oops[object]; }
                    assert!(thread.monitor_try_enter(oops[object]).is_none(), "another thread has locked a new object");
                }
            }
            Ok(true)
        })
    }

    /// Deoptimization::deoptimize_frame for the method that has called the VM:
    /// Runtime1::deoptimize, for what compiled code can't do. The next compilation will
    /// find it resolved. And Deoptimization::uncommon_trap, for code that C2 has made. None:
    /// predicate_failed_trap.
    pub(super) fn uncommon_trap(&mut self, reason: Option<TrapReason>) {
        // SAFETY: called by compiled code.
        let anchor = unsafe { &*self.compiled.frame_anchor };
        let frame = self.last_compiled_frame(anchor).expect("called by compiled code");
        if Options::get().trace_deoptimization {
            // SAFETY: a method outlives its code.
            eprintln!("{} in {}", reason.map_or("PredicateFailed".to_string(), |r| format!("{r:?}")), describe(unsafe { &*frame.info.position().0 }, frame.info.position().1));
        }
        // SAFETY: a method outlives its code.
        let state = &unsafe { &*frame.nmethod.method }.compilation;
        let is_wrong = match reason {
            None => { state.predicate_failed(); true }
            Some(reason) => {
                let (method, bci) = frame.info.position();
                // SAFETY: as above. A method with bytecodes.
                let method = unsafe { &*method };
                let code = method.get_code().expect("compiled code").get_code_vec();
                let data = method.compilation.ensure_data(code);
                let switch = BytecodeStream::starting_at(code, bci).next().filter(|b| matches!(b.op, 0xaa | 0xab));
                if let (TrapReason::UnstableIf, Some(switch)) = (reason, switch) {
                    let states = frame.info.unpack().states;
                    let (ty, source) = states[0].stack.last().expect("the key");
                    data.count_case(&switch, frame.nmethod.read(frame.sp as *const u64, source, *ty).as_int());
                }
                let (is_wrong, is_profile_wrong) = data.record_trap(bci, reason);
                if is_profile_wrong {
                    // SAFETY: as above.
                    for (method, _) in frame.info.positions() { if let Some(data) = unsafe { &*method }.compilation.data() { data.reprofile(); } }
                }
                is_wrong
            }
        };
        if is_wrong {
            frame.nmethod.make_not_entrant();
            // Most likely the interpreter doesn't resolve what the code traps for.
            debug_assert!(!state.is_invalidated_too_often(), "traps again and again");
        }
        // SAFETY: this is its thread.
        unsafe { frame.deoptimize(); }
    }

    /// Runtime1::counter_overflow: `method`, which is inlined in the compiled one that calls
    /// or is that itself, was called or jumped back to `bci` many times. If there is better
    /// code for the loop, the interpreter enters it.
    pub(super) fn counter_overflow(&mut self, method: &MethodInfo, bci: Option<usize>) {
        // SAFETY: called by compiled code.
        let anchor = unsafe { &*self.compiled.frame_anchor };
        let thread = &*self;
        let frame = thread.last_compiled_frame(anchor).expect("called by compiled code");
        let broker = vm!(thread, compile_broker).as_ref().expect("a compiler");
        if policy::compiled_code_event(broker, frame.nmethod, method, bci) {
            // SAFETY: this is its thread.
            unsafe { frame.deoptimize(); }
        }
    }

    /// Deoptimize the compiled frames that `wanted` selects.
    ///
    /// # Safety
    /// This is the current thread, or it is stopped.
    pub(crate) unsafe fn deoptimize_frames(&self, wanted: impl Fn(&Nmethod) -> bool) {
        for frame in self.compiled_frames().filter(|f| wanted(f.nmethod)) {
            // SAFETY: see above.
            unsafe { frame.deoptimize(); }
        }
    }

    /// SystemDictionary::add_to_hierarchy, before the class has instances.
    pub(crate) fn add_to_hierarchy(&mut self, class_name: &str) -> Result<()> {
        let loader = vm!(self, class_loader);
        let loaded = |name: &str| loader.find_loaded_class(name).ok_or_else(|| eyre!("{name} isn't loaded"));
        let class = loaded(class_name)?;
        if class.is_interface() { return Ok(()); }
        let superclass = if class.has_parent() { Some(loaded(class.get_parent_name())?) } else { None };
        let mut interfaces: Vec<&ClassFile> = vec![];
        let mut names = vec![class.get_interfaces_arc()];
        while let Some(some) = names.pop() {
            for name in some.iter() {
                let interface = loaded(name)?;
                if interfaces.iter().any(|&known| std::ptr::eq(known, interface)) { continue; }
                interfaces.push(interface);
                names.push(interface.get_interfaces_arc());
            }
        }
        join_hierarchy(class, superclass, &interfaces);
        let Some(broker) = vm!(self, compile_broker) else { return Ok(()) };
        let wrong = broker.dependents().add_to_hierarchy(class, &interfaces);
        self.deoptimize_dependents(class_name, &wrong);
        Ok(())
    }

    /// MethodHandleNatives.setCallSiteTargetNormal and setCallSiteTargetVolatile.
    pub(crate) fn set_call_site_target(&mut self, site: ju4, target: ju4) -> Result<()> {
        let object = vm!(self, heap).get_obj_view(site)?;
        let store = || object.put_field("target", Slot::obj_ref(target));
        let Some(broker) = vm!(self, compile_broker) else { return store() };
        let wrong = broker.dependents().set_call_site_target(site, store)?;
        self.deoptimize_dependents("a call site", &wrong);
        Ok(())
    }

    /// VM_DeoptimizeMarked: frames of code that `cause` has proved wrong.
    fn deoptimize_dependents(&mut self, cause: &str, wrong: &[*const Nmethod]) {
        if wrong.is_empty() { return; }
        if Options::get().trace_deoptimization { eprintln!("{cause} invalidates {} compiled methods", wrong.len()); }
        let is_wrong = |nmethod: &Nmethod| wrong.contains(&(nmethod as *const _));
        self.at_safepoint(|thread| {
            // SAFETY: the current thread, and stopped ones.
            unsafe { thread.deoptimize_frames(is_wrong); }
            vm_direct!(thread, thread_registry).for_each_other_thread(thread.vm_id, |other| unsafe { other.deoptimize_frames(is_wrong) });
        });
    }

    /// InterfaceSupport::deoptimizeAll, at every nth call from compiled code to the VM.
    pub(super) fn deoptimize_a_lot(&mut self) {
        let Some(interval) = Options::get().deoptimize_a_lot else { return };
        self.compiled.vm_calls = self.compiled.vm_calls.wrapping_add(1);
        // SAFETY: this is the current thread.
        if self.compiled.vm_calls.is_multiple_of(interval) { unsafe { self.deoptimize_frames(|_| true); } }
    }
}
