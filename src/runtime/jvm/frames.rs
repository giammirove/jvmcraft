use super::*;

/// Maximum Java call-stack depth before we throw StackOverflowError. HotSpot's
/// default thread stack (1MB) accommodates ~30k frames; we use a smaller cap
/// because the FrameArena (per-thread) is fixed-size. Mojang's recursive
/// codec/density-function decoders genuinely reach 600-800 frames, so 4096
/// gives reasonable headroom while still catching pathological recursion.
pub(crate) const MAX_FRAME_DEPTH: usize = 4096;

/// Validates the frame-arena invariant: `arena.cursor() == top_frame.stack_end`
/// (or 0 when there is no frame). Built only when `--features migration-asserts`
/// is set; compiled out otherwise. On a violation, panics with the offending
/// site label so we don't have to wait for a downstream symptom.
#[cfg(feature = "migration-asserts")]
macro_rules! assert_arena_invariant {
    ($jt:expr, $where:expr) => {{
        let want = $jt.frames.last().map(|f| f.stack_end).unwrap_or(0);
        let got = $jt.arena.cursor();
        if want != got {
            panic!(
                "[migration-asserts] arena.cursor()={} but top_frame.stack_end={} at {}",
                got, want, $where
            );
        }
    }};
}
#[cfg(not(feature = "migration-asserts"))]
macro_rules! assert_arena_invariant {
    ($jt:expr, $where:expr) => {{}};
}

impl JavaThread {
    /// InstanceKlass::register_finalizer: the object, which can have moved.
    pub(crate) fn register_finalizer(&mut self, object: ju4) -> Result<types::Slot> {
        let object = self.gc_root(object);
        self.call_and_resolve_method("java/lang/ref/Finalizer", "register", "(Ljava/lang/Object;)V", &[types::Slot::obj_ref(object.get())])?;
        Ok(types::Slot::obj_ref(object.get()))
    }

    pub(crate) fn call_and_resolve_method(
        &mut self,
        class_name: &str,
        method_name: &str,
        descriptor: &str,
        args: &[types::Slot],
    ) -> Result<types::Slot> {
        self.call_and_resolve_method_impl(class_name, method_name, descriptor, args)
    }

    #[inline(always)]
    pub(crate) fn call_and_resolve_method_unbox(
        &mut self,
        class_name: &str,
        method_name: &str,
        descriptor: &str,
        args: &[types::Slot],
    ) -> Result<types::Slot> {
        self.call_and_resolve_method_impl(class_name, method_name, descriptor, args)
    }

    fn call_and_resolve_method_impl(
        &mut self,
        class_name: &str,
        method_name: &str,
        descriptor: &str,
        args: &[types::Slot],
    ) -> Result<types::Slot> {
        if self.frames.len() > MAX_FRAME_DEPTH {
            return Err(eyre!("StackOverflowError: frame depth {} in {}.{}", self.frames.len(), class_name, method_name));
        }

        // ── HANDLE DISCIPLINE (1:1 HotSpot: oops held across a safepoint live in
        // Handles) ──────────────────────────────────────────────────────────────
        // `args` is a NATIVE Rust slice the GC cannot scan. Method resolution below
        // (resolve_method_ptr, which can load classes) can trigger a moving collection BEFORE
        // these args are copied into the callee frame. Any reference arg would then
        // be left pointing at freed from-space → the arg is born dangling in the
        // callee (the LambdaMetafactory read-after-free class). So across resolution
        // we PIN every reference arg (receiver + `L`/`[` params, NEVER primitives or
        // cat-2 values — a moving GC must not follow a non-oop that looks like a
        // pointer) as scratch GC roots, then READ THE CURRENT ADDRESS BACK into a
        // refreshed args copy — exactly what a HotSpot Handle does. When there are
        // no ref args (or no `gc`), `args` is used verbatim at zero cost.
        //
        // `rooted` records (arg_index, scratch_index) so we can read each ref back
        // after resolution; `_arg_scope` (RAII) pops all the roots on ANY exit path
        // (return, `?`-error, panic) — the HotSpot HandleMark discipline.
        let _arg_scope = self.scratch_scope();
        let rooted: Vec<(usize, usize)> = {
            let (param_count, _) = crate::utils::descriptor_param_layout(descriptor);
            let offset = args.len().saturating_sub(param_count);
            let mut rooted = Vec::new();
            // Receiver slot(s): always references on a non-static call.
            for (i, arg) in args[..offset].iter().enumerate() {
                let v = arg.as_ref();
                if v != 0 { let si = self.scratch_roots.len(); self.scratch_roots.push(v); rooted.push((i, si)); }
            }
            // Declared params: root only the reference-typed ones.
            let mut pi = offset;
            crate::utils::for_each_param_ref(descriptor, |is_ref| {
                if pi < args.len() {
                    if is_ref {
                        let v = args[pi].as_ref();
                        if v != 0 { let si = self.scratch_roots.len(); self.scratch_roots.push(v); rooted.push((pi, si)); }
                    }
                    pi += 1;
                }
            });
            rooted
        };

        // Java code polls, so a caller with a reference that isn't in a root is wrong.
        self.may_collect();

        // Resolve to the stable *const MethodInfo (our Method*) and borrow it,
        // instead of get_method_by_name which deep-CLONES the whole MethodInfo
        // (Attributes incl. Code bytes + 2 Strings) on every call. Same
        // matching predicate and allow_abstract=false as the old
        // get_method_by_name path (resolve_method_ptr mirrors _find_method).
        // The holder back-pointer yields the declaring class, exactly like
        // invoke_target_ptr.
        let mptr = vm!(self, class_loader)
            .resolve_method_ptr(class_name, method_name, descriptor, false);
        let mptr = match mptr {
            Some(p) => p,
            None => {
                // Preserve the original error shape (CodeNotFound) for callers
                // that match on it (e.g. the linkTo or_else fallback). `_arg_scope`
                // pops the arg roots on this early return.
                return Err(eyre!(errors::InternalError::CodeNotFound(
                    class_name.to_string(), method_name.to_string(), descriptor.to_string())));
            }
        };

        // Read the (possibly relocated) reference args back from their scratch
        // roots into a refreshed copy, then use it in place of the stale `args`.
        // No-op when nothing was rooted. The roots stay pinned until we pop them
        // at scratch_restore below — they also keep the args alive across the arg
        // copy in push_frame_expanding_inner / restore_stack_expanding.
        let refreshed: Vec<types::Slot> = if rooted.is_empty() { Vec::new() } else {
            let mut v = args.to_vec();
            for &(ai, si) in &rooted { v[ai] = types::Slot::obj_ref(self.scratch_at(si)); }
            v
        };
        let args: &[types::Slot] = if refreshed.is_empty() { args } else { &refreshed };
        // SAFETY: resolve_method_ptr returns a pointer into a Box-pinned
        // MethodInfo owned by a Box-pinned ClassFile; both are address-stable.
        let method: &crate::class_loader::methods::MethodInfo = unsafe { &*mptr };
        let holder = method.holder();

        let mut returned = types::Slot::NONE;

        if method.is_native() {
            // Native: push args onto stack (the signature handler pops them)
            self.restore_stack_expanding(args, descriptor)?;
            // Linked once per method, by its declaring class.
            self.call_native_method(method)?;
            // The result handler pushed the value (nothing if it threw).
            if !crate::utils::return_is_void(descriptor) && !self.has_pending() {
                returned = if crate::utils::return_is_cat2(descriptor) { self.pop_stack_cat2()? }
                else { self.pop_stack()? };
            }
        } else {
            let had_caller = !self.frames.is_empty();
            // Reuse the method we already resolved above, instead of
            // re-resolving inside push_frame_expanding. Extract the code pieces
            // directly from the borrowed method.
            match method.get_code() {
                Some(code) => {
                    let max_locals = code.get_max_locals();
                    let max_stack = code.get_max_stack();
                    let code_arc = code.get_code_vec().clone();
                    let is_sync = method.is_synchronized();
                    let is_static = method.is_static();
                    let mc_arc = if holder.is_null() {
                        vm!(self, class_loader).intern(class_name)
                    } else {
                        unsafe { &*holder }.get_name_arc().clone()
                    };
                    self.push_frame_expanding_inner(
                        mc_arc, method_name, descriptor, args,
                        max_locals, max_stack, code_arc, is_sync, is_static, holder, mptr)?;
                }
                None => {
                    // No code (abstract/native shouldn't reach here) — fall back.
                    self.push_frame_expanding(class_name, method_name, descriptor, args)?;
                }
            }
            let ret_slot = self.run_frame_dispatch()?;
            // If the nested dispatch unwound with an UNHANDLED pending exception
            // (dispatch_loop returns Ok(None) and re-arms pending_exception when
            // no handler exists within its min_frames window), there is no return
            // value on the stack — popping one would corrupt the operand stack
            // (off-by-one) and silently swallow the exception. Propagate it so the
            // caller's dispatch loop runs handle_java_exception against ITS frames
            // (where the real catch handler lives, e.g. the InterruptedException
            // catch around a wait()/sleep() call).
            if self.has_pending() {
                // `_arg_scope` pops the arg roots on this unwind path.
                return Ok(types::Slot::NONE);
            }
            if !crate::utils::return_is_void(descriptor) {
                if had_caller && !self.frames.is_empty() {
                    returned = if crate::utils::return_is_cat2(descriptor) { self.pop_stack_cat2()? }
                    else { self.pop_stack()? };
                } else {
                    returned = ret_slot;
                }
            }
        }

        // `_arg_scope` drops here: the args have been copied into the callee frame
        // (or consumed by the native), so the arg roots are popped automatically.
        Ok(returned)
    }

