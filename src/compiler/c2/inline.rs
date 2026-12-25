//! What takes the place of a call: the method that is called, for one or two classes of the
//! receiver, or the call (share/opto/bytecodeInfo.cpp, callGenerator.cpp, and
//! Compile::call_generator in doCall.cpp).

use super::graph::*;
use super::objects::{instance_of, not_null};
use super::parse::{Caller, Exit, Map, Parser, Scope, NEVER, UNKNOWN_COUNT};
use super::types::{Kind, Reference, Type};
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use crate::compiler::policy::is_mature;
use crate::compiler::ci::call_site::CallTarget;
use crate::compiler::ci::has_balanced_monitors;
use crate::compiler::ci::signature::{BasicType, Signature};
use crate::compiler::code::nmethod::Resume;
use crate::compiler::dependencies::{is_subclass, Dependency};
use crate::compiler::method_data::ProfileKind;
use crate::compiler::options::Options;
use crate::compiler::runtime::dispatch::Selector;
use crate::compiler::runtime::vm_calls::TrapReason;
use crate::compiler::{Bailout, CompLevel};
use std::sync::atomic::Ordering;

// A call costs WebAssembly about twice as much, so more is inlined there.

/// -XX:MaxInlineSize, and FreqInlineSize for calls that run often.
const MAX_INLINE_SIZE: usize = 35;
const FREQ_INLINE_SIZE: usize = 325;
/// -XX:InlineSmallCode, of code that C2 has made.
const INLINE_SMALL_CODE: usize = if cfg!(target_family = "wasm") { 5000 } else { 2500 };
const MAX_TRIVIAL_SIZE: usize = 6;
/// -XX:MaxInlineLevel, MaxForceInlineLevel and MaxRecursiveInlineLevel
const MAX_INLINE_LEVEL: usize = 15;
const MAX_FORCE_INLINE_LEVEL: usize = 100;
const MAX_RECURSIVE_INLINE_LEVEL: usize = if cfg!(target_family = "wasm") { 2 } else { 1 };
const DESIRED_METHOD_LIMIT: usize = 8000;
const NODE_COUNT_INLINING_CUTOFF: usize = 18000;
/// How often a call runs for one of its method: -XX:InlineFrequencyRatio and
/// MinInlineFrequencyRatio.
const INLINE_FREQUENCY_RATIO: f64 = 0.25;
const MIN_INLINE_FREQUENCY_RATIO: f64 = 0.0085;
/// -XX:TypeProfileMajorReceiverPercent
const MAJOR_RECEIVER_PERCENT: u64 = 90;

/// How often a call has run, by its profile, and the receivers of it (ciCallProfile).
struct CallProfile<'a> {
    count: u64,
    /// The most frequent first. More were seen if `is_complete` isn't set.
    receivers: Vec<(&'a ClassFile, u64)>,
    is_complete: bool,
}

fn holder_of(method: &MethodInfo) -> Option<&ClassFile> {
    // SAFETY: the holder outlives its method.
    unsafe { method.holder().as_ref() }
}

impl<'a> Parser<'a> {
    /// Compile::call_generator, and the code for it. The value is that of the call, if it has one
    /// and comes back.
    pub(super) fn call_target(&mut self, target: CallTarget, mut args: Vec<NodeId>, result: BasicType) -> Result<NodeId, Bailout> {
        if self.is_type_flow { return self.make_call(target, &args, result); }
        let selector = match target {
            CallTarget::Method(m) => return self.call_method(m, args, result),
            CallTarget::Selected(selector) => selector,
            _ => return self.make_call(target, &args, result),
        };
        if let Some(m) = self.only_method(selector, args[0]) { return self.call_method(m, args, result); }
        if let Some(v) = self.call_for_receivers(selector, &args, result)? { return Ok(v); }
        if let Some(m) = self.only_implementation(selector, &mut args[0]) {
            if self.is_stopped() { return Ok(self.g.top); }
            return self.call_method(m, args, result);
        }
        self.make_call(target, &args, result)
    }

    /// Compile::optimize_virtual_call: the one that is selected for this receiver, if no other is
    /// possible.
    fn only_method(&mut self, selector: Selector, receiver: NodeId) -> Option<*const MethodInfo> {
        let r = self.g.ty(receiver).as_reference()?;
        let class = r.class()?;
        if r.is_exact { return self.method_for(selector, class); }
        let (method, dependency) = Dependency::unique_concrete_method(class, selector)?;
        self.depend_on(dependency);
        Some(method)
    }
    /// ciMethod::resolve_invoke
    fn method_for(&self, selector: Selector, class: &ClassFile) -> Option<*const MethodInfo> {
        if let Selector::Virtual { class: declared, .. } = selector { if !is_subclass(class, declared) { return None; } }
        // SAFETY: methods stay as long as the VM.
        selector.method(class).filter(|&m| !unsafe { &*m }.is_abstract())
    }

