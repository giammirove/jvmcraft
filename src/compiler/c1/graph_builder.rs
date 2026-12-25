//! From bytecodes to HIR by abstract interpretation (c1_GraphBuilder).

use crate::runtime::jvm::link_resolver::FieldAccess;
use super::canonicalizer::{canonicalize, canonicalize_if, Canonical};
use super::ir::*;
use super::method_scope::{Caller, MethodScope};
use crate::class_loader::methods::MethodInfo;
use crate::compiler::ci::bytecode_stream::{Bytecode, BytecodeStream};
use crate::compiler::ci::call_site::{CallTarget, Linker, INVOKEDYNAMIC, INVOKEVIRTUAL};
use crate::compiler::ci::objects::{FieldValue, ObjectConstant};
use crate::compiler::ci::signature::{BasicType, Signature};
use crate::compiler::ci::{Ci, Unavailable};
use crate::compiler::dependencies::Dependency;
use crate::compiler::options::Options;
use crate::compiler::runtime::dispatch::Selector;
use crate::compiler::method_data::Profile;
use crate::compiler::policy::{notify_mask_in_code, should_not_inline};
use crate::compiler::{Bailout, CompLevel};
use crate::runtime::oopmap::bytecodes::fast;
use crate::runtime::oopmap::cp_adapter::oop_map_at;
use crate::runtime::types::{ElemType, Slot};
use std::rc::Rc;

/// Otherwise the interpreter runs all exception handlers, and the code has only the ways that don't
/// throw. In WebAssembly a handler could be entered only from inside the blocks of what it covers.
const COMPILES_HANDLERS: bool = !cfg!(target_family = "wasm");

/// A block under construction: one of a method's BlockList, an entry block, or what comes
/// behind an inlined call.
#[derive(Default)]
struct Building<'a> {
    /// In the list of a method.
    place: Option<(Rc<MethodScope<'a>>, usize)>,
    /// At the start; known once a predecessor is done.
    state: Option<State>,
    phis: Vec<Value>,
    /// Its bytecodes have been read, or are being.
    visited: bool,
    done: Option<Block>,
    /// Of an exception handler.
    exception: Option<Value>,
    exception_states: Vec<State>,
}

pub(crate) struct GraphBuilder<'a> {
    /// The method being read, and its bytecode.
    pub(super) scope: Rc<MethodScope<'a>>,
    level: CompLevel,
    bci: usize,
    instrs: Vec<Instr>,
    blocks: Vec<Building<'a>>,
    states: Vec<DeoptState>,
    scopes: Vec<Scope>,
    /// Bytes of code in the inlined methods.
    inlined_size: usize,
    dependencies: Vec<Dependency>,
    objects: Vec<ObjectConstant>,
    /// The operand stack before the bytecode being read.
    stack_before: Vec<Value>,
    /// The block being filled, its state and its instructions.
    block: usize,
    state: State,
    appended: Vec<Value>,
    block_handlers: Vec<BlockId>,
    /// Whether what comes next may deoptimize where it doesn't have to.
    pub(super) is_optimistic: bool,
    /// Whether no check of the method's code has failed yet that a trap is behind, at any level.
    pub(super) can_trap: bool,
    /// From where no error can be returned.
    failure: Option<Bailout>,
}

impl<'a> GraphBuilder<'a> {
    pub(crate) fn build(method: &'a MethodInfo, signature: &Signature, vm: &'a Ci, level: CompLevel, osr_bci: Option<usize>) -> Result<Ir, Bailout> {
        // The first block is the entry.
        let scope = Rc::new(MethodScope { first_block: 1, ..MethodScope::new(method, vm, osr_bci)? });
        let mut b = GraphBuilder { scope, level, bci: 0, instrs: vec![], blocks: vec![Building::default()], states: vec![],
            scopes: vec![Scope { method, caller: None, lock: method.is_synchronized().then_some(0) }], inlined_size: 0, dependencies: vec![], objects: vec![], stack_before: vec![], block: 0,
            state: State::default(), appended: vec![], block_handlers: vec![], is_optimistic: !level.is_profiling() && method.compilation.is_optimistic(), can_trap: method.compilation.is_optimistic(), failure: None };
        b.add_blocks_of_scope();

        let params: Vec<_> = signature.params.iter().enumerate().map(|(i, &ty)| b.append_node(ty, Node::Param(i))).collect();
        b.enter_method(&params);
        if method.is_synchronized() { b.lock_method()?; }
        if osr_bci.is_none() { b.count_invocation(); }
        let first = b.scope.block(0);
        b.finish_block(End::Goto(first), false)?;
        let osr_block = osr_bci.map(|bci| b.scope.list.by_bci[&bci]);
        let entry = b.fill_blocks(osr_block)?;
        if osr_bci.is_some() && entry == 0 { return Err("OSR entry that isn't reached"); }
        b.finish(entry)
    }

    /// GraphBuilder::profile_invocation, at the start of a method.
    fn count_invocation(&mut self) {
        if !self.level.is_profiling() { return; }
        let method = self.scope.method;
        let counter = event_counter(method, self.level, false);
        let state = self.save_state(vec![], StateKind::Before);
        let mask = notify_mask_in_code(self.level, false, self.scope.caller.is_some());
        let v = self.append_uncovered(BasicType::Void, Node::CountEvent { method, bci: None, counter, mask });
        self.instrs[v.idx()].state = Some(state);
    }