    /// invokeBasic's `invoke_target(vmtarget)` (HotSpot Zero
    /// methodHandles_zero.cpp:41/119). Pushes the target frame from a
    /// pre-resolved `*const MethodInfo`, copying `args` VERBATIM — they were
    /// popped raw by exec_invoke_polymorphic, so cat-2 already occupies two
    /// slots and must NOT be re-expanded (unlike invoke_target_ptr, which
    /// expands from the collapsed linkTo representation). Leaves the callee's
    /// return value on the caller's operand stack (returns nothing) exactly
    /// like the name-based dispatch_invokebasic_target it replaces.
    /// SAFETY: `method_ptr` is a Box-pinned MethodInfo (vmtarget set at
    /// resolution); its `holder()` is a Box-pinned ClassFile.
    pub(crate) fn invoke_basic_target_ptr(
        &mut self,
        method_ptr: *const crate::class_loader::methods::MethodInfo,
        args: &[types::Slot],
    ) -> Result<()> {
        self.push_frame_method_ptr(method_ptr, args)?;
        self.run_frame()
    }

    /// Runs a method, with `args` in the raw layout, and takes its result.
    pub(crate) fn call_method_ptr(
        &mut self,
        method_ptr: *const crate::class_loader::methods::MethodInfo,
        args: &[types::Slot],
        is_void: bool,
        is_cat2: bool,
    ) -> Result<types::Slot> {
        let has_caller = !self.frames.is_empty();
        self.push_frame_method_ptr(method_ptr, args)?;
        let result = self.run_frame_dispatch()?;
        if is_void || self.has_pending() { return Ok(types::Slot::NONE); }
        if !has_caller { return Ok(result); }
        if is_cat2 { self.pop_stack_cat2() } else { self.pop_stack() }
    }

    /// Push a frame for `method_ptr` with `args` (raw layout) as its first
    /// locals, without running it: the interpreter loop executes it next.
    pub(crate) fn push_frame_method_ptr(
        &mut self,
        method_ptr: *const crate::class_loader::methods::MethodInfo,
        args: &[types::Slot],
    ) -> Result<()> {
        self.push_activation(method_ptr, args)?;
        // SAFETY: just used; the holder outlives its method.
        let method = unsafe { &*method_ptr };
        let (is_sync, is_static) = (method.is_synchronized(), method.is_static());
        // Static-synchronized invokeBasic targets are very rare; only then is
        // the declaring-class name needed for the class-mirror monitor.
        let monitor_class = unsafe { method.holder().as_ref() }.filter(|_| is_sync && is_static).map(|h| h.get_name_arc().clone());
        self.acquire_method_monitor_fast(is_sync, is_static, monitor_class.as_deref().unwrap_or(""));
        Ok(())
    }

    /// Push the frame of a method that compiled code has begun. There is always room for it.
    #[cfg(jit)]
    pub(crate) fn push_unpacked_frame(&mut self, unpacked: crate::compiler::runtime::deoptimization::UnpackedFrame) {
        self.push_activation_with(unpacked.method, &unpacked.locals, |arena, slots| Ok(arena.alloc_unpacked(slots))).expect("a method with code");
        let frame = self.frames.last_mut().expect("just pushed");
        frame.pc = unpacked.bci;
        frame.sync_obj_ref = unpacked.locked_object;
        let bottom = frame.stack_top;
        frame.stack_top += unpacked.stack.len();
        self.arena.buf_mut()[bottom..bottom + unpacked.stack.len()].copy_from_slice(&unpacked.stack);
    }

    /// Whether compiled code can be entered from the youngest interpreted frame. HotSpot's checks
    /// at its entry that the interpreted frames for it would fit too. Here they have a reserve,
    /// which must not be in use.
    #[cfg(jit)]
    #[inline(always)]
    pub(crate) fn has_room_for_compiled(&self) -> bool {
        self.frames.len() <= MAX_FRAME_DEPTH && self.arena.has_room()
    }

    /// Without locking.
    fn push_activation(&mut self, method_ptr: *const crate::class_loader::methods::MethodInfo, args: &[types::Slot]) -> Result<()> {
        if self.frames.len() > MAX_FRAME_DEPTH {
            return Err(eyre!("StackOverflowError: frame depth {}", self.frames.len()));
        }
        self.push_activation_with(method_ptr, args, |arena, slots| arena.alloc(slots))
    }

    /// `alloc`: the place of so many slots.
    #[inline(always)]
    fn push_activation_with(&mut self, method_ptr: *const crate::class_loader::methods::MethodInfo, args: &[types::Slot],
        alloc: impl FnOnce(&mut crate::runtime::arena::FrameArena, usize) -> Result<usize>) -> Result<()> {
        let method: &crate::class_loader::methods::MethodInfo = unsafe { &*method_ptr };
        let holder = method.holder();
        let code = method.get_code()
            .ok_or_else(|| eyre!("invoke_basic_target_ptr: target has no code"))?;
        let max_locals = code.get_max_locals();
        let max_stack = code.get_max_stack();
        let code_arc = code.get_code_vec().clone();
        // Verbatim push: args become the callee's first locals as-is.
        let local_capacity = (max_locals as usize).max(args.len()); // JVMS: max_locals includes the parameters
        let stack_capacity = (max_stack as usize).max(16);
        let total = local_capacity + stack_capacity;
        let local_start = alloc(&mut self.arena, total)?;
        let stack_start = local_start + local_capacity;
        let buf = self.arena.buf_mut();
        buf[local_start..local_start + args.len()].copy_from_slice(args);
        buf[local_start + args.len()..stack_start].fill(types::Slot::NONE);
        let stack_end = local_start + total;
        let frame = if !holder.is_null() {
            // Common case: we hold the stable Method* and its Box-pinned holder
            // ClassFile (which owns the Code bytes for the frame's life), so
            // push via new_with_method — name/descriptor are reached through
            // the Method* on cold paths, with NO per-push Arc::from(name/desc)
            // + pool_str mutex interning that the legacy Frame::new did.
            frame::Frame::new_with_method(
                method_ptr, code_arc.as_ptr(), code_arc.len(),
                local_start, local_capacity, stack_start, stack_end, holder,
            )
        } else {
            // Rare holder-less LambdaForm: no Method holder to reach the name
            // through, and code_arc has no ClassFile owner — keep the legacy
            // interning path (Frame::new takes the code Arc's ptr/len and
            // interns the names; correctness over speed for this cold case).
            frame::Frame::new(
                std::sync::Arc::from("java/lang/invoke/LambdaForm"),
                std::sync::Arc::from(method.get_name()),
                std::sync::Arc::from(method.get_descriptor()),
                code_arc.clone(),
                local_start, local_capacity, stack_start, stack_end, std::ptr::null(),
            )
        };
        self.frames.push(frame);
        Ok(())
    }

    /// In-place (zero-copy) variant of `invoke_basic_target_ptr` — the 1:1
    /// analogue of HotSpot's `MethodHandles::invoke_target`
    /// (methodHandles_zero.cpp), which "trims back the stack to put the
    /// parameters at the top" and jumps, never moving the args. Instead of
    /// receiving an `&[Slot]` snapshot, this OVERLAPS the caller's top
    /// `total_slots` operand slots as the callee's first locals — exactly like
    /// `pop_args_and_push_frame_cached_inner` does for normal invokes — so the
    /// args never leave the arena. No per-call Vec, no copy_from_slice.
    ///
    /// PRECONDITIONS (caller must guarantee; this is why the cold MH paths keep
    /// the snapshotting `invoke_basic_target_ptr`):
    /// 1. The `total_slots` args (receiver MH + params, cat-2 already doubled)
    ///    are the top of the CURRENT frame's operand stack.
    /// 2. `arena.ptr == caller.stack_end` — nothing has allocated on the frame
    ///    arena since those args were pushed (NO init_class / Holder gen /
    ///    asType rewrite in between). The LambdaForm$MH steady-state path
    ///    satisfies this (init ran on an earlier call; the guard skips it).
    /// 3. Args are used VERBATIM (no cat-2 re-expansion) — true for invokeBasic
    ///    on a LambdaForm$MH/N.invoke target.
    ///
    /// SAFETY: `method_ptr` is a Box-pinned MethodInfo; its holder is a
    /// Box-pinned ClassFile (stable). The receiver-null check matches the
    /// snapshot path's `args[0]` usage (caller already validated the receiver).
    pub(crate) fn invoke_basic_target_ptr_overlap(
        &mut self,
        method_ptr: *const crate::class_loader::methods::MethodInfo,
        total_slots: usize,
    ) -> Result<()> {
        if self.push_basic_target_ptr_overlap(method_ptr, total_slots)? { self.run_frame()?; }
        Ok(())
    }