    /// The method of the only class that implements an interface. The verifier doesn't check
    /// interface types, so the code has to.
    fn only_implementation(&mut self, selector: Selector, receiver: &mut NodeId) -> Option<*const MethodInfo> {
        let Selector::Interface { interface, .. } = selector else { return None };
        if self.traps_too_often(TrapReason::ClassCheck) { return None; }
        // SAFETY: classes stay as long as the VM.
        let (class, only) = Dependency::unique_implementor(unsafe { &*interface })?;
        let (method, dependency) = Dependency::unique_concrete_method(class, selector)?;
        self.depend_on(only);
        self.depend_on(dependency);
        let is = self.is_instance(*receiver, class);
        let (fine, otherwise) = self.branch(is, 1.0 - NEVER, UNKNOWN_COUNT);
        if self.is_reached(otherwise) { self.trap(otherwise, TrapReason::ClassCheck); }
        self.map.control = fine;
        if !self.is_stopped() { *receiver = self.sharpen(*receiver, not_null(instance_of(class, false))); }
        Some(method)
    }

    /// CallGenerator::for_predicted_call, for the classes that the profile has seen here. Others
    /// trap if there were none, and are looked up otherwise.
    fn call_for_receivers(&mut self, selector: Selector, args: &[NodeId], result: BasicType) -> Result<Option<NodeId>, Bailout> {
        let Some(profile) = self.call_profile().filter(|p| p.count > 0) else { return Ok(None) };
        let Some(&(first, first_count)) = profile.receivers.first() else { return Ok(None) };
        let has_major = first_count * 100 >= MAJOR_RECEIVER_PERCENT * profile.count;
        let morphism = if profile.is_complete { profile.receivers.len() } else { usize::MAX };
        let probability = |count: u64| (count as f32 / profile.count as f32).clamp(NEVER, 1.0 - NEVER);
        let mut hits = vec![];
        if !has_major && morphism > 2 {
            hits = self.frequent_receivers(selector, args, &profile);
            if hits.is_empty() { return Ok(None); }
        } else {
            let Some(method) = self.method_for(selector, first) else { return Ok(None) };
            hits.push((first, method, probability(first_count)));
        }
        if morphism == 2 {
            let (second, _) = profile.receivers[1];
            // UseOnlyInlinedBimorphic
            if let Some(m) = self.method_for(selector, second).filter(|&m| !has_major || self.can_inline(m, args)) { hits.push((second, m, 1.0 - NEVER)); }
        }
        let reason = if morphism == 2 { TrapReason::Bimorphic } else { TrapReason::ClassCheck };
        let traps = hits.len() == morphism && !self.traps_too_often(reason);

        let klass = self.g.make(Op::LoadKlass, &[NodeId::NONE, args[0]], Type::Raw(None));
        let before = self.map.clone();
        let mut exits = vec![];
        for (class, method, probability) in hits {
            let known = self.class(class);
            let is = self.condition(Op::Cmp(Kind::Raw), Test::Eq, klass, known);
            let (hit, miss) = self.branch(is, probability, UNKNOWN_COUNT);
            if self.is_reached(hit) {
                self.map.control = hit;
                let receiver = self.sharpen(args[0], Type::Ref(Reference { can_be_null: false, is_exact: true, ..instance_of(class, true) }));
                let mut args = args.to_vec();
                args[0] = receiver;
                let value = self.call_method(method, args, result)?;
                if !self.is_stopped() { exits.push(Exit { control: self.map.control, memory: self.map.memory, value }); }
            }
            self.map = Map { control: miss, ..before.clone() };
            if self.is_stopped() { break; }
        }
        if !self.is_stopped() {
            if traps { self.trap(self.map.control, reason); } else {
                let value = self.make_call(CallTarget::Selected(selector), args, result)?;
                if !self.is_stopped() { exits.push(Exit { control: self.map.control, memory: self.map.memory, value }); }
            }
        }
        self.map = before;
        self.join(exits).map(Some)
    }

