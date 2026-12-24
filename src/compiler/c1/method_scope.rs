//! A method whose bytecodes the graph builder reads: the one to compile, or one that is
//! inlined (IRScope and GraphBuilder::ScopeData).

use crate::compiler::ci::block_list::BlockList;
use super::ir::{BlockId, ScopeId, State};
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use crate::compiler::ci::{constant_pool::ConstantPool, handler_table::HandlerTable, liveness::MethodLiveness, Ci};
use crate::compiler::options::Options;
use crate::compiler::Bailout;
use std::rc::Rc;

/// C1MaxInlineSize, for calls in the method to compile; NestedInliningSizeRatio is
/// that of a method to its caller, in percent; and C1MaxTrivialSize is the least.
const MAX_INLINE_SIZE: usize = 35;
const NESTED_INLINING_SIZE_RATIO: usize = 90;
const MAX_TRIVIAL_SIZE: usize = 6;
/// C1MaxInlineLevel, and MaxForceInlineLevel for methods with @ForceInline
const MAX_INLINE_LEVEL: usize = 9;
const MAX_FORCE_INLINE_LEVEL: usize = 100;
/// C1MaxRecursiveInlineLevel
const MAX_RECURSIVE_INLINE_LEVEL: usize = 1;
/// C1InlineStackLimit
const INLINE_STACK_LIMIT: usize = 10;
/// DesiredMethodLimit
const DESIRED_METHOD_LIMIT: usize = 8000;

pub(super) struct MethodScope<'a> {
    pub(super) id: ScopeId,
    pub(super) method: &'a MethodInfo,
    pub(super) pool: ConstantPool<'a>,
    pub(super) code: &'a [u8],
    pub(super) list: BlockList,
    pub(super) handlers: HandlerTable,
    pub(super) liveness: MethodLiveness,
    /// That of the first of the list. The others follow.
    pub(super) first_block: usize,
    pub(super) max_inline_size: usize,
    pub(super) caller: Option<Caller<'a>>,
}

/// The call that an inlined method replaces.
pub(super) struct Caller<'a> {
    pub(super) scope: Rc<MethodScope<'a>>,
    pub(super) bci: usize,
    /// Behind the call, whose result is missing.
    pub(super) state: State,
    /// Where the method returns to. None: it is a single block, and becomes a part of the
    /// caller's.
    pub(super) continuation: Option<BlockId>,
}

impl<'a> MethodScope<'a> {
    pub(super) fn new(method: &'a MethodInfo, vm: &'a Ci, osr_bci: Option<usize>) -> Result<Self, Bailout> {
        // Closing a memory session looks at their locals (is_in_scoped_access), for
        // which HotSpot deoptimizes them.
        if method.is_scoped() { return Err("@Scoped method"); }
        let attribute = method.get_code().ok_or("no code")?;
        let code = &attribute.get_code_vec()[..];
        let max_locals = attribute.get_max_locals() as usize;
        let handlers = HandlerTable::new(attribute);
        let list = BlockList::build(code, &handlers, osr_bci, max_locals)?;
        let liveness = MethodLiveness::compute(code, &handlers, max_locals);
        // SAFETY: the holder outlives its method.
        let holder = unsafe { method.holder().as_ref() }.ok_or("method without a holder")?;
        Ok(MethodScope { id: ScopeId(0), method, pool: ConstantPool { vm, holder }, code, list, handlers, liveness,
            first_block: 0, max_inline_size: MAX_INLINE_SIZE, caller: None })
    }

    /// For a method inlined in this one.
    pub(super) fn nested_max_inline_size(&self) -> usize { (self.max_inline_size * NESTED_INLINING_SIZE_RATIO / 100).max(MAX_TRIVIAL_SIZE) }

    /// That of a block of the list.
    pub(super) fn block(&self, index: usize) -> BlockId { BlockId((self.first_block + index) as u32) }

    /// This one and those that it is inlined in.
    fn with_callers(&self) -> impl Iterator<Item = &MethodScope<'a>> {
        std::iter::successors(Some(self), |s| s.caller.as_ref().map(|c| &*c.scope))
    }

    /// GraphBuilder::try_inline_full: whether a call here is worth replacing by `callee`.
    /// `inlined_size`: the bytecodes inlined so far.
    pub(super) fn should_inline(&self, callee: &MethodInfo, inlined_size: usize) -> bool {
        let Some(code) = callee.get_code() else { return false };
        // SAFETY: the holder outlives its method.
        let Some(holder) = (unsafe { callee.holder().as_ref() }) else { return false };
        if !self.pool.vm.is_initialized(holder) || callee.is_dont_inline()
            || Options::get().excludes(holder.get_name(), callee.get_name()) { return false; }
        // A static one locks its class object, which is made when it is first needed.
        if callee.is_synchronized() && callee.is_static() && holder.java_mirror.load(std::sync::atomic::Ordering::Acquire) == 0 { return false; }
        let level = self.with_callers().count() - 1;
        let recursive_level = self.with_callers().filter(|s| std::ptr::eq(s.method, callee)).count();
        if recursive_level > MAX_RECURSIVE_INLINE_LEVEL { return false; }
        if callee.is_force_inline() { return level <= MAX_FORCE_INLINE_LEVEL; }
        let parameters = crate::compiler::ci::signature::Signature::of(callee).params.iter().map(|p| p.size()).sum::<usize>();
        let extra_stack = (code.get_max_stack() as usize + code.get_max_locals() as usize).saturating_sub(parameters);
        let is_throwable_constructor = || callee.get_name() == "<init>" && self.is_throwable(holder)
            && !self.with_callers().last().is_some_and(|root| self.is_throwable(root.pool.holder));
        level <= MAX_INLINE_LEVEL && code.get_code_vec().len() <= self.max_inline_size
            && (recursive_level > 0 || extra_stack <= INLINE_STACK_LIMIT)
            && inlined_size <= DESIRED_METHOD_LIMIT && !is_throwable_constructor()
    }

    fn is_throwable(&self, class: &'a ClassFile) -> bool {
        let superclass = |c: &&'a ClassFile| if c.has_parent() { self.pool.vm.loaded_class(c.get_parent_name()) } else { None };
        std::iter::successors(Some(class), superclass).any(|c| c.get_name() == "java/lang/Throwable")
    }
}