    /// The push half of `invoke_basic_target_ptr_overlap`: the target's
    /// activation is pushed over the caller's top `total_slots` slots and left
    /// for the running dispatch loop (HotSpot: the method-handle entry jumps to
    /// the target in the same interpreter activation). Only for callers that
    /// return straight to the interpreter loop (an invoke bytecode's arm).
    /// False if there is nothing left to run: the target had compiled code, and
    /// its result is on the caller's stack or an exception is pending.
    pub(crate) fn push_basic_target_ptr_overlap(
        &mut self,
        method_ptr: *const crate::class_loader::methods::MethodInfo,
        total_slots: usize,
    ) -> Result<bool> {
        if self.frames.len() > MAX_FRAME_DEPTH {
            return Err(eyre!("StackOverflowError: frame depth {}", self.frames.len()));
        }
        #[cfg(jit)]
        // SAFETY: see above.
        if let Some(nmethod) = self.count_call(unsafe { &*method_ptr }) {
            if !self.has_room_for_compiled() { return Err(eyre!("StackOverflowError: no slots")); }
            self.call_compiled(nmethod);
            return Ok(false);
        }
        let method: &crate::class_loader::methods::MethodInfo = unsafe { &*method_ptr };
        let holder = method.holder();
        let code = method.get_code()
            .ok_or_else(|| eyre!("invoke_basic_target_ptr_overlap: target has no code"))?;
        let max_locals = code.get_max_locals();
        let max_stack = code.get_max_stack();
        let code_ptr = code.get_code_vec().as_ptr();
        let code_len = code.get_code_vec().len();
        let is_sync = method.is_synchronized();
        let is_static = method.is_static();

        // Overlap: the callee's locals START at the caller's args (in place).
        let frame = self.frames.last_mut().unwrap();
        if frame.stack_top < frame.stack_start + total_slots {
            internal_error!("invoke_basic_overlap: stack underflow");
        }
        let pop_start = frame.stack_top - total_slots;
        frame.stack_top = pop_start;

        let local_capacity = (max_locals as usize).max(total_slots); // JVMS: max_locals includes the parameters
        let stack_capacity = (max_stack as usize).max(16);
        let total = local_capacity + stack_capacity;
        // dealloc_to/alloc only move the arena cursor — the args at
        // pop_start..pop_start+total_slots stay in place (precondition 2).
        let local_start = pop_start;
        self.arena.alloc_at(local_start, total)?;
        let stack_start = local_start + local_capacity;

        // Zero only the non-arg locals + operand window (args already present).
        let buf = self.arena.buf_mut();
        buf[(local_start + total_slots)..(local_start + total)].fill(types::Slot::NONE);
        let stack_end = local_start + total;

        let frame = if !holder.is_null() {
            frame::Frame::new_with_method(
                method_ptr, code_ptr, code_len,
                local_start, local_capacity, stack_start, stack_end, holder,
            )
        } else {
            frame::Frame::new(
                std::sync::Arc::from("java/lang/invoke/LambdaForm"),
                std::sync::Arc::from(method.get_name()),
                std::sync::Arc::from(method.get_descriptor()),
                code.get_code_vec().clone(),
                local_start, local_capacity, stack_start, stack_end, std::ptr::null(),
            )
        };
        let monitor_class: Option<std::sync::Arc<str>> =
            if is_sync && is_static && !holder.is_null() {
                Some(unsafe { &*holder }.get_name_arc().clone())
            } else { None };
        self.frames.push(frame);
        self.acquire_method_monitor_fast(
            is_sync, is_static, monitor_class.as_deref().unwrap_or(""));
        Ok(true)
    }

    /// Diagnostic: summarize the top `n` frames as "Class.method:pc" strings.
    /// Used by the GC stall detector to see where an IN_JAVA thread is wedged.
    pub fn debug_top_frames(&self, n: usize) -> String {
        self.vframes().take(n)
            .map(|f| f.to_string())
            .collect::<Vec<_>>()
            .join(" <- ")
    }

    /// Diagnostic (JVMCRAFT_STW_MISSED_ROOT_CHECK): map each missed-root slot
    /// pointer back to the frame/method/bci + slot kind that owns it, so the
    /// under-approximating GenerateOopMap entry can be named and fixed. Each
    /// tuple is (slot_ptr, old_from_addr, forwardee) as recorded by the
    /// collector's detector: the slot still holds `old_from_addr`, whose header
    /// is now forwarded to `forwardee` (to-space) — proof the object is live and
    /// this slot was missed by the precise map. Slot pointers name a `u64` INSIDE
    /// a `Slot` in this thread's frame arena, so index = (slot_ptr - base)/slot.
    /// Classify a raw frame-arena slot pointer against THIS thread's frames:
    /// returns Some(kind) where kind ∈ {"local","live-stack","dead-stack"} if the
    /// slot falls in one of this thread's frame windows, else None (not this
    /// thread's arena). "dead-stack" = in [stack_top, stack_end) — reserved but
    /// above the live operand top; if a from-space survivor lands there, it's the
    /// register-pinned-stack_top-staleness hypothesis (a slot the map deems dead
    /// that the interpreter still reads on resume). Used by the copygc free proof
    /// to attribute reclamation blockers. Diagnostic only.
    pub fn classify_slot_region(&self, slot_ptr: *mut ju4) -> Option<(String, &'static str)> {
        let base = self.arena.buf().as_ptr() as usize;
        let addr = slot_ptr as usize;
        if addr < base { return None; }
        let idx = (addr - base) / std::mem::size_of::<types::Slot>();
        for f in self.frames.iter() {
            if idx >= f.local_start && idx < f.local_start + f.local_len {
                return Some((format!("{}.{}{}:{} local[{}]", f.get_classname(), f.get_method_name(),
                    f.get_method_type(), f.get_pc(), idx - f.local_start), "local"));
            }
            if idx >= f.stack_start && idx < f.stack_end {
                let region = if idx < f.stack_top { "live-stack" } else { "dead-stack" };
                return Some((format!("{}.{}{}:{} stack[{}] top={} end={} (live_depth={})",
                    f.get_classname(), f.get_method_name(), f.get_method_type(), f.get_pc(),
                    idx - f.stack_start, f.stack_top - f.stack_start,
                    f.stack_end - f.stack_start, f.stack_top - f.stack_start), region));
            }
        }
        None
    }

    /// True if `slot_ptr` lies within ANY of this thread's frames' PRECISELY
    /// SCANNED regions — a local `[local_start, local_start+local_len)` or a LIVE
    /// operand slot `[stack_start, stack_top)`. Such a slot is already governed by
    /// that frame's precise oop map (evacuated if the map marks it live, left if
    /// dead) — so the copygc free proof must NOT treat it as an independent
    /// blocker. Crucially this covers the OVERLAP case: a caller's consumed-arg
    /// dead-stack slot is physically the callee's LOCAL region, so it IS
    /// precise-covered by the callee frame even though it's dead-stack in the
    /// caller. Only slots in NO frame's precise region are genuine free concerns.
    pub fn slot_is_precise_covered(&self, slot_ptr: *mut ju4) -> bool {
        let base = self.arena.buf().as_ptr() as usize;
        let addr = slot_ptr as usize;
        if addr < base { return false; }
        let idx = (addr - base) / std::mem::size_of::<types::Slot>();
        for f in self.frames.iter() {
            if idx >= f.local_start && idx < f.local_start + f.local_len { return true; }
            if idx >= f.stack_start && idx < f.stack_top { return true; }
        }
        false
    }

    pub fn describe_missed_root_slots(&mut self, missed: &[(*mut ju4, ju4, ju4)]) -> String {
        let base = self.arena.buf_mut().as_ptr() as usize;
        let slot_sz = std::mem::size_of::<types::Slot>();
        let mut out = Vec::new();
        for &(slot_ptr, old_addr, fwd) in missed {
            // The klass now lives in the FORWARDED to-space copy, not the old
            // header (whose klass word was overwritten with `fwd`).
            let name = unsafe { (*(fwd as *const types::Oop)).klass }.get()
                .map(|c| c.get_name().to_string()).unwrap_or_else(|| "?".to_string());
            let addr = slot_ptr as usize;
            if addr < base {
                out.push(format!("  - slot {:p} still holds old from-space addr {:#x} \
                    (forwarded→{:#x} {}) but is NOT in this thread's frame arena \
                    (another thread's frames or a native scratch root)",
                    slot_ptr, old_addr, fwd, name));
                continue;
            }
            let idx = (addr - base) / slot_sz;
            // Find the owning frame + whether the slot is a local or an operand.
            let mut located = None;
            for (fi, f) in self.frames.iter().enumerate() {
                if idx >= f.local_start && idx < f.local_start + f.local_len {
                    located = Some((fi, f, format!("local[{}]", idx - f.local_start)));
                    break;
                }
                if idx >= f.stack_start && idx < f.stack_end {
                    located = Some((fi, f, format!("stack[{}]", idx - f.stack_start)));
                    break;
                }
            }
            match located {
                Some((fi, f, kind)) => out.push(format!(
                    "  - frame #{} {}.{}{} bci={} {} still holds old from-space addr \
                     {:#x} (object is LIVE, forwarded→{:#x} {}) — the GenerateOopMap \
                     for this method did NOT mark this slot a reference at this bci \
                     (missed root → stale header's klass word = to-space data addr → \
                     wild-ref SEGV)",
                    fi, f.get_classname(), f.get_method_name(), f.get_method_type(),
                    f.get_pc(), kind, old_addr, fwd, name)),
                None => out.push(format!(
                    "  - slot {:p} (idx {}) holds old from-space addr {:#x} \
                     (forwarded→{:#x} {}) but is outside every live frame's window \
                     (stale slot below a popped frame?)",
                    slot_ptr, idx, old_addr, fwd, name)),
            }
        }
        out.join("\n")
    }

    /// Diagnostic: this thread's Java `Thread.name` (best-effort), for the GC
    /// stall detector to name the thread it is wedged on.
    pub fn debug_thread_name(&self) -> String {
        let tid = self.thread_obj.as_ref();
        if tid == 0 { return "<no-obj>".to_string(); }
        (|| -> Option<String> {
            let obj = vm!(self, heap).get_obj_view(tid).ok()?;
            let name_ref = obj.get_field("name").ok()?.as_ref();
            if name_ref == 0 { return None; }
            vm!(self, heap).get_string(name_ref).ok()
        })().unwrap_or_else(|| "<unnamed>".to_string())
    }