    /// For a call with more than two classes of receivers, where it is dear: those that are worth a copy of
    /// their method, as in Graal (PolymorphicInliningPhase). With the probability that it is one if it is none before.
    fn frequent_receivers(&self, selector: Selector, args: &[NodeId], profile: &CallProfile<'a>) -> Vec<(&'a ClassFile, *const MethodInfo, f32)> {
        const LEAST_PERCENT: u64 = 5;
        if !cfg!(target_family = "wasm") { return vec![]; }
        let (mut hits, mut left) = (vec![], profile.count);
        for &(class, count) in profile.receivers.iter().filter(|r| r.1 * 100 >= LEAST_PERCENT * profile.count) {
            let Some(method) = self.method_for(selector, class).filter(|&m| self.can_inline(m, args)) else { continue };
            hits.push((class, method, (count as f32 / left as f32).clamp(NEVER, 1.0 - NEVER)));
            left -= count;
        }
        hits
    }

    /// Where several ways come together that differ in nothing but the memory and a value.
    pub(super) fn join(&mut self, exits: Vec<Exit>) -> Result<NodeId, Bailout> {
        match &exits[..] {
            [] => { self.map.control = self.g.top; return Ok(self.g.top); }
            &[Exit { control, memory, value }] => { (self.map.control, self.map.memory) = (control, memory); return Ok(value); }
            _ => {}
        }
        let controls: Vec<_> = std::iter::once(NodeId::NONE).chain(exits.iter().map(|e| e.control)).collect();
        let region = self.g.add(Op::Region, &controls, Type::Control);
        self.map.control = region;
        self.map.memory = if exits.iter().all(|e| e.memory == exits[0].memory) { exits[0].memory } else {
            let ins: Vec<_> = std::iter::once(region).chain(exits.iter().map(|e| e.memory)).collect();
            self.g.make(Op::Phi, &ins, Type::Memory(Alias::ALL))
        };
        if exits.iter().any(|e| !e.value.is_some()) { return Ok(NodeId::NONE); }
        self.merge_values(region, exits.iter().map(|e| e.value)).ok_or("results of different types")
    }

    /// A call of a method that is known.
    fn call_method(&mut self, method: *const MethodInfo, args: Vec<NodeId>, result: BasicType) -> Result<NodeId, Bailout> {
        // SAFETY: methods stay as long as the VM.
        let callee: &'a MethodInfo = unsafe { &*method };
        let expected = Signature::of(callee);
        if !expected.params.iter().copied().eq(args.iter().map(|&v| self.g.ty(v).kind().map_or(BasicType::Void, |k| k.basic_type()))) {
            return Err("call that doesn't fit the method");
        }
        if Options::get().inline { if let Some(v) = self.intrinsic(callee, &args)? { return Ok(v); } }
        if self.can_inline(method, &args) {
            // A loop with several entries, for one, can't be parsed.
            if let Ok(scope) = Scope::new(callee, self.vm, None) {
                let value = self.inline(scope, &args)?;
                // The caller doesn't need it, if it has declared none.
                return Ok(if result == BasicType::Void && !self.is_stopped() { NodeId::NONE } else { value });
            }
        }
        self.make_call(CallTarget::Method(method), &args, result)
    }

    /// CallGenerator::for_direct_call and for_virtual_call
    fn make_call(&mut self, target: CallTarget, args: &[NodeId], result: BasicType) -> Result<NodeId, Bailout> {
        let mut ty = Kind::of(result).map(Type::any);
        if let CallTarget::Method(m) = target {
            // SAFETY: methods stay as long as the VM.
            let method = unsafe { &*m };
            if result == BasicType::Object && Signature::of(method).result == result {
                // SAFETY: the holder outlives its method.
                let pool = crate::compiler::ci::constant_pool::ConstantPool { vm: self.vm, holder: unsafe { &*method.holder() } };
                ty = method.get_descriptor().rsplit(')').next().map(|d| self.declared_type_in(&pool, d));
            }
        }
        self.call_java(target, args, ty, Resume::After { result, in_vm_result: false })
    }

    /// ParseGenerator::generate: the bytecodes of the method in place of the call.
    fn inline(&mut self, scope: Scope<'a>, args: &[NodeId]) -> Result<NodeId, Bailout> {
        for outer in self.callers.iter_mut().map(|c| &mut c.scope).chain([&mut self.scope]) { outer.inlined_size += scope.code.len(); }
        let max_locals = scope.method.get_code().map_or(0, |c| c.get_max_locals() as usize);
        let mut locals = Vec::with_capacity(max_locals);
        for &arg in args {
            locals.push(arg);
            if self.g.ty(arg).kind().is_some_and(|k| k.is_wide()) { locals.push(NodeId::NONE); }
        }
        locals.resize(max_locals, NodeId::NONE);
        let map = Map { control: self.map.control, memory: self.map.memory, locals, ..Map::default() };
        let caller = Caller { scope: std::mem::replace(&mut self.scope, scope), map: std::mem::replace(&mut self.map, map) };
        self.callers.push(caller);
        if self.scope.method.is_synchronized() { self.lock_method()?; }
        self.jump_to(0)?;
        self.parse_blocks()?;
        let Caller { scope, map } = self.callers.pop().expect("pushed above");
        let inlined = std::mem::replace(&mut self.scope, scope);
        self.map = map;
        self.join(inlined.exits)
    }