    /// Where to count what the bytecode being read does.
    fn profile(&self) -> Option<Profile<'a>> {
        if self.level != CompLevel::FullProfile { return None; }
        self.scope.method.compilation.ensure_data(self.scope.code).at(self.bci)
    }
    fn count_cell(&mut self, cell: usize) {
        if let Some(address) = self.profile().map(|p| p.address(cell)) { self.append_node(BasicType::Void, Node::ProfileCount { address }); }
    }
    /// GraphBuilder::type_check and store_indexed: `obj` can be null.
    fn profile_type_check(&mut self, obj: Value) {
        if let Some(p) = self.profile() { self.append_node(BasicType::Void, Node::ProfileType { obj, profile: p.address(0), is_type_check: true }); }
    }

    fn add_blocks_of_scope(&mut self) {
        let scope = &self.scope;
        self.blocks.extend((0..scope.list.blocks.len()).map(|i| Building { place: Some((Rc::clone(scope), i)), ..Default::default() }));
    }

    /// The state at the start of the method being read.
    fn enter_method(&mut self, args: &[Value]) {
        let max_locals = self.scope.method.get_code().map_or(0, |c| c.get_max_locals() as usize);
        self.state = State { locals: vec![None; max_locals], stack: vec![] };
        let mut local = 0;
        for &arg in args {
            self.state.locals[local] = Some(arg);
            local += self.ty(arg).size();
        }
    }

    /// GraphBuilder::iterate_all_blocks, of the method being read. The block to enter the
    /// code at: 0, or one before `osr_block`.
    fn fill_blocks(&mut self, osr_block: Option<usize>) -> Result<usize, Bailout> {
        let scope = Rc::clone(&self.scope);
        let mut entry = 0;
        for &i in &scope.list.reverse_post_order {
            if osr_block == Some(i) { entry = self.add_osr_entry_block(i)?; }
            self.fill_block(i)?;
        }
        Ok(entry)
    }

    /// The blocks that can be reached from `entry`. HotSpot keeps the normal entry in
    /// code for OSR, which nothing calls.
    fn finish(self, entry: usize) -> Result<Ir, Bailout> {
        let blocks = self.blocks.into_iter().map(|b| {
            let loop_entry = b.place.filter(|(method, i)| method.list.blocks[*i].is_loop_header).map(|(method, i)| {
                let bci = method.list.blocks[i].bci;
                LoopEntry { scope: method.id, bci, live_locals: method.liveness.at(bci).to_set() }
            });
            b.done.map(|done| Block { phis: b.phis, exception_states: b.exception_states, loop_entry, ..done })
        }).collect();
        let mut ir = Ir { instrs: self.instrs, blocks: vec![], states: self.states, scopes: self.scopes, dependencies: self.dependencies, objects: self.objects };
        ir.set_blocks(blocks, BlockId(entry as u32));
        ir.eliminate_redundant_phis();
        Ok(ir)
    }

    fn ty(&self, v: Value) -> BasicType { self.instrs[v.idx()].ty }

    pub(super) fn append_node(&mut self, ty: BasicType, node: Node) -> Value {
        match canonicalize(&self.instrs, node) {
            Canonical::Value(v) => v,
            Canonical::Node(node) => {
                let handlers = if node.can_trap(&self.instrs) { self.exception_edges(0) } else { vec![] };
                let state = match node {
                    // Behind the bytecode, whose operands are off the stack.
                    Node::Invoke { .. } | Node::NewInstance(_) | Node::NewArray { .. } | Node::NewMultiArray { .. } | Node::MonitorEnter(_)
                    | Node::GetClass(_) | Node::RegisterFinalizer(_) | Node::ArrayCopy { .. } =>
                        Some(self.save_state(self.state.stack.clone(), StateKind::After)),
                    Node::NullAssert(_) | Node::NotStaticField { .. } | Node::CheckReceiver { .. } | Node::LinkCallSite { .. } => Some(self.save_state(self.stack_before.clone(), StateKind::Before)),
                    _ if !handlers.is_empty() => Some(self.save_state(vec![], StateKind::Exception)),
                    _ => None,
                };
                // For range checks that are moved.
                let before = (self.is_optimistic && matches!(node, Node::LoadIndexed { .. } | Node::StoreIndexed { .. }))
                    .then(|| self.save_state(self.stack_before.clone(), StateKind::Before));
                let v = self.new_instr(ty, node, handlers);
                let instr = &mut self.instrs[v.idx()];
                (instr.state, instr.before) = (state, before);
                self.appended.push(v);
                v
            }
        }
    }
    /// ValueStack::copy, without the dead locals.
    fn save_state(&mut self, stack: Vec<Value>, kind: StateKind) -> StateId {
        let live = self.scope.liveness.at(self.bci);
        let locals = self.state.locals.iter().enumerate().map(|(i, v)| v.filter(|_| live.contains(i))).collect();
        self.states.push(DeoptState { scope: self.scope.id, state: State { locals, stack }, kind });
        StateId(self.states.len() as u32 - 1)
    }
    fn new_instr(&mut self, ty: BasicType, node: Node, handlers: Vec<ExceptionEdge>) -> Value {
        self.instrs.push(Instr { handlers, ..Instr::new(ty, node, self.scope.id, self.bci) });
        Value(self.instrs.len() as u32 - 1)
    }

    /// GraphBuilder::handle_exception: from the current bytecode to the handlers that
    /// cover it, with the current locals, and to those of the methods that this one is
    /// inlined in, from the index `outside` on. An error is kept for `read_block`.
    fn exception_edges(&mut self, outside: usize) -> Vec<ExceptionEdge> {
        let mut edges = vec![];
        let (mut scope, mut bci) = (Rc::clone(&self.scope), self.bci);
        let mut locals = self.state.locals.clone();
        for depth in 0.. {
            for handler_bci in scope.handlers.covering(bci).into_iter().filter(|_| depth >= outside) {
                if !COMPILES_HANDLERS {
                    edges.push(ExceptionEdge { handler: None, depth, handler_bci, state: 0 });
                    continue;
                }
                let handler = scope.block(scope.list.by_bci[&handler_bci]);
                let state = self.enter_handler(handler, &locals);
                edges.push(ExceptionEdge { handler: Some(handler), depth, handler_bci, state });
                if !self.block_handlers.contains(&handler) { self.block_handlers.push(handler); }
            }
            let Some(caller) = &scope.caller else { break };
            locals.clone_from(&caller.state.locals);
            (scope, bci) = (Rc::clone(&caller.scope), caller.bci);
        }
        edges
    }

    /// The index of the state in which a handler is entered with these locals.
    fn enter_handler(&mut self, handler: BlockId, locals: &[Option<Value>]) -> usize {
        let exception = match self.blocks[handler.idx()].exception {
            Some(v) => v,
            None => {
                let v = self.new_instr(BasicType::Object, Node::ExceptionObject, vec![]);
                *self.blocks[handler.idx()].exception.insert(v)
            }
        };
        // Most instructions leave the locals as they are.
        if self.blocks[handler.idx()].exception_states.last().is_none_or(|last| last.locals != locals) {
            let state = State { locals: locals.to_vec(), stack: vec![exception] };
            if let Err(e) = self.merge_into(handler, &state) { self.failure.get_or_insert(e); }
            self.blocks[handler.idx()].exception_states.push(state);
        }
        self.blocks[handler.idx()].exception_states.len() - 1
    }

    /// At the start of a synchronized method.
    fn lock_method(&mut self) -> Result<(), Bailout> {
        let lock = if self.scope.method.is_static() {
            let mirror = &self.scope.pool.holder.java_mirror;
            if mirror.load(std::sync::atomic::Ordering::Acquire) == 0 { return Err("class without a mirror"); }
            self.append_node(BasicType::Object, Node::LoadConstant { address: mirror.as_ptr() as usize })
        } else {
            self.state.locals[0].ok_or("no receiver")?
        };
        self.append_uncovered(BasicType::Void, Node::SetLockedObject(lock));
        // Then the interpreter begins with the first bytecode.
        let state = self.save_state(vec![], StateKind::Before);
        let v = self.append_uncovered(BasicType::Void, Node::MonitorEnter(lock));
        self.instrs[v.idx()].state = Some(state);
        Ok(())
    }

    /// The method's own lock isn't covered by its exception handlers, only by those of
    /// the callers.
    fn append_uncovered(&mut self, ty: BasicType, node: Node) -> Value {
        let handlers = if node.can_trap(&self.instrs) { self.exception_edges(1) } else { vec![] };
        let state = (!handlers.is_empty()).then(|| self.save_state(vec![], StateKind::Exception));
        let v = self.new_instr(ty, node, handlers);
        self.instrs[v.idx()].state = state;
        self.appended.push(v);
        v
    }

    /// GraphBuilder::setup_osr_entry_block: a block that takes the locals from the
    /// interpreter and goes to the block `index` of the list, which is built next.
    /// Its index.
    fn add_osr_entry_block(&mut self, index: usize) -> Result<usize, Bailout> {
        let first = self.scope.block(index);
        let Some(state) = self.blocks[first.idx()].state.clone() else { return Err("OSR entry that isn't reached") };
        if !state.stack.is_empty() { return Err("stack not empty at OSR entry point"); }
        self.bci = self.scope.list.blocks[index].bci;
        let live = oop_map_at(self.scope.pool.holder, self.scope.method, self.bci).ok_or("no oop map at the OSR entry")?.local_refs;
        self.block = self.blocks.len();
        self.blocks.push(Building::default());
        self.state = State { locals: vec![None; state.locals.len()], stack: vec![] };
        let buffer = self.append_node(BasicType::Long, Node::Param(0));
        for (index, local) in state.locals.iter().enumerate() {
            let Some(ty) = local.map(|v| self.ty(v)) else { continue };
            // What the interpreter takes for dead its collector doesn't update.
            let node = if ty == BasicType::Object && !live.contains(&index) { Node::Const(Const::Null) } else { Node::OsrLocal { buffer, index } };
            self.state.locals[index] = Some(self.append_node(ty, node));
        }
        if self.scope.method.is_synchronized() {
            let lock = self.append_node(BasicType::Object, Node::OsrLocal { buffer, index: state.locals.len() });
            self.append_uncovered(BasicType::Void, Node::SetLockedObject(lock));
        }
        let entry = self.block;
        self.finish_block(End::Goto(first), false)?;
        Ok(entry)
    }

    /// GraphBuilder::call_register_finalizer
    fn register_finalizer(&mut self) -> Result<(), Bailout> {
        let receiver = self.state.locals[0].ok_or("no receiver")?;
        // SAFETY: classes stay as long as the VM, and their methods too.
        let (class, is_exact) = match self.instrs[receiver.idx()].node {
            Node::NewInstance(class) => (unsafe { &*class }, true),
            // Of the method that is compiled: nothing else gives a constructor its receiver.
            Node::Param(0) => (unsafe { &*(*self.scopes[0].method).holder() }, false),
            _ => {
                self.append_register_finalizer(receiver);
                return Ok(());
            }
        };
        if is_exact && !class.has_finalizer() { return Ok(()); }
        if !is_exact {
            if let Some(dependency) = Dependency::no_finalizable_subclasses(class) { self.depend_on(dependency); return Ok(()); }
        }
        self.append_register_finalizer(receiver);
        Ok(())
    }
    fn append_register_finalizer(&mut self, receiver: Value) { self.append_node(BasicType::Void, Node::RegisterFinalizer(receiver)); }

    fn method_return(&mut self, value: Option<Value>) -> End {
        if self.scope.method.is_synchronized() {
            let lock = self.append_uncovered(BasicType::Object, Node::LockedObject);
            self.append_uncovered(BasicType::Void, Node::MonitorExit(lock));
        }
        End::Return(value)
    }

    pub(super) fn push(&mut self, ty: BasicType, node: Node) {
        let v = self.append_node(ty, node);
        self.state.stack.push(v);
    }
    fn constant(&mut self, c: Const) { self.push(c.ty(), Node::Const(c)); }
    fn pop(&mut self) -> Result<Value, Bailout> { self.state.stack.pop().ok_or("operand stack underflow") }

    fn fill_block(&mut self, index: usize) -> Result<(), Bailout> {
        let id = self.scope.block(index).idx();
        let Some(state) = self.blocks[id].state.clone() else { return Ok(()) };
        self.block = id;
        self.state = state;
        self.blocks[id].visited = true;
        self.appended.extend(self.blocks[id].exception);
        self.read_block(index)
    }

    /// GraphBuilder::iterate_bytecodes_for_block: append the block `index` of the method
    /// being read to the current block.
    fn read_block(&mut self, index: usize) -> Result<(), Bailout> {
        let scope = Rc::clone(&self.scope);
        let start = scope.list.blocks[index].bci;
        for b in BytecodeStream::starting_at(scope.code, start) {
            if b.bci != start {
                if let Some(&next) = scope.list.by_bci.get(&b.bci) { return self.finish_block(End::Goto(scope.block(next)), false); }
            }
            self.bci = b.bci;
            self.stack_before.clone_from(&self.state.stack);
            let end = match self.bytecode(&b) {
                Err(Unavailable::Unresolved) => Some((End::Deoptimize, false)),
                Err(Unavailable::Unsupported(reason)) => return Err(reason),
                Ok(end) => end,
            };
            if let Some(reason) = self.failure { return Err(reason); }
            // An inlined method that never returns.
            if self.blocks[self.block].done.is_some() { return Ok(()); }
            match (end, &scope.caller) {
                (None, _) => {}
                (Some((End::Return(value), _)), Some(caller)) => {
                    self.state = caller.state.clone();
                    self.state.stack.extend(value);
                    return caller.continuation.map_or(Ok(()), |next| self.finish_block(End::Goto(next), false));
                }
                (Some((end, targets_back)), _) => return self.finish_block(end, targets_back),
            }
        }
        Err("bytecodes end without a return")
    }

    /// GraphBuilder::try_inline_full: go on in the called method instead of calling it,
    /// if that is worth it. The arguments are off the stack.
    fn try_inline(&mut self, callee: &'a MethodInfo, has_receiver: bool, args: &[Value]) -> Result<bool, Bailout> {
        let is_null = |v: Value| self.instrs[v.idx()].node == Node::Const(Const::Null);
        if !Options::get().inline || (has_receiver && is_null(args[0])) || should_not_inline(callee, self.level) || !self.scope.should_inline(callee, self.inlined_size) {
            return Ok(false);
        }
        let Ok(inlined) = MethodScope::new(callee, self.scope.pool.vm, None) else { return Ok(false) };
        // In the caller, whose handlers get the exception.
        if has_receiver { self.append_node(BasicType::Void, Node::NullCheck(args[0])); }

        let first_block = self.blocks.len();
        let is_single_block = matches!(&inlined.list.blocks[..], [only] if !only.is_loop_header && !only.is_handler);
        let continuation = (!is_single_block).then(|| BlockId((first_block + inlined.list.blocks.len()) as u32));
        let state = self.save_state(self.state.stack.clone(), StateKind::Call);
        let (caller, bci) = (Rc::clone(&self.scope), self.bci);
        let id = ScopeId(self.scopes.len() as u32);
        let lock = callee.is_synchronized().then(|| locks(&self.scopes, caller.id).flatten().count());
        self.scopes.push(Scope { method: callee, lock, caller: Some(CallerState { scope: caller.id, bci, state }) });
        self.inlined_size += inlined.code.len();
        self.scope = Rc::new(MethodScope { id, first_block, max_inline_size: caller.nested_max_inline_size(),
            caller: Some(Caller { scope: Rc::clone(&caller), bci, state: std::mem::take(&mut self.state), continuation }), ..inlined });
        self.bci = 0;
        self.enter_method(args);
        if callee.is_synchronized() { self.lock_method()?; }
        self.count_invocation();
        if let Some(next) = continuation {
            self.add_blocks_of_scope();
            self.blocks.push(Building::default());
            self.finish_block(End::Goto(self.scope.block(0)), false)?;
            self.fill_blocks(None)?;
            // Without a state nothing returns.
            if let Some(state) = self.blocks[next.idx()].state.clone() { (self.block, self.state) = (next.idx(), state); }
        } else {
            self.read_block(0)?;
        }
        (self.scope, self.bci) = (caller, bci);
        Ok(true)
    }

    fn finish_block(&mut self, end: End, polls: bool) -> Result<(), Bailout> {
        let end_handlers = if polls || matches!(end, End::Throw(_)) { self.exception_edges(0) } else { vec![] };
        if let Some(reason) = self.failure { return Err(reason); }
        let end_state = if polls || matches!(end, End::Deoptimize) {
            Some(self.save_state(self.stack_before.clone(), StateKind::Before))
        } else if !end_handlers.is_empty() {
            Some(self.save_state(vec![], StateKind::Exception))
        } else {
            None
        };
        let exit = std::mem::take(&mut self.state);
        for s in end.successors() {
            if self.blocks[s.idx()].place.as_ref().is_some_and(|(m, i)| m.list.blocks[*i].is_handler) { return Err("exception handler that is also reached without an exception"); }
            self.merge_into(s, &exit)?;
        }
        self.blocks[self.block].done = Some(Block {
            phis: vec![],
            instrs: std::mem::take(&mut self.appended),
            end,
            end_scope: self.scope.id,
            end_bci: self.bci,
            polls,
            exit,
            preds: vec![],
            critical_edge_split: false,
            end_handlers,
            end_state,
            handlers: std::mem::take(&mut self.block_handlers),
            exception_states: vec![],
            exception_preds: vec![],
            loop_entry: None,
        });
        Ok(())
    }

    fn new_phi(&mut self, block: BlockId, slot: StateSlot, ty: BasicType) -> Value {
        let phi = self.new_instr(ty, Node::Phi { block, slot }, vec![]);
        self.blocks[block.idx()].phis.push(phi);
        phi
    }

    /// BlockBegin::try_merge
    fn merge_into(&mut self, block: BlockId, incoming: &State) -> Result<(), Bailout> {
        let loop_header = self.blocks[block.idx()].place.clone().filter(|(method, i)| method.list.blocks[*i].is_loop_header);
        let slots = |s: &State| (0..s.locals.len()).map(StateSlot::Local).chain((0..s.stack.len()).map(StateSlot::Stack)).collect::<Vec<_>>();
        let set = |s: &mut State, slot, v| match slot {
            StateSlot::Local(i) => s.locals[i] = v,
            StateSlot::Stack(i) => s.stack[i] = v.expect("a stack slot has a value"),
        };
        let Some(mut state) = self.blocks[block.idx()].state.take() else {
            let mut state = incoming.clone();
            if let Some((method, i)) = loop_header {
                let is_handler = method.list.blocks[i].is_handler;
                for slot in slots(&state) {
                    let Some(v) = state.get(slot) else { continue };
                    let ty = self.ty(v);
                    if match slot {
                        StateSlot::Local(i) => (i..i + ty.size()).any(|i| method.list.requires_phi.contains(&i)),
                        // That of a handler is the exception.
                        StateSlot::Stack(_) => !is_handler,
                    } {
                        let phi = self.new_phi(block, slot, ty);
                        set(&mut state, slot, Some(phi));
                    }
                }
            }
            self.blocks[block.idx()].state = Some(state);
            return Ok(());
        };

        if state.stack.len() != incoming.stack.len() { return Err("operand stacks of different depths"); }
        let is_visited = self.blocks[block.idx()].visited;
        for slot in slots(&state) {
            let Some(old) = state.get(slot) else { continue };
            let new = incoming.get(slot);
            let is_phi_of_block = matches!(self.instrs[old.idx()].node, Node::Phi { block: b, .. } if b == block);
            if new.map(|v| self.ty(v)) != Some(self.ty(old)) {
                // Of no use after the merge. A loop that is built already may
                // have used it, though only if the other value never gets there.
                if matches!(slot, StateSlot::Stack(_)) || (is_visited && !is_phi_of_block) { return Err("merge of different types"); }
                self.blocks[block.idx()].phis.retain(|&p| p != old || !is_phi_of_block);
                state.locals[match slot { StateSlot::Local(i) | StateSlot::Stack(i) => i }] = None;
            } else if new != Some(old) && !is_phi_of_block {
                if is_visited { return Err("phi missing in a loop header"); }
                let ty = self.ty(old);
                let phi = self.new_phi(block, slot, ty);
                set(&mut state, slot, Some(phi));
            }
        }
        self.blocks[block.idx()].state = Some(state);
        Ok(())
    }

    fn block_at(&self, bci: usize) -> Result<BlockId, Bailout> {
        self.scope.list.by_bci.get(&bci).map(|&i| self.scope.block(i)).ok_or("jump into an instruction")
    }

    /// Append an instruction. Some: it ends the block, and whether it can jump back.
    fn bytecode(&mut self, b: &Bytecode) -> Result<Option<(End, bool)>, Unavailable> {
        use BasicType::*;
        let scope = Rc::clone(&self.scope);
        let pool = &scope.pool;
        const TYPES: [BasicType; 5] = [Int, Long, Float, Double, Object];
        const ELEMS: [ElemType; 8] = [ElemType::Int, ElemType::Long, ElemType::Float, ElemType::Double, ElemType::Ref, ElemType::Byte,
            ElemType::Char, ElemType::Short];
        let (op, operands, wide) = if b.op == 0xc4 { (b.operands[0], &b.operands[1..], true) } else { (b.op, b.operands, false) };
        let u16_at = |i: usize| (operands[i] as u16) << 8 | operands[i + 1] as u16;
        let index = || if wide { u16_at(0) as usize } else { operands[0] as usize };
        let i32_at = |i: usize| i32::from_be_bytes(operands[i..i + 4].try_into().expect("four bytes"));
        let next = b.bci + 1 + b.operands.len();
        let target = |offset: i32| (b.bci as i32 + offset) as usize;
        let i = |op: u8, first: u8| TYPES[(op - first) as usize % 4];
        match op {
            0x00 => {}
            0x01 => self.constant(Const::Null),
            0x02..=0x08 => self.constant(Const::Int(op as i32 - 3)),
            0x09..=0x0a => self.constant(Const::Long(op as i64 - 9)),
            0x0b..=0x0d => self.constant(Const::Float((op - 0x0b) as f32)),
            0x0e..=0x0f => self.constant(Const::Double((op - 0x0e) as f64)),
            0x10 => self.constant(Const::Int(operands[0] as i8 as i32)),
            0x11 => self.constant(Const::Int(u16_at(0) as i16 as i32)),
            0x12 => self.load_constant(operands[0] as usize)?,
            0x13 | 0x14 => self.load_constant(u16_at(0) as usize)?,
            0x15..=0x19 => self.load_local(index(), TYPES[(op - 0x15) as usize])?,
            0x1a..=0x2d => self.load_local((op - 0x1a) as usize % 4, TYPES[(op - 0x1a) as usize / 4])?,
            0x2e..=0x35 => {
                let elem = ELEMS[(op - 0x2e) as usize];
                let (index, array) = (self.pop()?, self.pop()?);
                self.push(BasicType::of_element(elem), Node::LoadIndexed { array, index, elem });
            }
            0x36..=0x3a => self.store_local(index())?,
            0x3b..=0x4e => self.store_local((op - 0x3b) as usize % 4)?,
            0x4f..=0x56 => {
                let elem = ELEMS[(op - 0x4f) as usize];
                let (value, index, array) = (self.pop()?, self.pop()?, self.pop()?);
                if elem == ElemType::Ref { self.profile_type_check(value); }
                self.append_node(Void, Node::StoreIndexed { array, index, elem, value });
            }
            0x57..=0x5f => self.stack_op(op)?,
            0x60..=0x73 => {
                let kind = [ArithOp::Add, ArithOp::Sub, ArithOp::Mul, ArithOp::Div, ArithOp::Rem][(op - 0x60) as usize / 4];
                self.arith(kind, i(op, 0x60))?;
            }
            0x74..=0x77 => { let x = self.pop()?; self.push(i(op, 0x74), Node::Negate(x)); }
            0x78..=0x7d => {
                let (count, x) = (self.pop()?, self.pop()?);
                let kind = [ShiftOp::Shl, ShiftOp::Shr, ShiftOp::Ushr][(op - 0x78) as usize / 2];
                self.push(TYPES[(op - 0x78) as usize % 2], Node::Shift { op: kind, x, count });
            }
            0x7e..=0x83 => {
                let kind = [ArithOp::And, ArithOp::Or, ArithOp::Xor][(op - 0x7e) as usize / 2];
                self.arith(kind, TYPES[(op - 0x7e) as usize % 2])?;
            }
            0x84 => {
                let delta = if wide { u16_at(2) as i16 as i32 } else { operands[1] as i8 as i32 };
                self.load_local(index(), Int)?;
                self.constant(Const::Int(delta));
                self.arith(ArithOp::Add, Int)?;
                self.store_local(index())?;
            }
            0x85..=0x93 => {
                use Conversion::*;
                let (kind, ty) = [(I2l, Long), (I2f, Float), (I2d, Double), (L2i, Int), (L2f, Float), (L2d, Double),
                    (F2i, Int), (F2l, Long), (F2d, Double), (D2i, Int), (D2l, Long), (D2f, Float),
                    (I2b, Int), (I2c, Int), (I2s, Int)][(op - 0x85) as usize];
                let x = self.pop()?;
                self.push(ty, Node::Convert { op: kind, x });
            }
            0x94..=0x98 => {
                let kind = match op { 0x94 => CompareOp::Long, 0x95 | 0x97 => CompareOp::NanIsLess, _ => CompareOp::NanIsGreater };
                let (y, x) = (self.pop()?, self.pop()?);
                self.push(Int, Node::Compare { op: kind, x, y });
            }
            0x99..=0xa6 | 0xc6 | 0xc7 => {
                let first = if op < 0xc6 { 0x99 } else { 0xc6 };
                let cond = [Cond::Eq, Cond::Ne, Cond::Lt, Cond::Ge, Cond::Gt, Cond::Le][(op - first) as usize % 6];
                if op < 0x9f { self.constant(Const::Int(0)); }
                if op >= 0xc6 { self.constant(Const::Null); }
                let (y, x) = (self.pop()?, self.pop()?);
                let to = target(u16_at(0) as i16 as i32);
                let (then, otherwise) = (self.block_at(to)?, self.block_at(next)?);
                if let Some(is_same) = self.compare_objects(x, y) {
                    let is_taken = is_same == (cond == Cond::Eq);
                    self.count_cell(!is_taken as usize);
                    return Ok(Some((End::Goto(if is_taken { then } else { otherwise }), to <= b.bci)));
                }
                let mut end = canonicalize_if(&self.instrs, cond, x, y, then, otherwise);
                match &mut end {
                    End::If { profile, .. } => *profile = self.profile().map(|p| (p.address(0), p.address(1))),
                    End::Goto(only) => { let is_taken = *only == then; self.count_cell(!is_taken as usize); }
                    _ => {}
                }
                return Ok(Some((end, to <= b.bci)));
            }
            0xa7 | 0xc8 => {
                let to = target(if op == 0xa7 { u16_at(0) as i16 as i32 } else { i32_at(0) });
                self.count_cell(0);
                return Ok(Some((End::Goto(self.block_at(to)?), to <= b.bci)));
            }
            0xaa | 0xab => {
                // Operands are aligned to four bytes from the start of the method.
                let base = (b.bci + 4) / 4 * 4 - b.bci - 1;
                let word = |i: usize| i32_at(base + 4 * i);
                let cases: Vec<(i32, i32)> = if op == 0xaa {
                    let (low, high) = (word(1), word(2));
                    (low..=high).map(|key| (key, word(3 + (key as i64 - low as i64) as usize))).collect()
                } else {
                    (0..word(1) as usize).map(|i| (word(2 + 2 * i), word(3 + 2 * i))).collect()
                };
                let polls = cases.iter().any(|c| c.1 <= 0) || word(0) <= 0;
                let default = self.block_at(target(word(0)))?;
                let cases = cases.into_iter().map(|(key, to)| Ok((key, self.block_at(target(to))?))).collect::<Result<_, Bailout>>()?;
                return Ok(Some((End::Switch { tag: self.pop()?, cases, default, profile: self.profile().map(|p| p.address(0)) }, polls)));
            }
            0xac..=0xb0 => {
                let mut v = self.pop()?;
                // The result is as narrow as the method declares.
                let narrow = match scope.method.get_descriptor().rsplit(')').next() {
                    Some("Z") => {
                        let one = self.append_node(Int, Node::Const(Const::Int(1)));
                        Some(Node::Arith { op: ArithOp::And, x: v, y: one })
                    }
                    Some("B") => Some(Node::Convert { op: Conversion::I2b, x: v }),
                    Some("C") => Some(Node::Convert { op: Conversion::I2c, x: v }),
                    Some("S") => Some(Node::Convert { op: Conversion::I2s, x: v }),
                    _ => None,
                };
                if let Some(node) = narrow { v = self.append_node(Int, node); }
                return Ok(Some((self.method_return(Some(v)), false)));
            }
            0xb1 => {
                if self.scope.method.get_code().is_some_and(|c| c.get_code_vec()[b.bci] == fast::RETURN_REGISTER_FINALIZER) { self.register_finalizer()?; }
                return Ok(Some((self.method_return(None), false)));
            }
            0xb2 => {
                let e = pool.static_field(FieldAccess::GET_STATIC, u16_at(0) as usize, self.scope.method)?;
                let address = e.holder_class().static_field_addr(e.index as usize);
                let ty = BasicType::of_state(e.tos_state);
                let node = Node::LoadStatic { address: address as usize, volatile: e.is_volatile };
                let is_constant = pool.is_constant_static(u16_at(0) as usize, e.holder_class()) && (ty != Object || pool.vm.is_embedded_at(address as usize));
                if !is_constant { self.push(ty, node); return Ok(None); }
                // SAFETY: the field is there as long as the VM.
                let value = Slot(unsafe { &*address }.load(std::sync::atomic::Ordering::Acquire));
                self.push(ty, match ty {
                    Object if value.as_ref() != 0 => Node::LoadConstant { address: address as usize },
                    _ => Node::Const(Const::of(ty, value)),
                });
            }
            0xb3 => {
                let e = pool.static_field(FieldAccess::PUT_STATIC, u16_at(0) as usize, self.scope.method)?;
                let holder = e.holder_class();
                let address = holder.static_field_addr(e.index as usize) as usize;
                let modified_oops = (BasicType::of_state(e.tos_state) == Object).then_some(holder.modified_oops.as_ptr() as usize);
                let value = self.pop()?;
                self.append_node(Void, Node::StoreStatic { address, value, volatile: e.is_volatile, modified_oops });
            }
            0xb4 => {
                // Loads on x86 are in order: a volatile one is like others.
                let e = pool.field(FieldAccess::GET_FIELD, u16_at(0) as usize, self.scope.method)?;
                let obj = self.pop()?;
                let index = u16_at(0) as usize;
                let constant = match self.known_object(obj) {
                    Some(site) if pool.is_call_site_target(index) => pool.vm.call_site_target(site, e.field).map(|(target, dependency)| {
                        self.dependencies.push(dependency);
                        FieldValue::Object(target)
                    }),
                    Some(object) => pool.constant_field(index, object).map(|(value, _)| value),
                    None => None,
                };
                let ty = BasicType::of_state(e.tos_state);
                let node = match constant {
                    None => Node::LoadField { obj, field: e.field, volatile: e.is_volatile },
                    Some(FieldValue::Null) => Node::Const(Const::Null),
                    Some(FieldValue::Primitive(value)) => Node::Const(Const::of(ty, value)),
                    Some(FieldValue::Object(object)) => {
                        let address = object.address();
                        self.objects.push(object);
                        Node::LoadConstant { address }
                    }
                };
                self.push(ty, node);
            }
            0xb5 => {
                let e = pool.field(FieldAccess::PUT_FIELD, u16_at(0) as usize, self.scope.method)?;
                let (value, obj) = (self.pop()?, self.pop()?);
                self.append_node(Void, Node::StoreField { obj, field: e.field, value, volatile: e.is_volatile });
            }
            0xbb => {
                let klass = pool.klass(u16_at(0) as usize)?;
                if !pool.vm.is_initialized(klass) || klass.is_interface() || klass.is_abstract_class() || klass.is_array_klass
                    || klass.size_if_known().is_none() {
                    return Err(Unavailable::Unresolved);
                }
                self.push(Object, Node::NewInstance(klass));
            }
            0xbc | 0xbd => {
                let klass = if op == 0xbc {
                    let name = *["[Z", "[C", "[F", "[D", "[B", "[S", "[I", "[J"].get((operands[0] as usize).wrapping_sub(4)).ok_or("newarray of no type")?;
                    pool.vm.loaded_class(name).ok_or(Unavailable::Unresolved)?
                } else {
                    pool.array_of(pool.klass(u16_at(0) as usize)?)?
                };
                let length = self.pop()?;
                self.push(Object, Node::NewArray { klass, length });
            }
            0xbe => { let x = self.pop()?; self.push(Int, Node::ArrayLength(x)); }
            0xbf => return Ok(Some((End::Throw(self.pop()?), false))),
            0xc0 | 0xc1 => {
                let klass = pool.klass(u16_at(0) as usize);
                let obj = self.pop()?;
                if let Err(Unavailable::Unresolved) = klass {
                    self.append_node(Void, Node::NullAssert(obj));
                    if op == 0xc0 { self.state.stack.push(obj) } else { self.constant(Const::Int(0)) }
                    return Ok(None);
                }
                let klass = klass?;
                if op == 0xc0 && self.known_object(obj).is_some_and(|object| pool.vm.is_instance(object, klass)) {
                    self.state.stack.push(obj);
                    return Ok(None);
                }
                let klass: *const _ = klass;
                self.profile_type_check(obj);
                if op == 0xc0 { self.push(Object, Node::CheckCast { obj, klass }) } else { self.push(Int, Node::InstanceOf { obj, klass }) }
            }
            // By the number of the call site, not by its constant.
            INVOKEDYNAMIC => self.invoke(op, u16_at(2) as usize)?,
            INVOKEVIRTUAL..INVOKEDYNAMIC => self.invoke(op, u16_at(0) as usize)?,
            0xc2 => { let x = self.pop()?; self.append_node(Void, Node::MonitorEnter(x)); }
            0xc3 => { let x = self.pop()?; self.append_node(Void, Node::MonitorExit(x)); }
            0xc5 => {
                let klass = pool.klass(u16_at(0) as usize)?;
                let rank = operands[2] as usize;
                let lengths = self.pop_all(rank)?;
                self.push(Object, Node::NewMultiArray { klass, lengths });
            }
            _ => return Err("bytecode that C1 doesn't compile".into()),
        }
        Ok(None)
    }

    fn pop_all(&mut self, count: usize) -> Result<Vec<Value>, Bailout> {
        let stack = &mut self.state.stack;
        let first = stack.len().checked_sub(count).ok_or("operand stack underflow")?;
        Ok(stack.split_off(first))
    }

    fn invoke(&mut self, op: u8, index: usize) -> Result<(), Unavailable> {
        let site = match self.scope.pool.call_site(op, index) {
            Err(Unavailable::Unresolved) if op == INVOKEDYNAMIC => return self.invoke_unlinked(index),
            site => site?,
        };
        let mut args = self.pop_all(site.signature.params.len())?;
        if args.iter().zip(&site.signature.params).any(|(&v, &ty)| self.ty(v) != ty) { return Err("argument of another type".into()); }
        if let Some(address) = site.appendix {
            let v = self.append_node(BasicType::Object, Node::LoadConstant { address });
            args.push(v);
        }
        let (mut target, mut has_receiver, mut dependency) = (site.target, site.has_receiver, site.dependency);
        if let Some(klass) = site.receiver_constraint { self.append_node(BasicType::Void, Node::CheckReceiver { obj: args[0], klass }); }
        // GraphBuilder::profile_call
        if let (CallTarget::Selected(_), Some(p)) = (target, self.profile()) {
            self.append_node(BasicType::Void, Node::NullCheck(args[0]));
            self.append_node(BasicType::Void, Node::ProfileType { obj: args[0], profile: p.address(0), is_type_check: false });
        } else {
            self.count_cell(0);
        }
        if let Some((known, d)) = self.method_handle_target(target, site.signature.result, &args) {
            has_receiver = matches!(target, CallTarget::LinkTo { linker, .. } if linker != Linker::Static);
            if matches!(target, CallTarget::LinkTo { .. }) { args.pop(); }
            (target, dependency) = (known, d);
        }
        if let CallTarget::Selected(selector) = target {
            if let Some(m) = self.only_method(selector, args[0]) { target = CallTarget::Method(m); }
        }
        if let Some(d) = dependency { self.depend_on(d); }
        if let CallTarget::Method(m) = target {
            // SAFETY: methods stay as long as the VM.
            let method = unsafe { &*m };
            let expected = Signature::of(method);
            if !expected.params.iter().copied().eq(args.iter().map(|&v| self.ty(v))) { return Err("call that doesn't fit the method".into()); }
            if Options::get().inline && self.try_intrinsic(method, &args) { return Ok(()); }
            if expected.result == site.signature.result && self.try_inline(method, has_receiver, &args)? { return Ok(()); }
        }
        let node = Node::Invoke { target, has_receiver, args };
        match site.signature.result {
            BasicType::Void => { self.append_node(BasicType::Void, node); }
            ty => self.push(ty, node),
        }
        Ok(())
    }

    /// GraphBuilder::invoke for an invokedynamic that isn't linked yet (patch_for_appendix): the
    /// first time that it runs links it.
    fn invoke_unlinked(&mut self, index: usize) -> Result<(), Unavailable> {
        let signature = self.scope.pool.dynamic_signature(index).ok_or(Unavailable::Unresolved)?;
        let mut args = self.pop_all(signature.params.len())?;
        if args.iter().zip(&signature.params).any(|(&v, &ty)| self.ty(v) != ty) { return Err("argument of another type".into()); }
        let site = self.append_node(BasicType::Long, Node::LinkCallSite { class: self.scope.pool.holder, index });
        // An adapter without one ignores it.
        args.push(self.append_node(BasicType::Object, Node::Appendix(site)));
        args.push(site);
        self.count_cell(0);
        let node = Node::Invoke { target: CallTarget::Adapter, has_receiver: false, args };
        match signature.result {
            BasicType::Void => { self.append_node(BasicType::Void, node); }
            ty => self.push(ty, node),
        }
        Ok(())
    }

    fn depend_on(&mut self, dependency: Dependency) {
        if !self.dependencies.contains(&dependency) { self.dependencies.push(dependency); }
    }

    /// The one that a call selects for this receiver, if no other is possible
    /// (GraphBuilder::invoke, from "try to find a precise receiver type" on).
    fn only_method(&mut self, selector: Selector, receiver: Value) -> Option<*const MethodInfo> {
        let is_known = |m: &*const MethodInfo| !unsafe { &**m }.is_abstract();
        // Value::exact_type and declared_type
        let class = match self.instrs[receiver.idx()].node {
            // SAFETY: classes stay as long as the VM, and so do their methods.
            Node::NewInstance(klass) => return selector.method(unsafe { &*klass }).filter(is_known),
            Node::LoadConstant { address } => return selector.method(self.scope.pool.vm.klass_of(address)?).filter(is_known),
            // SAFETY: as above.
            Node::CheckCast { klass, .. } => Some(unsafe { &*klass }).filter(|k| !k.is_interface()),
            _ => None,
        };
        if let Some((method, dependency)) = class.and_then(|class| Dependency::unique_concrete_method(class, selector)) {
            self.depend_on(dependency);
            return Some(method);
        }
        let Selector::Interface { interface, .. } = selector else { return None };
        if class.is_some() || !self.is_optimistic { return None; }
        // SAFETY: as above. The verifier doesn't check interface types.
        let (class, only) = Dependency::unique_implementor(unsafe { &*interface })?;
        let (method, dependency) = Dependency::unique_concrete_method(class, selector)?;
        self.depend_on(only);
        self.depend_on(dependency);
        self.append_node(BasicType::Void, Node::CheckReceiver { obj: receiver, klass: class });
        Some(method)
    }

    /// GraphBuilder::try_method_handle_inline: what a call through a MethodHandle or a
    /// MemberName calls, if that is a constant. A MemberName isn't an argument then.
    fn method_handle_target(&self, target: CallTarget, result: BasicType, args: &[Value]) -> Option<(CallTarget, Option<Dependency>)> {
        let pool = &self.scope.pool;
        let (method, known, args) = match target {
            CallTarget::InvokeBasic { form, vmentry, vmtarget } => {
                let method = pool.vm.vmtarget(self.known_object(args[0])?, &[form, vmentry], vmtarget)?;
                (method, (CallTarget::Method(method), None), args)
            }
            CallTarget::LinkTo { linker, vmtarget, .. } => {
                let (&member, args) = args.split_last()?;
                let method = pool.vm.vmtarget(self.known_object(member)?, &[], vmtarget)?;
                let known = match linker {
                    Linker::Static | Linker::Special => (CallTarget::Method(method), None),
                    Linker::Virtual | Linker::Interface => pool.selected_target(method).ok()?,
                };
                (method, known, args)
            }
            _ => return None,
        };
        // ciMethod::is_consistent_info. The result can be ignored.
        let expected = Signature::of(method);
        let is_consistent = expected.params.iter().copied().eq(args.iter().map(|&v| self.ty(v)))
            && (expected.result == result || result == BasicType::Void);
        is_consistent.then_some(known)
    }

    pub(super) fn constant_of(&self, v: Value) -> Option<Const> {
        match self.instrs[v.idx()].node { Node::Const(c) => Some(c), _ => None }
    }

    /// The address of the reference to an object that is a constant.
    pub(super) fn known_object(&self, v: Value) -> Option<usize> {
        match self.instrs[v.idx()].node { Node::LoadConstant { address } => Some(address), _ => None }
    }

    /// Whether two references are the same, if both are constants.
    fn compare_objects(&self, x: Value, y: Value) -> Option<bool> {
        let is_null = |v: Value| self.instrs[v.idx()].node == Node::Const(Const::Null);
        let vm = self.scope.pool.vm;
        match (self.known_object(x), self.known_object(y)) {
            (Some(x), Some(y)) => Some(vm.is_same_object(x, Some(y))),
            (Some(x), None) if is_null(y) => Some(vm.is_same_object(x, None)),
            (None, Some(y)) if is_null(x) => Some(vm.is_same_object(y, None)),
            _ => None,
        }
    }

    fn load_constant(&mut self, index: usize) -> Result<(), Unavailable> {
        let scope = Rc::clone(&self.scope);
        let holder = scope.pool.holder;
        let bits = holder.constant_pool.values[index];
        self.constant(match holder.constant_pool.tags[index] {
            3 => Const::Int(bits as i32),
            4 => Const::Float(f32::from_bits(bits as u32)),
            5 => Const::Long(bits as i64),
            6 => Const::Double(f64::from_bits(bits)),
            7 => {
                let mirror = &scope.pool.klass(index)?.java_mirror;
                if mirror.load(std::sync::atomic::Ordering::Acquire) == 0 { return Err(Unavailable::Unresolved); }
                self.push(BasicType::Object, Node::LoadConstant { address: mirror.as_ptr() as usize });
                return Ok(());
            }
            _ => {
                let address = scope.pool.resolved_reference(index)?;
                // SAFETY: it stays, and no other thread changes null. A dynamic constant can be that.
                if unsafe { address.read_volatile() } == 0 {
                    self.constant(Const::Null);
                    return Ok(());
                }
                self.push(BasicType::Object, Node::LoadConstant { address: address as usize });
                return Ok(());
            }
        });
        Ok(())
    }

    fn load_local(&mut self, index: usize, ty: BasicType) -> Result<(), Bailout> {
        let v = self.state.locals[index].filter(|&v| self.ty(v) == ty).ok_or("local without a value")?;
        self.state.stack.push(v);
        Ok(())
    }

    fn store_local(&mut self, index: usize) -> Result<(), Bailout> {
        let v = self.pop()?;
        let locals = &mut self.state.locals;
        // It may overwrite the second half of the value before it.
        if let Some(before) = index.checked_sub(1) {
            if locals[before].is_some_and(|v| self.instrs[v.idx()].ty.size() == 2) { locals[before] = None; }
        }
        locals[index] = Some(v);
        if self.instrs[v.idx()].ty.size() == 2 { locals[index + 1] = None; }
        Ok(())
    }

    fn arith(&mut self, op: ArithOp, ty: BasicType) -> Result<(), Bailout> {
        let (y, x) = (self.pop()?, self.pop()?);
        self.push(ty, Node::Arith { op, x, y });
        Ok(())
    }

    /// pop to swap. `pop_words` takes the entries that fill one or two slots.
    fn stack_op(&mut self, op: u8) -> Result<(), Bailout> {
        let mut pop_words = |words: usize| -> Result<Vec<Value>, Bailout> {
            let first = self.pop()?;
            if words == 1 || self.ty(first).size() == 2 { return Ok(vec![first]); }
            Ok(vec![self.pop()?, first])
        };
        // (copied, below it)
        let (top, below) = match op {
            0x57 => { pop_words(1)?; return Ok(()); }
            0x58 => { pop_words(2)?; return Ok(()); }
            0x5f => {
                let (y, x) = (self.pop()?, self.pop()?);
                self.state.stack.extend([y, x]);
                return Ok(());
            }
            0x59 => (pop_words(1)?, vec![]),
            0x5a => (pop_words(1)?, pop_words(1)?),
            0x5b => (pop_words(1)?, pop_words(2)?),
            0x5c => (pop_words(2)?, vec![]),
            0x5d => (pop_words(2)?, pop_words(1)?),
            _ => (pop_words(2)?, pop_words(2)?),
        };
        let stack = &mut self.state.stack;
        stack.extend(&top);
        stack.extend(&below);
        stack.extend(&top);
        Ok(())
    }
}