    // invoke_target_ptr / invoke_target_cached were removed: they were the
    // collapsed-arg vmtarget/vtable fast-path bodies in link_to_core, which is
    // now the cold collapsed path that resolves the target by name via
    // call_and_resolve_method. The hot linkTo dispatch runs on RAW args through
    // invoke_basic_target_ptr (try_link_to_static_raw / try_link_to_virtual_raw).

    /// InstanceKlass::initialize and allocate_instance. Initialization can run Java code,
    /// so the caller has no references but in roots.
    pub(crate) fn new_instance(&mut self, class_name: &str) -> Result<crate::utils::ju4> {
        self.init_class(class_name)?;
        vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), class_name)
    }

    /// `init_class` for a native that has references: they are where the objects are
    /// afterwards.
    pub(crate) fn init_class_with<const N: usize>(&mut self, class_name: &str, refs: [crate::utils::ju4; N]) -> Result<[crate::utils::ju4; N]> {
        let roots = refs.map(|r| self.gc_root(r));
        self.init_class(class_name)?;
        Ok(std::array::from_fn(|i| roots[i].get()))
    }

    /// InstanceKlass::throw_error_if_in_error_state.
    fn throw_error_if_in_error_state(&mut self, class_name: &str) -> Result<()> {
        if !vm!(self, erroneous_classes).contains(class_name) { return Ok(()); }
        let message = format!("Could not initialize class {}", class_name.replace('/', "."));
        let error = self.alloc_exception_msg("java/lang/NoClassDefFoundError", &message);
        if let Some(cause) = vm!(self, heap).initialization_error(class_name) {
            vm!(self, heap).get_obj_view(error.0)?.put_field("cause", types::Slot::obj_ref(cause))?;
        }
        Err(eyre!(error))
    }

    /// InstanceKlass::add_initialization_error and Throwable::create_initialization_error:
    /// what the later attempts to initialize the class give as the cause. It has the message
    /// and stack trace of `thrown`, and doesn't keep that alive.
    fn add_initialization_error(&mut self, class_name: &str, thrown: &GcRoot) {
        const ERROR: &str = "java/lang/ExceptionInInitializerError";
        if class_name == ERROR { return; }
        let heap = vm!(self, heap);
        let Ok(object) = heap.get_obj_view(thrown.get()) else { return };
        let kind = object.get_classname().replace('/', ".");
        let message = object.get_field("detailMessage").map_or(0, |m| m.as_ref());
        let message = if message == 0 { String::new() } else { format!(": {}", heap.get_string(message).unwrap_or_default()) };
        let thread = self.debug_thread_name();
        let error = self.alloc_exception_msg(ERROR, &format!("Exception {kind}{message} [in thread \"{thread}\"]")).0;
        let error = self.gc_root(error);
        let trace = self.call_and_resolve_method("java/lang/Throwable", "getStackTrace", "()[Ljava/lang/StackTraceElement;",
            &[types::Slot::obj_ref(thrown.get())]);
        let heap = vm!(self, heap);
        let Ok(object) = heap.get_obj_view(error.get()) else { return };
        let _ = object.put_field("cause", types::Slot::NULL);
        match trace {
            Ok(trace) if self.pending_exception.is_none() => {
                let _ = object.put_field("stackTrace", trace);
                let _ = object.put_field("backtrace", types::Slot::NULL);
            }
            _ => self.pending_exception = None,
        }
        heap.set_initialization_error(class_name, error.get());
    }

    /// InstanceKlass::initialize. It can run Java code or wait for another thread that does,
    /// so the caller has no references but in roots.
    pub(crate) fn init_class(&mut self, class_name: &str) -> Result<()> {
        self.may_collect();
        // init parent first
        let class = vm!(self, class_loader).get(class_name)?;

        // Three-state class init (matches JLS §5.5 / HotSpot InstanceKlass::initialize):
        //   - not-init : is_init=false, is_fully_init=false
        //   - in-progress : is_init=true,  is_fully_init=false  (initializer-thread-only access)
        //   - done : is_init=true,  is_fully_init=true (visible to all)
        //
        // The early-return check gates on is_fully_initialized — not is_init —
        // because is_init flips to true at the START of <clinit> (try_claim_init);
        // a thread observing is_init=true on an in-progress class would otherwise
        // see static fields (e.g. *_OFFSET constants computed in <clinit>) still
        // at their default zero values, causing Unsafe.* calls with offset=0.
        // This was the root cause of the concurrent_lambda_creation flake.
        if class.is_fully_initialized() {
            // If class is erroneous, throw NoClassDefFoundError on subsequent access
            return self.throw_error_if_in_error_state(class_name);
        }
        // Recursive entry from the initializer thread itself (JLS §5.5: a thread's
        // <clinit> may legitimately reference its own static methods/fields). Allow
        // it to proceed without waiting — HotSpot uses thread state for this.
        if class.is_init_owner() {
            return Ok(());
        }
        if class.has_parent() {
            let parent_name = class.get_parent_name().to_owned();

            self.init_class(&parent_name)?;
        }

        // CAS: only one thread initializes a class (like HotSpot InstanceKlass::initialize)
        if !vm!(self, class_loader).get(class_name)?.try_claim_init() {
            // Another thread is initializing — spin-wait until it finishes.
            // This loop must remain a safepoint poll. Without it, a collector
            // can wait forever for this thread's HeapAccess while this thread
            // waits for the class initializer, which may itself be waiting for
            // that collection to finish.
            while !vm!(self, class_loader).get(class_name)?.is_fully_initialized() {
                if vm_direct!(self, world).is_gc_pending() {
                    self.safepoint_park();
                }
                std::thread::yield_now();
            }
            return self.throw_error_if_in_error_state(class_name);
        }

        debug!("[-] Init class {}", class_name);

        vm!(self, class_loader).build_vtable(class_name)?;
        // Build the subtype-check display + secondary supers (HotSpot
        // initialize_supers). Cheap, idempotent; enables the lock-free
        // two-tier is_subtype check.
        vm!(self, class_loader).build_supers(class_name)?;

        // Build field layout eagerly during init (like HotSpot ClassFileParser::layout_fields).
        // Must be done before any thread can access this class's fields.
        vm!(self, class_loader).field_layout(class_name)?;
        #[cfg(jit)]
        self.add_to_hierarchy(class_name)?;

        // Create class object before resolve clinit because it might be used in clinit
        vm!(self, heap)
            .alloc_class_obj( vm_mut!(self, class_loader), class_name)?;

        // Mirror HotSpot ClassLoader::postDefineClass (ClassLoader.java:933): once a
        // class is defined, its package is registered in the DEFINING loader's
        // `packages` map via getNamedPackage(pkgName, module). Our VM loads app
        // classes through the native Rust loader, bypassing Java's defineClass1/2 →
        // postDefineClass, so the app loader's `packages` map would stay empty and
        // ClassLoader.getPackage/getDefinedPackage return null for user packages
        // (boot packages still resolve via BootLoader.getDefinedPackage). Register
        // the package now, 1:1 with postDefineClass. Best-effort: a failure here
        // must not derail class init (matches postDefineClass being side-effect-only).
        self.register_class_package(class_name);

        let has_clinit = vm!(self, class_loader)
            .get(class_name)?
            .has_function("<clinit>", "()V");

        if has_clinit {
            let clinit_result = self.call_and_resolve_method(class_name, "<clinit>", "()V", &[]);
            // call_and_resolve_method returns Ok with pending_exception set when
            // <clinit> threw and no Java frame caught it (the normal "<clinit>
            // propagates" case in our exception model). Convert that to Err so
            // the steps-9-11 logic below sees the failure.
            let clinit_result = if self.pending_exception.is_some() {
                let exc_ref = self.pending_exception.take().unwrap();
                Err(eyre!(errors::PendingException(exc_ref)))
            } else {
                clinit_result.map(|_| ())
            };
            // JVMS §5.5 / HotSpot InstanceKlass::initialize_impl steps 9-11:
            //   - On success: mark fully_initialized.
            //   - On any failure: record the cause, mark initialization_error,
            //     then rethrow as Error (if the throwable is-a Error) or wrap
            //     in ExceptionInInitializerError (otherwise).
            //
            // We previously had a "JVM limitation — swallow and continue" branch.
            // That diverged from HotSpot: a partially-initialized class with
            // null statics is not a state the spec allows. Real consequences
            // observed: Minecraft's Blocks.<clinit> chain hit a synthetic
            // enum-switch helper whose <clinit> failed silently, and the
            // dependent ArrayVoxelShape.getCoords NPE'd at the next access.
            // HotSpot would have surfaced the original failure at
            // <clinit> time so the broken class is identified directly.
            if let Err(mut err) = clinit_result {
                if let Some(thrown) = err.downcast_ref::<errors::PendingException>().map(|pe| pe.0) {
                    let thrown = self.gc_root(thrown);
                    self.add_initialization_error(class_name, &thrown);
                    err = eyre!(errors::PendingException(thrown.get()));
                }
                // Capture diagnostic details for the log. We log:
                //   1. The exception class + detailMessage.
                //   2. The exception's OWN backtrace (captured at the throw
                //      site by populate_backtrace). This is the deep stack
                //      showing where the failure actually fired — far more
                //      useful than self.frames which has already unwound by
                //      the time we catch the exception.
                //   3. Fallback: 8 frames of self.frames (kept for the
                //      InternalError case where no backtrace was attached).
                let exception_detail = if let Some(pe) = err.downcast_ref::<errors::PendingException>() {
                    if let Ok(obj) = vm!(self, heap).get_obj_view(pe.0) {
                        let cn = obj.get_classname().to_string();
                        let msg = {
                            let mr = obj.get_field("detailMessage").map(|s| s.as_ref()).unwrap_or(0);
                            if mr != 0 { vm!(self, heap).get_string(mr).unwrap_or_default() } else { String::new() }
                        };
                        format!("{}: {}", cn, msg)
                    } else {
                        format!("PendingException(ref={})", pe.0)
                    }
                } else {
                    format!("{}", err)[..160.min(format!("{}", err).len())].to_string()
                };
                // The throwable's captured backtrace.
                let throwable_trace = err.downcast_ref::<errors::PendingException>()
                    .and_then(|pe| vm!(self, heap).get_obj_view(pe.0).ok()?.get_field("backtrace").ok())
                    .and_then(|bt| self.backtrace_frames(bt.as_ref()).ok())
                    .unwrap_or_default()
                    .into_iter().take(12)
                    .map(|(m, bci)| {
                        // SAFETY: MethodInfos and ClassFiles are Box-pinned.
                        let m = unsafe { &*m };
                        format!("  at {}.{} bci={}", unsafe { &*m.holder() }.get_name(), m.get_name(), bci)
                    })
                    .collect::<Vec<_>>().join("\n");
                // Fallback frame snapshot for the InternalError path (no backtrace attached).
                let frame_info = self
                    .vframes().take(8)
                    .map(|f| format!("  at {f}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                let trace_to_log = if !throwable_trace.is_empty() { throwable_trace } else { frame_info };
                log::info!("{} clinit failed: {}\n{}", class_name, exception_detail, trace_to_log);

                // Mark the class erroneous (HotSpot's initialization_error state).
                // Subsequent attempts to initialize will throw NoClassDefFoundError
                // per the early-return at the top of init_class.
                //
                // We must also call mark_fully_initialized so the early-return
                // gate (which checks is_fully_initialized) fires; otherwise the
                // second access would either spin forever in the try_claim_init
                // wait loop (is_init is still true from the first attempt's CAS)
                // or run <clinit> a second time. HotSpot models this as a single
                // terminal state `initialization_error`; we fold it into our
                // existing boolean-pair by using "fully_initialized + erroneous".
                vm!(self, erroneous_classes).insert(class_name.to_string());
                vm!(self, class_loader).get(class_name)?.mark_fully_initialized();

                // Decide: rethrow as-is (Error subclass) or wrap in ExceptionInInitializerError.
                //
                // Three categories:
                //   1. Java-level PendingException whose throwable is-a java/lang/Error
                //      → rethrow as-is.
                //   2. Java-level PendingException whose throwable is NOT an Error
                //      → wrap in ExceptionInInitializerError(throwable).
                //   3. JVM-internal Rust InternalError (missing native, type mismatch,
                //      etc.) → these are equivalent to HotSpot's VirtualMachineError /
                //      LinkageError; they're already Error subclasses semantically.
                //      Rethrow as our InternalError surface so the operator sees the
                //      missing-native message intact.
                if let Some(pe) = err.downcast_ref::<errors::PendingException>() {
                    let pe_ref = pe.0;
                    let thrown_class = vm!(self, heap).get_obj_view(pe_ref)
                        .map(|o| o.get_classname().to_string())
                        .unwrap_or_default();
                    let is_error = !thrown_class.is_empty()
                        && types::is_subtype(vm_mut!(self, class_loader),
                                             "java/lang/Error", &thrown_class)
                            .unwrap_or(false);
                    if is_error {
                        // Step 11a: rethrow the Error as-is.
                        return Err(eyre!(errors::PendingException(pe_ref)));
                    } else {
                        // Step 11b: wrap in ExceptionInInitializerError(cause).
                        // Allocate the wrapper, store the original throwable as its
                        // cause field. Matches HotSpot:
                        //   THROW_ARG(java_lang_ExceptionInInitializerError(),
                        //             throwable_void_signature(), &args);
                        let cause = self.gc_root(pe_ref);
                        self.init_exception_class("java/lang/ExceptionInInitializerError");
                        let pe_ref = cause.get();
                        let eiie_ref = vm!(self, heap)
                            .alloc_obj(vm_mut!(self, class_loader),
                                       "java/lang/ExceptionInInitializerError")
                            .ok();
                        if let Some(eiie) = eiie_ref {
                            // Set cause field directly (Throwable.cause).
                            // HotSpot calls the (Throwable)V constructor; we set
                            // the field directly for simplicity since we don't
                            // run constructors on the no-ctor exception path.
                            let _ = vm!(self, heap).get_obj_view(eiie)
                                .and_then(|o| o.put_field("cause", types::Slot::obj_ref(pe_ref)));
                            // Capture a backtrace at this point (the EIIE didn't
                            // go through alloc_exception so populate_backtrace
                            // hasn't run yet).
                            self.populate_backtrace(eiie);
                            return Err(eyre!(errors::PendingException(eiie)));
                        }
                        // Allocation failed — fall through to surface the
                        // original error so we don't lose it.
                        return Err(eyre!(errors::PendingException(pe_ref)));
                    }
                } else {
                    // Internal Rust error (missing native, type mismatch, etc.).
                    // Don't wrap in ExceptionInInitializerError — surface the
                    // root cause so the operator can see what we don't implement.
                    // The class is already marked erroneous so subsequent access
                    // will throw NoClassDefFoundError.
                    return Err(err);
                }
            }
        }

        // If LogManager.factory is null after clinit, set fallback to SimpleLoggerContextFactory

        // Inject JVM-internal static fields that HotSpot sets during class preparation.
        if class_name == "java/lang/invoke/DirectMethodHandle" {
            let class = vm!(self, class_loader).get_mut(class_name)?;
            class.put_static_field("AF_GETFIELD", types::Slot::int(0))?;
            class.put_static_field("AF_PUTFIELD", types::Slot::int(1))?;
            class.put_static_field("AF_GETSTATIC", types::Slot::int(2))?;
            class.put_static_field("AF_PUTSTATIC", types::Slot::int(3))?;
            class.put_static_field("AF_GETSTATIC_INIT", types::Slot::int(4))?;
            class.put_static_field("AF_PUTSTATIC_INIT", types::Slot::int(5))?;
        }

        debug!("[-] Init class {} Done", class_name);

        // Mark fully initialized — waiting threads can now proceed
        vm!(self, class_loader).get(class_name)?.mark_fully_initialized();

        Ok(())
    }

    /// Mirror HotSpot ClassLoader::postDefineClass → getNamedPackage: register a
    /// just-defined user class's package into its DEFINING loader's `packages` map
    /// by invoking `ClassLoader.definePackage(String, Module)`. This is what makes
    /// `ClassLoader.getPackage`/`getDefinedPackage` return non-null for user
    /// packages. Only applies to user classes with a real app loader + named
    /// module; array/primitive/boot classes are handled elsewhere (BootLoader).
    /// Best-effort — any failure is swallowed so class init is never derailed.
    fn register_class_package(&mut self, class_name: &str) {
        // Skip synthetic/array/primitive and default (unnamed) packages.
        if class_name.starts_with('[') || types::is_primitive(class_name) {
            return;
        }
        let slash = match class_name.rfind('/') {
            Some(p) => p,
            None => return, // default package — nothing to register
        };
        // ClassLoader.definePackage isn't called for a hidden class.
        if vm!(self, class_loader).find_loaded_class(class_name).is_none_or(|c| c.is_hidden_class) { return; }
        // Only user classes get an app loader; JDK/boot classes resolve via BootLoader.
        let is_user_class = vm!(self, class_loader)
            .modulemanager
            .get_module_by_class(class_name)
            .map(|m| crate::runtime::modulemanager::is_classpath_module(m.get_name()))
            .unwrap_or(false);
        if !is_user_class {
            return;
        }
        // The app ClassLoader instance (ClassLoader.scl static).
        let app_cl = vm!(self, class_loader)
            .get("java/lang/ClassLoader")
            .ok()
            .and_then(|c| c.get_static_field("scl").ok().copied());
        let app_cl = match app_cl {
            Some(cl) if cl.as_ref() != 0 => cl,
            _ => return,
        };
        // The class's Module oop (definePackage(String, Module)).
        let module_ref = match vm!(self, class_loader).modulemanager.get_module_by_class(class_name) {
            Ok(m) => m.get_obj_ref(),
            Err(_) => return,
        };
        if module_ref == 0 {
            return;
        }
        // Package name in dotted form (java/lang/ClassLoader → java.lang.ClassLoader → gnu.testlet...).
        let pkg_internal = &class_name[..slash];
        let pkg_dotted = pkg_internal.replace('/', ".");
        let pkg_ref = match vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &pkg_dotted) {
            Ok(r) => r,
            Err(_) => return,
        };
        // Invoke ClassLoader.definePackage(String, Module) on the app loader. This
        // does getNamedPackage internally (packages.compute), the exact registration
        // postDefineClass performs. Ignore the result/exception (best-effort).
        let _ = self.call_and_resolve_method(
            "java/lang/ClassLoader",
            "definePackage",
            "(Ljava/lang/String;Ljava/lang/Module;)Ljava/lang/Package;",
            &[app_cl, types::Slot::obj_ref(pkg_ref), types::Slot::obj_ref(module_ref)],
        );
        // definePackage may leave a pending exception on failure; clear it so we
        // don't leak a spurious error into the class-init path (postDefineClass is
        // side-effect-only from init's perspective).
        self.pending_exception = None;
    }

    /// Validates that arena.cursor() == top_frame.stack_end (or 0 with no
    /// frames). Compiled out unless `--features migration-asserts`. Wrapper
    /// around the macro so call sites in other files (hot_dispatch, mod) can
    /// reach it.
    #[inline(always)]
    #[allow(dead_code)]
    pub(crate) fn assert_arena_invariant(&self, _label: &'static str) {
        #[cfg(feature = "migration-asserts")]
        {
            assert_arena_invariant!(self, _label);
        }
    }

    pub(crate) fn pop_frame(&mut self) {
        if let Some(frame) = self.frames.pop() {
            // Release the implicit ACC_SYNCHRONIZED monitor (if any). Symmetric to
            // `acquire_method_monitor_if_synchronized`. Runs on every exit path
            // (return / abrupt completion via exception unwinding).
            if frame.sync_obj_ref != 0 {
                // Cleanup path (normal return or exception unwind). The frame owns
                // its ACC_SYNCHRONIZED monitor; ignore the owner-check result here.
                let _ = self.monitor_exit(frame.sync_obj_ref);
            }
            // Restore arena cursor to the caller's stack_end. Overlap push
            // sites (pop_args_and_push_frame*, push_frame_direct_arc) leave
            // callee.local_start inside the caller's stack window, so we can't
            // simply rewind to popped.local_start; we need stack_end so the
            // remaining non-overlap push sites (push_frame_expanding,
            // push_frame_from_class, pop_args_and_push_frame_with_receiver),
            // which alloc monotonically from arena.ptr, see the cursor at the
            // top of the caller's allocation.
            let restore_to = self.frames.last().map(|c| c.stack_end).unwrap_or(0);
            self.arena.dealloc_to(restore_to);
            assert_arena_invariant!(self, "pop_frame exit");
        }
    }

    /// FAST PATH — caller already knows whether the method is synchronized
    /// (from CachedMethodCode.is_synchronized + .is_static). The 99% case
    /// is `is_sync == false`, which collapses to a single bool branch.
    ///
    /// HotSpot equivalent: read ACC_SYNCHRONIZED bit from
    /// Method::_access_flags via masked load. We carry the same bit on
    /// CachedMethodCode (cached at resolution time — see
    /// src/class_loader/class_file.rs::CachedMethodCode).
    #[inline(always)]
    pub(crate) fn acquire_method_monitor_fast(
        &mut self,
        is_sync: bool,
        is_static: bool,
        class_name: &str,
    ) {
        if is_sync { self.acquire_method_monitor_sync(is_static, class_name); }
    }

    /// The interpreter's lock_method: lock the receiver, or the mirror of the
    /// method's class, for the frame just pushed. The frame names the object
    /// before it is locked, as HotSpot's BasicObjectLock does, so that a
    /// collection while the thread blocks updates it.
    #[inline(never)]
    pub(crate) fn acquire_method_monitor_sync(&mut self, is_static: bool, class_name: &str) {
        let top = self.frames.last().unwrap();
        let mon_ref = if is_static {
            // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
            match unsafe { top.class_ptr.as_ref() }.map_or(0, |k| k.java_mirror()) {
                0 => {
                    // Mirror not created yet (classes are mirrored on first use here).
                    let mirror = vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), class_name);
                    mirror.unwrap_or_else(|e| internal_error!("no mirror to lock for {}: {}", class_name, e))
                }
                mirror => mirror,
            }
        } else {
            self.arena.buf()[top.local_start].as_ref()
        };
        self.frames.last_mut().unwrap().sync_obj_ref = mon_ref;
        if let Some(monitor) = self.monitor_try_enter(mon_ref) {
            self.monitor_enter_blocked(&monitor);
        }
    }

    /// Push a frame, expanding logical args (1 per param) into stack-slot layout inline.
    pub(crate) fn push_frame_expanding(
        &mut self,
        class_name: &str,
        method_name: &str,
        method_type: &str,
        args: &[types::Slot],
    ) -> Result<()> {
        if self.frames.len() > MAX_FRAME_DEPTH {
            return Err(eyre!("StackOverflowError: frame depth {} in {}.{}", self.frames.len(), class_name, method_name));
        }
        // Use the holder-returning resolver: it also hands back the resolved
        // Method* (mptr) and the holder ClassFile ptr, so the pushed frame carries
        // its Method* (1:1 HotSpot — a precise GenerateOopMap, no method-less
        // frame) AND skips the separate get(&method_class) lookup. Same internal
        // resolve_method_ptr as get_method_code_fast — no extra hierarchy walk.
        let (method_class, max_locals, max_stack, code_arc, is_sync, is_static, class_ptr, mptr) =
            vm!(self, class_loader)
                .get_method_code_and_holder(class_name, method_name, method_type)?;
        self.push_frame_expanding_inner(
            method_class, method_name, method_type, args,
            max_locals, max_stack, code_arc, is_sync, is_static, class_ptr, mptr)
    }

    /// Frame-push body taking pre-resolved method code, so callers that have
    /// already located the method (e.g. call_and_resolve_method via
    /// get_method_by_name) don't trigger a SECOND _find_method linear scan
    /// inside get_method_code_fast. `method_class` is the declaring class the
    /// method was actually resolved in (may differ from the receiver's class
    /// for inherited methods).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_frame_expanding_inner(
        &mut self,
        method_class: std::sync::Arc<str>,
        method_name: &str,
        method_type: &str,
        args: &[types::Slot],
        max_locals: u16,
        max_stack: u16,
        code_arc: std::sync::Arc<Vec<ju1>>,
        is_sync: bool,
        is_static: bool,
        // Declaring ClassFile pointer for Frame.class_ptr. Callers that already
        // resolved the holder (invoke_target_ptr, call_and_resolve_method,
        // invoke_target_cached) pass it to skip the get(&method_class) DashMap
        // lookup; pass null to fall back to a name lookup.
        class_ptr_hint: *const class_file::ClassFile,
        // Resolved Method* (may be null for callers that don't have it). When
        // non-null the frame carries it (precise GenerateOopMap — 1:1 HotSpot).
        method_ptr: *const crate::class_loader::methods::MethodInfo,
    ) -> Result<()> {
        assert_arena_invariant!(self, "push_frame_expanding entry");

        let (param_count, stack_slots) = crate::utils::descriptor_param_layout(method_type);
        let offset = if args.len() > param_count { args.len() - param_count } else { 0 };
        let expanded_len = offset + stack_slots;

        let local_capacity = (max_locals as usize).max(expanded_len); // JVMS: max_locals includes the parameters
        let stack_capacity = (max_stack as usize).max(16);
        let total = local_capacity + stack_capacity;
        let local_start = self.arena.alloc(total)?;
        let stack_start = local_start + local_capacity;

        let buf = self.arena.buf_mut();
        buf[local_start..stack_start].fill(types::Slot::NONE);

        // Note: previously had a localsMap path here that read Name.type as int,
        // but Name.type is a BasicType enum object (heap ref), so the J/D check
        // always failed and produced wrong offsets. Standard cat2 expansion below
        // handles LambdaForm hidden classes correctly.
        {
            let buf = self.arena.buf_mut();
            let mut w = local_start;
            for &s in &args[..offset] {
                buf[w] = s;
                w += 1;
            }
            let mut arg_idx = offset;
            crate::utils::for_each_param_cat2(method_type, |is_cat2| {
                if arg_idx >= args.len() { return; }
                buf[w] = args[arg_idx];
                w += 1;
                if is_cat2 {
                    buf[w] = args[arg_idx];
                    w += 1;
                }
                arg_idx += 1;
            });
        }

        // Use the caller-supplied holder pointer when present (the hot paths);
        // only fall back to the name lookup when it's null.
        let class_ptr: *const class_file::ClassFile = if !class_ptr_hint.is_null() {
            class_ptr_hint
        } else {
            vm!(self, class_loader)
                .get(&method_class)
                .map(|c| c as *const _)
                .unwrap_or(std::ptr::null())
        };
        let stack_end = local_start + total;
        // Only a static-synchronized method needs the declaring-class name
        // (for the class-mirror monitor). Clone the Arc just for that case;
        // it's a refcount bump and rare.
        let monitor_class: Option<std::sync::Arc<str>> =
            if is_sync && is_static { Some(method_class.clone()) } else { None };
        // MH_INTERP_PERF_PLAN Lever 1: no per-call intern. All callers pass
        // VM-stable name/type &str (method.get_name()/get_descriptor() borrow
        // the Box-pinned MethodInfo; the CP descriptor lives in the pinned
        // ClassFile) and method_class is a stable interned/holder Arc — so we
        // derive *const str straight from them, skipping the DashMap+SipHash
        // intern this push did on every dispatch. code_arc bytes are owned by
        // the method's Code attribute (stable for the frame's life).
        let frame = if !method_ptr.is_null() {
            frame::Frame::new_with_method(
                method_ptr, code_arc.as_ptr(), code_arc.len(),
                local_start, local_capacity, stack_start, stack_end, class_ptr,
            )
        } else {
            frame::Frame::new_synthetic_stable_ptr(
                std::sync::Arc::as_ptr(&method_class),
                method_name as *const str,
                method_type as *const str,
                code_arc.as_ptr(),
                code_arc.len(),
                local_start,
                local_capacity,
                stack_start,
                stack_end,
                class_ptr,
            )
        };
        self.frames.push(frame);
        // Use the flags we already fetched from get_method_code_fast above —
        // calling acquire_method_monitor_if_synchronized here would do a THIRD
        // redundant _find_method (get_method_sync_flags) on the hot path.
        self.acquire_method_monitor_fast(
            is_sync, is_static, monitor_class.as_deref().unwrap_or(""));
        assert_arena_invariant!(self, "push_frame_expanding exit");
        Ok(())
    }

    pub(crate) fn push_frame_from_class(
        &mut self,
        class_name: &str,
        method_name: &str,
        method_type: &str,
        args: &[types::Slot],
    ) -> Result<()> {
        assert_arena_invariant!(self, "push_frame_from_class entry");
        if self.frames.len() > MAX_FRAME_DEPTH {
            return Err(eyre!("StackOverflowError: frame depth {} in {}.{}", self.frames.len(), class_name, method_name));
        }
        // The caller's `args` are heap refs living only in a Rust slice (e.g. a
        // MethodHandle-dispatch `invoke_args` Vec). `get_method_code_and_holder`
        // below can load+initialize a class — running <clinit> Java bytecode with
        // GC safepoints — BEFORE the args are copied into the new frame's locals.
        // A GC in that window would sweep any arg (and its closure) not otherwise
        // rooted. Pin them as scratch GC roots until the copy completes. No-op
        // without `gc`.
        let _scratch_mark = self.scratch_mark();
        for s in args {
            let r = s.as_ref();
            if r != 0 { self.scratch_push(r); }
        }
        // Resolve code + declaring-class pointer in one pass — the holder we
        // walk to IS the class_ptr the Frame needs, so we skip the separate
        // get(&method_class) DashMap lookup the old path did.
        let resolved = vm!(self, class_loader)
                .get_method_code_and_holder(class_name, method_name, method_type);
        let (method_class, max_locals, max_stack, code_arc, is_sync, is_static, class_ptr, method_ptr) = match resolved {
            Ok(v) => v,
            Err(e) => { self.scratch_restore(_scratch_mark); return Err(e); }
        };

        let nargs = args;

        let local_capacity = (max_locals as usize).max(nargs.len()); // JVMS: max_locals includes the parameters
        let stack_capacity = (max_stack as usize).max(16);
        let total = local_capacity + stack_capacity;

        // Allocate from arena
        let local_start = match self.arena.alloc(total) {
            Ok(start) => start,
            Err(e) => { self.scratch_restore(_scratch_mark); return Err(e); }
        };
        let stack_start = local_start + local_capacity;

        // Note: previously had a localsMap path that read Name.type as int, but
        // Name.type is a BasicType enum object (heap ref). The J/D check always
        // failed, producing wrong offsets and corrupting cat2 args. Removed.
        let buf = self.arena.buf_mut();
        {
            buf[local_start..local_start + nargs.len()].copy_from_slice(nargs);
            // Zero-fill remaining locals
            buf[local_start + nargs.len()..stack_start].fill(types::Slot::NONE);
        }
        // Args are now in the new frame's locals (rooted via the frame). Drop the
        // scratch pins taken on entry.
        self.scratch_restore(_scratch_mark);

        debug!(
            "[-] Push frame from class {} for {} {} ({:?})",
            class_name, method_name, method_type, nargs
        );

        let stack_end = local_start + total;
        // Carry the resolved Method* so the frame has a precise GenerateOopMap
        // (1:1 HotSpot — no method-less frames). Falls back to the interning path
        // only if resolution somehow yielded a null method ptr.
        let frame = if !method_ptr.is_null() {
            frame::Frame::new_with_method(
                method_ptr, code_arc.as_ptr(), code_arc.len(),
                local_start, local_capacity, stack_start, stack_end, class_ptr,
            )
        } else {
            let method_name_arc = vm!(self, class_loader).intern(method_name);
            let method_type_arc = vm!(self, class_loader).intern(method_type);
            frame::Frame::new(
                method_class, method_name_arc, method_type_arc, code_arc,
                local_start, local_capacity, stack_start, stack_end, class_ptr,
            )
        };

        self.frames.push(frame);
        // Use the sync/static flags we already resolved above (the fast path),
        // instead of acquire_method_monitor_if_synchronized which would run a
        // SECOND _find_method + get() just to re-read ACC_SYNCHRONIZED.
        self.acquire_method_monitor_fast(is_sync, is_static, class_name);

        assert_arena_invariant!(self, "push_frame_from_class exit");
        Ok(())
    }

    pub(crate) fn pop_args_and_push_frame(
        &mut self,
        class_name: &str,
        method_name: &str,
        method_type: &str,
        arg_count: usize,
        has_receiver: bool,
    ) -> Result<()> {
        assert_arena_invariant!(self, "pop_args_and_push_frame entry");
        if self.frames.len() > MAX_FRAME_DEPTH {
            return Err(eyre!("StackOverflowError: frame depth {} in {}.{}", self.frames.len(), class_name, method_name));
        }
        let (method_class, max_locals, max_stack, code_arc, is_sync, is_static, class_ptr, method_ptr) =
            vm!(self, class_loader)
                .get_method_code_and_holder(class_name, method_name, method_type)?;

        let total_pops = arg_count + (has_receiver as usize);

        let frame = self.frames.last_mut().unwrap();
        if frame.stack_top < frame.stack_start + total_pops {
            internal_error!("pop_args_and_push_frame: stack underflow");
        }
        let pop_start = frame.stack_top - total_pops;

        if has_receiver && self.arena.buf()[pop_start].is_null() {
            return Err(eyre!(self.alloc_exception("java/lang/NullPointerException")));
        }

        frame.stack_top = pop_start;

        let local_capacity = (max_locals as usize).max(total_pops); // JVMS: max_locals includes the parameters
        let stack_capacity = (max_stack as usize).max(16);
        let total = local_capacity + stack_capacity;

        // HotSpot-style overlap: caller's last `total_pops` operand-stack slots
        // ARE the callee's first `total_pops` locals — no copy. Invariant from
        // Step 0/0b: arena.ptr == caller.stack_end at this point. We rewind to
        // pop_start (inside caller's stack window), then alloc up to pop_start +
        // total. Args at pop_start..pop_start+total_pops stay in place because
        // dealloc_to/alloc don't write slot data.
        let local_start = pop_start;
        self.arena.alloc_at(local_start, total)?;
        let stack_start = local_start + local_capacity;

        // Zero non-arg slots (locals beyond args + the operand stack window).
        let buf = self.arena.buf_mut();
        buf[(local_start + total_pops)..(local_start + total)].fill(types::Slot::NONE);

        let stack_end = local_start + total;
        let frame = if !method_ptr.is_null() {
            frame::Frame::new_with_method(
                method_ptr, code_arc.as_ptr(), code_arc.len(),
                local_start, local_capacity, stack_start, stack_end, class_ptr,
            )
        } else {
            let method_name_arc = vm!(self, class_loader).intern(method_name);
            let method_type_arc = vm!(self, class_loader).intern(method_type);
            frame::Frame::new(
                method_class, method_name_arc, method_type_arc, code_arc,
                local_start, local_capacity, stack_start, stack_end, class_ptr,
            )
        };

        self.frames.push(frame);
        self.acquire_method_monitor_fast(is_sync, is_static, class_name);
        assert_arena_invariant!(self, "pop_args_and_push_frame exit");
        Ok(())
    }

    pub(crate) fn pop_args_and_push_frame_cached(
        &mut self,
        cached: &class_file::CachedMethodCode,
        arg_count: usize,
    ) -> Result<()> {
        self.pop_args_and_push_frame_cached_inner(cached, arg_count, true)
    }

    pub(crate) fn pop_args_and_push_frame_cached_static(
        &mut self,
        cached: &class_file::CachedMethodCode,
        arg_count: usize,
    ) -> Result<()> {
        self.pop_args_and_push_frame_cached_inner(cached, arg_count, false)
    }

    /// HotSpot-style overlap cached push: caller's last `total_pops` operand
    /// slots ARE the callee's first locals — no copy. Relies on the invariant
    /// (established by `pop_frame` and the hot-return paths) that
    /// arena.ptr == caller.stack_end on entry.
    /// Interpreter fast entry for an already-linked bytecode method (HotSpot
    /// generate_normal_entry): the caller's outgoing arguments become the
    /// callee's first locals in place, the remaining locals and the
    /// max_stack operand slots are zeroed, and the activation is pushed.
    /// `sp_index` is the caller's operand-stack top (arena index). Returns
    /// false, with nothing changed, for anything the general path must
    /// handle (stack overflow, no Method*, arena full). A synchronized method
    /// is locked (HotSpot's synchronized entry, zerolocals_synchronized).
    /// The receiver has already been null-checked by the caller.
    #[inline(always)]
    pub(crate) unsafe fn push_linked_frame(
        &mut self,
        cached: &class_file::CachedMethodCode,
        total_pops: usize,
        sp_index: usize,
    ) -> bool {
        if self.frames.len() > MAX_FRAME_DEPTH || cached.method_ptr.is_null() {
            return false;
        }
        let local_start = sp_index - total_pops;
        let local_capacity = (cached.max_locals as usize).max(total_pops);
        let stack_start = local_start + local_capacity;
        let stack_end = stack_start + (cached.max_stack as usize).max(16);
        if stack_end > self.arena.capacity() { return false; }
        self.frames.last_mut().unwrap_unchecked().stack_top = local_start;
        self.arena.dealloc_to(stack_end);
        let a = self.arena.as_mut_ptr();
        // Same zeroing as pop_args_and_push_frame_cached_inner.
        std::ptr::write_bytes(a.add(local_start + total_pops), 0,
            stack_start + cached.max_stack as usize - (local_start + total_pops));
        self.frames.push_reserved(frame::Frame::new_with_method(
            cached.method_ptr, cached.code_ptr, cached.code_len,
            local_start, local_capacity, stack_start, stack_end, cached.class_ptr,
        ));
        if cached.is_synchronized { self.acquire_method_monitor_sync(cached.is_static, &cached.method_class); }
        true
    }

    fn pop_args_and_push_frame_cached_inner(
        &mut self,
        cached: &class_file::CachedMethodCode,
        arg_count: usize,
        has_receiver: bool,
    ) -> Result<()> {
        assert_arena_invariant!(self, "pop_args_and_push_frame_cached_inner entry");
        // Depth guard — REQUIRED on the resident-loop hot path. Since
        // DISPATCH_RESIDENT_PLAN Steps 3-4, recursive invoke/return stay in the
        // dispatch loop and grow ONLY the frames Vec (no native-stack recursion
        // that would self-limit). Without this check, deep/infinite recursion
        // fills the fixed-capacity FrameStack (FRAME_STACK_CAPACITY) and the
        // next push reallocates — invalidating the resident `*mut Frame`. Throw
        // StackOverflowError first, exactly like the cold push paths. The cap
        // (4096) sits below FRAME_STACK_CAPACITY (4160) so we never reach the
        // Vec's capacity. Returned as an Err → hot_invoke* maps it to a Java
        // StackOverflowError via report_to_exception (catchable by user code).
        if self.frames.len() > MAX_FRAME_DEPTH {
            return Err(eyre!("StackOverflowError: frame depth {}", self.frames.len()));
        }
        let total_pops = arg_count + if has_receiver { 1 } else { 0 };

        let frame = self.frames.last_mut().unwrap();
        if frame.stack_top < frame.stack_start + total_pops {
            internal_error!("pop_args_cached: stack underflow");
        }
        let pop_start = frame.stack_top - total_pops;

        if has_receiver && self.arena.buf()[pop_start].is_null() {
            return Err(eyre!(self.alloc_exception("java/lang/NullPointerException")));
        }

        frame.stack_top = pop_start;

        let local_capacity = (cached.max_locals as usize).max(total_pops); // JVMS: max_locals includes the parameters
        let stack_capacity = (cached.max_stack as usize).max(16);
        let total = local_capacity + stack_capacity;

        // Overlap: rewind to pop_start, then alloc(total). The args at
        // pop_start..pop_start+total_pops are still in place because dealloc_to/
        // alloc don't write slot data — they only move the cursor.
        let local_start = pop_start;
        self.arena.alloc_at(local_start, total)?;
        let stack_start = local_start + local_capacity;

        // Zero the non-arg locals (as HotSpot's generate_normal_entry does) and
        // the max_stack operand slots: the precise oop map of a top frame can
        // name a slot below max_stack this frame has not written yet (the
        // pending result of an invoke). Slots past max_stack (the `.max(16)`
        // headroom) are never named by any oop map, so they are not zeroed.
        let buf = self.arena.buf_mut();
        let zero_end = stack_start + cached.max_stack as usize;
        buf[(local_start + total_pops)..zero_end].fill(types::Slot::NONE);

        let stack_end = local_start + total;
        // Hot path: store the Method* (no Arc clones). Fall back to the legacy
        // Arc constructor only when the cache has no method_ptr (synthetic/
        // Holder methods not in a Methods table) — preserves correctness.
        let frame = if !cached.method_ptr.is_null() {
            frame::Frame::new_with_method(
                cached.method_ptr, cached.code_ptr, cached.code_len,
                local_start, local_capacity, stack_start, stack_end, cached.class_ptr,
            )
        } else {
            // Synthetic/Holder method (no Method*). `cached` is a
            // CachedMethodCode living in a ClassFile's resolved_* slot
            // (AtomicOption, first-write-wins, never freed until VM teardown),
            // so its name Arcs are VM-lifetime stable — derive *const str from
            // them directly, no pool_str mutex. SAFETY: the cache (and thus the
            // Arcs + code bytes) outlives this frame.
            frame::Frame::new_synthetic_stable(
                &cached.method_class, &cached.method_name, &cached.method_desc,
                cached.code_ptr, cached.code_len,
                local_start, local_capacity, stack_start, stack_end, cached.class_ptr,
            )
        };

        self.frames.push(frame);
        self.acquire_method_monitor_fast(
            cached.is_synchronized, cached.is_static, &cached.method_class);
        assert_arena_invariant!(self, "pop_args_and_push_frame_cached_inner exit");
        Ok(())
    }

    pub(crate) fn push_frame_direct_arc(
        &mut self,
        class_name: &str,
        method_name_arc: Arc<str>,
        method_type_arc: Arc<str>,
        has_receiver: bool,
    ) -> Result<()> {
        assert_arena_invariant!(self, "push_frame_direct_arc entry");
        if self.frames.len() > MAX_FRAME_DEPTH {
            return Err(eyre!("StackOverflowError: frame depth {} in {}.{}", self.frames.len(), class_name, method_name_arc));
        }
        // Resolve method code + holder ptr in one pass (the holder IS the
        // Frame.class_ptr — skips the separate get(&method_class) below). Keep
        // the sync/static flags so we can use the fast monitor path instead of
        // re-resolving via acquire_method_monitor_if_synchronized.
        let (method_class, max_locals, max_stack, code_arc, is_sync, is_static, class_ptr, method_ptr) =
            vm!(self, class_loader).get_method_code_and_holder(
                class_name,
                &method_name_arc,
                &method_type_arc,
            )?;

        let total_pops =
            JavaThread::parse_argument_stack_slots(&method_type_arc) + (has_receiver as usize);

        // Pop args from caller's stack directly
        let frame = self.frames.last_mut().unwrap();
        if frame.stack_top < frame.stack_start + total_pops {
            return Err(eyre!("push_frame_direct: not enough stack slots"));
        }
        let pop_start = frame.stack_top - total_pops;
        frame.stack_top = pop_start;

        let local_capacity = (max_locals as usize).max(total_pops); // JVMS: max_locals includes the parameters
        let stack_capacity = (max_stack as usize).max(16);
        let total = local_capacity + stack_capacity;

        // HotSpot-style overlap: caller's last `total_pops` operand slots ARE
        // the callee's first locals — no copy. Args already have cat-2 values
        // doubled. Invariant: arena.ptr == caller.stack_end on entry.
        let local_start = pop_start;
        self.arena.alloc_at(local_start, total)?;
        let stack_start = local_start + local_capacity;

        let buf = self.arena.buf_mut();
        buf[(local_start + total_pops)..(local_start + total)].fill(types::Slot::NONE);

        let stack_end = local_start + total;
        // All three names are VM-lifetime stable Arcs: method_class is interned
        // (string_pool) or a ClassFile's own name Arc; method_name_arc/
        // method_type_arc are interned Arcs supplied by the caller. So derive
        // *const str from them directly — no pool_str mutex, no re-intern.
        // code_arc's bytes are owned by the method's Code attribute (Box-pinned
        // ClassFile), stable for the frame's life.
        let frame = if !method_ptr.is_null() {
            frame::Frame::new_with_method(
                method_ptr, code_arc.as_ptr(), code_arc.len(),
                local_start, local_capacity, stack_start, stack_end, class_ptr,
            )
        } else {
            frame::Frame::new_synthetic_stable(
                &method_class, &method_name_arc, &method_type_arc,
                code_arc.as_ptr(), code_arc.len(),
                local_start, local_capacity, stack_start, stack_end, class_ptr,
            )
        };

        self.frames.push(frame);
        // Use the sync/static flags already resolved above (fast path) instead
        // of acquire_method_monitor_if_synchronized, which would run a SECOND
        // _find_method + get() just to re-read ACC_SYNCHRONIZED — the dominant
        // cost on StringBuilder.append-heavy code (non-synchronized methods
        // paying a full re-resolution to discover they're not synchronized).
        self.acquire_method_monitor_fast(is_sync, is_static, class_name);
        assert_arena_invariant!(self, "push_frame_direct_arc exit");
        Ok(())
    }


    pub(crate) fn run_frame(&mut self) -> Result<()> {
        self.run_frame_dispatch().map(|_| ())
    }


    /// The executing method's class: the frame's own ClassFile pointer (HotSpot
    /// method->constants()->pool_holder()); the name lookup only for a frame
    /// without one.
    pub(crate) fn get_current_class(&mut self) -> Result<&class_file::ClassFile> {
        let frame = self.frames.last().ok_or_else(|| eyre!("get_current_class: no frame"))?;
        if !frame.class_ptr.is_null() {
            // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
            return Ok(unsafe { &*frame.class_ptr });
        }
        let classname: &str = unsafe { &*(frame.get_classname() as *const str) };
        vm!(self, class_loader).get(classname)
    }

    pub(crate) fn get_class_instance_mut(
        &mut self,
        classname: &str,
    ) -> Result<types::ObjectView> {
        if !vm!(self, heap).has_class_instance(classname) {
            vm!(self, heap)
                .alloc_class_obj( vm_mut!(self, class_loader), classname)?;
        }

        vm!(self, heap).get_class_instance_mut(classname)
    }
}