    /// ciMethod::call_profile_at_bci. None: nothing was counted here, or too little to tell.
    fn call_profile(&self) -> Option<CallProfile<'a>> {
        if !is_mature(self.scope.method) { return None; }
        let profile = self.profile_here()?;
        if !matches!(profile.kind, ProfileKind::Counter | ProfileKind::ReceiverType) { return None; }
        let receivers = profile.receivers();
        let others = profile.count();
        Some(CallProfile { count: others + receivers.iter().map(|r| r.1).sum::<u64>(), receivers, is_complete: others == 0 })
    }

    /// InlineTree::ok_to_inline
    fn can_inline(&self, method: *const MethodInfo, args: &[NodeId]) -> bool {
        let result = self.try_to_inline(method, args);
        if Options::get().print_inlining {
            // SAFETY: methods stay as long as the VM.
            let callee = unsafe { &*method };
            let size = callee.get_code().map_or(0, |c| c.get_code_vec().len());
            eprintln!("{:width$}@ {}   {}::{} ({size} bytes)   {}", "", self.scope.bci, holder_of(callee).map_or("?", |h| h.get_name()), callee.get_name(),
                result.err().unwrap_or("inline (hot)"), width = 30 + 2 * self.callers.len());
        }
        result.is_ok()
    }

    /// InlineTree::try_to_inline. Otherwise why not, in its words.
    fn try_to_inline(&self, method: *const MethodInfo, args: &[NodeId]) -> Result<(), &'static str> {
        // SAFETY: methods stay as long as the VM.
        let callee = unsafe { &*method };
        let (Some(code), Some(holder)) = (callee.get_code(), holder_of(callee)) else { return Err("no bytecodes") };
        if !Options::get().inline || callee.is_scoped() || !self.vm.is_initialized(holder) || Options::get().forbids_inlining(holder.get_name(), callee)
            || Options::get().excludes(holder.get_name(), callee.get_name()) { return Err("not inlineable"); }
        // A static one locks its class object, which is made when it is first needed.
        if callee.is_synchronized() && callee.is_static() && holder.java_mirror.load(Ordering::Acquire) == 0 { return Err("static synchronized, without a mirror"); }

        if !has_balanced_monitors(holder, callee) { return Err("unbalanced monitors"); }

        let size = code.get_code_vec().len();
        let is_forced = callee.is_force_inline();
        if !is_forced && !self.should_inline(callee, holder, size) { return Err("too big"); }
        if let Some(reason) = self.should_not_inline(callee, holder, size).filter(|_| !is_forced) { return Err(reason); }
        if callee.is_accessor() { return Ok(()); }
        if size > MAX_TRIVIAL_SIZE && !is_forced {
            if self.g.nodes.len() > NODE_COUNT_INLINING_CUTOFF { return Err("NodeCountInliningCutoff"); }
            if self.is_not_reached(callee) { return Err("call site not reached"); }
        }

        let level = self.callers.len();
        if level > MAX_FORCE_INLINE_LEVEL { return Err("MaxForceInlineLevel"); }
        // InlineTree::build_inline_tree_for_callee: the frames of method handles don't count.
        let methods = || std::iter::once(self.scope.method).chain(self.callers.iter().rev().map(|c| c.scope.method));
        let adapters = methods().filter(|m| m.is_compiled_lambda_form()).count();
        if level > MAX_INLINE_LEVEL + adapters && !is_forced { return Err("inlining too deep"); }
        // A LambdaForm that calls itself does so for another MethodHandle.
        let is_form = callee.is_compiled_lambda_form();
        let first_of = |i: usize| if i == 0 { &self.map } else { &self.callers[self.callers.len() - i].map };
        let recursions = methods().enumerate().filter(|&(i, m)| std::ptr::eq(m, callee) && (!is_form || first_of(i).locals.first() == args.first())).count();
        if recursions > MAX_RECURSIVE_INLINE_LEVEL { return Err("recursive inlining too deep"); }
        if is_forced || self.scope.inlined_size + size < DESIRED_METHOD_LIMIT { Ok(()) } else { Err("size > DesiredMethodLimit") }
    }

    /// How often the call here runs for one run of its method.
    fn call_frequency(&self) -> f64 {
        let Some(data) = self.scope.method.compilation.data() else { return 0.0 };
        self.call_profile().map_or(0.0, |p| p.count as f64) / data.invocations.count().max(1) as f64
    }

    fn should_inline(&self, callee: &MethodInfo, holder: &ClassFile, size: usize) -> bool {
        if self.call_frequency() >= INLINE_FREQUENCY_RATIO || self.is_needed_by_escape_analysis(callee, holder) { return size <= FREQ_INLINE_SIZE; }
        size <= MAX_INLINE_SIZE && compiled_size(callee).is_none_or(|size| size <= INLINE_SMALL_CODE / 4)
    }
    /// Why not, if it shouldn't be.
    fn should_not_inline(&self, callee: &MethodInfo, holder: &ClassFile, size: usize) -> Option<&'static str> {
        // For WebAssembly a small one can have become big by all the receivers that are inlined in it. Its caller
        // may know which one it is.
        let can_grow = cfg!(target_family = "wasm") && size <= MAX_INLINE_SIZE;
        if !can_grow && compiled_size(callee).is_some_and(|size| size > INLINE_SMALL_CODE) { return Some("already compiled into a big method"); }
        // What throws is rarely worth it.
        let outermost = self.callers.first().map(|c| &c.scope);
        if outermost.is_some_and(|root| self.is_throwable(holder) && !self.is_throwable(root.pool.holder)) { return Some("exception method"); }
        if size <= MAX_TRIVIAL_SIZE { return None; }
        // Without profiles there is nothing to go by (!UseInterpreter).
        if !Options::get().tiered { return None; }
        if !was_executed(callee) { return Some("never executed"); }
        let is_rare = !self.is_needed_by_escape_analysis(callee, holder) && self.call_frequency() < MIN_INLINE_FREQUENCY_RATIO;
        is_rare.then_some("low call site frequency")
    }
    fn is_not_reached(&self, callee: &MethodInfo) -> bool {
        if !Options::get().tiered { return false; }
        match self.call_profile() {
            Some(p) if p.count > 0 => false,
            _ if !was_executed(callee) => true,
            None => false,
            // The start of the method is reached whenever that is.
            Some(_) => !self.scope.is_in_first_block(),
        }
    }

    /// is_init_with_ea: constructors and what they call, boxes and iterators, whose objects may turn out to stay
    /// in the method.
    fn is_needed_by_escape_analysis(&self, callee: &MethodInfo, holder: &ClassFile) -> bool {
        if callee.get_name() == "<init>" { return true; }
        // What an inlined constructor calls of its own class or one above.
        let caller = self.scope.method;
        if caller.get_name() == "<init>" && !self.callers.is_empty() && is_subclass(self.scope.pool.holder, holder) { return true; }
        let is_box = super::boxes::is_box(holder);
        let is_unboxing = |name: &str| name.ends_with("Value") && callee.get_descriptor().starts_with("()");
        if is_box && ((callee.get_name() == "valueOf" && !callee.get_descriptor().starts_with("(Ljava")) || is_unboxing(callee.get_name())) { return true; }
        let result = callee.get_descriptor().rsplit(')').next().and_then(|d| d.strip_prefix('L')?.strip_suffix(';'));
        result.is_some_and(|name| name == "java/util/Iterator" || self.vm.loaded_class(name).is_some_and(|c| self.implements(c, "java/util/Iterator")))
    }
    fn implements(&self, class: &ClassFile, interface: &str) -> bool {
        self.vm.loaded_class(interface).is_some_and(|i| super::memory::is_subtype(class, true, i) == Some(true))
    }
    fn is_throwable(&self, class: &ClassFile) -> bool { self.vm.loaded_class("java/lang/Throwable").is_some_and(|t| is_subclass(class, t)) }
}

/// ciMethod::inline_instructions_size
fn compiled_size(method: &MethodInfo) -> Option<usize> {
    // SAFETY: compiled code stays.
    unsafe { method.compilation.code().as_ref() }.filter(|code| code.level == CompLevel::FullOptimization).map(|code| code.size())
}
/// ciMethod::was_executed_more_than(0), or has_compiled_code
fn was_executed(method: &MethodInfo) -> bool {
    let state = &method.compilation;
    !state.code().is_null() || state.invocations.count() > 0 || state.data().is_some_and(|d| d.invocations.count() > 0)
}