/// The counter of calls or of jumps back that code of a profiling level uses.
fn event_counter(method: &MethodInfo, level: CompLevel, is_backedge: bool) -> usize {
    let state = &method.compilation;
    let (invocations, backedges) = match (level, method.get_code()) {
        (CompLevel::FullProfile, Some(code)) => { let data = state.ensure_data(code.get_code_vec()); (&data.invocations, &data.backedges) }
        _ => (&state.invocations, &state.backedges),
    };
    if is_backedge { backedges.address() } else { invocations.address() }
}

/// LIRGenerator::increment_backedge_counter, once critical edges are split: a conditional
/// jump back has a block of its own.
pub(super) fn count_loops(ir: &mut Ir, level: CompLevel) {
    for b in (0..ir.blocks.len() as u32).map(BlockId) {
        let block = ir.block(b);
        if !block.polls { continue; }
        let (scope, bci, state) = (block.end_scope, block.end_bci, block.end_state);
        let places: Vec<(BlockId, BlockId)> = match block.end {
            End::Goto(to) => vec![(b, to)],
            _ => block.end.successors().into_iter().filter_map(|s| match ir.block(s).end {
                End::Goto(to) if ir.block(s).critical_edge_split => Some((s, to)),
                _ => None,
            }).collect(),
        };
        for (place, to) in places {
            let Some(target) = ir.block(to).loop_entry.as_ref().filter(|l| l.scope == scope && l.bci <= bci).map(|l| l.bci) else { continue };
            // SAFETY: methods stay as long as the VM.
            let method = unsafe { &*ir.scopes[scope.0 as usize].method };
            let node = Node::CountEvent { method, bci: Some(target), counter: event_counter(method, level, true), mask: notify_mask_in_code(level, true, false) };
            let v = ir.add_instr(Instr { state, ..Instr::new(BasicType::Void, node, scope, bci) });
            ir.blocks[place.idx()].instrs.push(v);
        }
    }
}
