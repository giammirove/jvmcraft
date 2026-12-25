use super::link_resolver::Call;
use crate::class_loader::methods::MethodInfo;
use super::*;

impl JavaThread {
    // https://docs.oracle.com/javase/specs/jvms/se17/html/jvms-6.html#jvms-6.5.invokestatic
    pub(crate) fn exec_invokestatic(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_instruction().is_break() { return None; }
        let index = match self.get_current_frame_mut().unwrap().read_ju2() {
            Ok(v) => v,
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        let curr_class_name: &str =
            unsafe { &*(self.frames.last().unwrap().get_classname() as *const str) };
        // Per-call-site resolution cache (like HotSpot's ConstantPoolCache._resolved_method_entries)
        let class_ptr = self.frames.last().unwrap().class_ptr;
        if !class_ptr.is_null() {
            let caller_cf = unsafe { &*class_ptr };
            if let Some(entry) = caller_cf.resolved_methods.get(index as usize).and_then(|ao| ao.get()) {
                // The class initialization barrier: another thread may still be at it.
                // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
                if entry.cached_code.and_then(|c| unsafe { c.class_ptr.as_ref() }).is_some_and(|c| !c.is_fully_initialized()) {
                    if let Err(e) = self.init_class(&entry.declaring_class) {
                        let exc = self.report_to_exception(&e);
                        self.pending_exception = Some(exc.0);
                        return None;
                    }
                }
                if entry.intrinsic_id != 0 {
                    match self.call_static_intrinsic(entry.intrinsic_id) {
                        Ok(Some(())) => return None,
                        Ok(None) => {}
                        Err(e) => {
                            let exc = self.report_to_exception(&e);
                            self.pending_exception = Some(exc.0);
                            return None;
                        }
                    }
                }
                if entry.mh_link != class_file::MH_LINK_NONE {
                    match self.link_to_intrinsic(entry.mh_link, entry.arg_slots as usize) {
                        Ok(()) => return None,
                        Err(e) => {
                            let exc = self.report_to_exception(&e);
                            self.pending_exception = Some(exc.0);
                            return None;
                        }
                    }
                }
                if entry.is_native {
                    if let Err(e) = self.call_native_linked(&entry.native_link, true, &entry.declaring_class, &entry.method_name, &entry.method_desc) {
                        let exc = self.report_to_exception(&e);
                        self.pending_exception = Some(exc.0);
                        return None;
                    }
                } else if let Some(cached) = entry.cached_code {
                    if let Err(e) = self.pop_args_and_push_frame_cached_static(cached, entry.arg_slots as usize) {
                        let exc = self.report_to_exception(&e);
                        self.pending_exception = Some(exc.0);
                        return None;
                    }
                } else {
                    let arg_count = entry.arg_slots as usize;
                    if let Err(e) = self.pop_args_and_push_frame(
                        &entry.declaring_class,
                        &entry.method_name,
                        &entry.method_desc,
                        arg_count,
                        false,
                    ) {
                        let exc = self.report_to_exception(&e);
                        self.pending_exception = Some(exc.0);
                        return None;
                    }
                }
                return None;
            }
        }

        // Resolve by (caller class_ptr, cp_index): class_ptr is already in
        // hand from the IC fast path above, so skip the by-name get inside
        // resolve_method_ref (cached handles a 0 ptr by name internally).
        let (class_name, method_name, method_type) = match vm!(self, class_loader)
            .resolve_method_ref_cached(class_ptr as usize, curr_class_name, index) {
            Ok(v) => v,
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        if !vm!(self, heap).has_class_instance(&class_name) {
            if let Err(e) = vm!(self, heap)
                .alloc_class_obj( vm_mut!(self, class_loader), &class_name) {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }

        }

        // LinkResolver::resolve_static_call: initialize the class of the method.
        let holder = vm!(self, class_loader).resolve_method_holder(&class_name, &method_name, &method_type);
        if let Err(e) = self.init_class(holder.as_deref().unwrap_or(&class_name)) {
            let exc = self.report_to_exception(&e);
            self.pending_exception = Some(exc.0);
            return None;
        }

        // VM intrinsics: single-instruction equivalents for trivial JDK methods.
        match self.try_static_intrinsic(&class_name, &method_name, &method_type) {
            Ok(Some(())) => {
                // Cache the call site so the IC-hit path (top of this fn) runs
                // try_static_intrinsic directly next time — WITHOUT this, an
                // intrinsic like Math.max re-ran resolve_method_ref_cached (a
                // DashMap get) + has_class_instance/init checks on EVERY call
                // (e.g. 2x/iteration in a light-propagation loop). cached_code=None
                // + is_native=false: the IC-hit path calls try_static_intrinsic
                // before consulting either, so it returns before they matter.
                if !class_ptr.is_null() {
                    let caller_cf_mut = unsafe { &mut *(class_ptr as *mut crate::class_loader::class_file::ClassFile) };
                    if (index as usize) < caller_cf_mut.resolved_methods.len() {
                        caller_cf_mut.resolved_methods.cell(index as usize).set(
                            crate::class_loader::class_file::ResolvedMethod {
                                declaring_class: class_name.clone(),
                                method_name: method_name.clone(),
                                method_desc: method_type.clone(),
                                is_native: false,
                                cached_code: None,
                                arg_slots: JavaThread::parse_argument_stack_slots(&method_type) as u16,
                                intrinsic_id: JavaThread::static_intrinsic_id(&class_name, &method_name, &method_type),
                                mh_link: crate::class_loader::class_file::MH_LINK_NONE,
                                native_link: crate::native::native_args::NativeLink::new(),
                                entry: crate::class_loader::class_file::MethodEntry::General,
                            }.linked(),
                        );
                    }
                }
                return None;
            }
            Ok(None) => {}
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        }

        if vm!(self, class_loader)
            .is_method_native(&class_name, &method_name, &method_type)
            .unwrap_or(false)
        {
            // Bind the native by its declaring class (see resolve_method_holder).
            let class_name = vm!(self, class_loader)
                .resolve_method_holder(&class_name, &method_name, &method_type)
                .map(std::sync::Arc::<str>::from)
                .unwrap_or(class_name);
            let mh_link = crate::class_loader::class_file::mh_link_id(&class_name, &method_name);
            let arg_slots = JavaThread::parse_argument_stack_slots(&method_type) as u16;
            if !class_ptr.is_null() {
                let caller_cf_mut = unsafe { &mut *(class_ptr as *mut crate::class_loader::class_file::ClassFile) };
                if (index as usize) < caller_cf_mut.resolved_methods.len() {
                    caller_cf_mut.resolved_methods.cell(index as usize).set(
                        crate::class_loader::class_file::ResolvedMethod {
                            declaring_class: class_name.clone(),
                            method_name: method_name.clone(),
                            method_desc: method_type.clone(),
                            is_native: true,
                            cached_code: None,
                            arg_slots,
                            intrinsic_id: 0,
                            mh_link,
                            native_link: crate::native::native_args::NativeLink::new(),
                            entry: crate::class_loader::class_file::MethodEntry::General,
                        }.linked(),
                    );
                }
            }
            // As the linked site does, above.
            let called = if mh_link != class_file::MH_LINK_NONE { self.link_to_intrinsic(mh_link, arg_slots as usize) }
                else { self.call_native(true, &class_name, &method_name, &method_type).map(|_| ()) };
            if let Err(e) = called {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
            }
            return None;
        }

        debug!(
            "        [~] InvokeStatic {} {} {}",
            class_name, method_name, method_type
        );

        let arg_count = JavaThread::parse_argument_stack_slots(&method_type);

        let method = vm!(self, class_loader).resolve_method_ptr(&class_name, &method_name, &method_type, false)
            .ok_or_else(|| eyre!(errors::InternalError::CodeNotFound(class_name.to_string(), method_name.to_string(), method_type.to_string())));
        let (method_class, actual_desc) = match method {
            Ok(method) => {
                // SAFETY: methods and their classes stay as long as the VM.
                let method = unsafe { &*method };
                (unsafe { method.holder().as_ref() }.map_or_else(|| class_name.to_string(), |holder| holder.get_name().to_owned()), method_type.clone())
            }
            Err(e) => {
                self.pending_exception = Some(self.report_to_exception(&e).0);
                return None;
            }
        };

        if !class_ptr.is_null() {
            let cached_code = vm!(self, class_loader).linked_code(&method_class, &method_name, &actual_desc);
            let caller_cf_mut = unsafe { &mut *(class_ptr as *mut crate::class_loader::class_file::ClassFile) };
            if (index as usize) < caller_cf_mut.resolved_methods.len() {
                caller_cf_mut.resolved_methods.cell(index as usize).set(
                    crate::class_loader::class_file::ResolvedMethod {
                        declaring_class: Arc::from(method_class.as_str()),
                        method_name: method_name.clone(),
                        method_desc: actual_desc.clone(),
                        is_native: false,
                        cached_code,
                        arg_slots: arg_count as u16,
                        // The resolved method's intrinsic (Method::intrinsic_id).
                        intrinsic_id: JavaThread::static_intrinsic_id(&method_class, &method_name, &actual_desc),
                        mh_link: crate::class_loader::class_file::MH_LINK_NONE,
                        native_link: crate::native::native_args::NativeLink::new(),
                        entry: crate::class_loader::class_file::MethodEntry::General,
                    }.linked(),
                );
            }
        }

        if let Err(e) = self.pop_args_and_push_frame(&method_class, &method_name, &actual_desc, arg_count, false) {
            let exc = self.report_to_exception(&e);
            self.pending_exception = Some(exc.0);
            return None;
        }

        None
    }

    pub(crate) fn exec_invokevirtual(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_instruction().is_break() { return None; }
        let index = match self.get_current_frame_mut().unwrap().read_ju2() {
            Ok(v) => v,
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        let curr_class_name: &str =
            unsafe { &*(self.frames.last().unwrap().get_classname() as *const str) };



        // IC fast path: per-class resolved_virtuals array (like HotSpot's ResolvedMethodEntry[])
        let class_ptr = self.frames.last().unwrap().class_ptr;
        if !class_ptr.is_null() {
            match self.virtual_ic_dispatch(class_ptr, index) {
                Ok(Some(())) => return None,
                Ok(None) => {}
                Err(e) => {
                    let exc = self.report_to_exception(&e);
                    self.pending_exception = Some(exc.0);
                    return None;
                }
            }
        }

        // Resolve by (caller class_ptr, cp_index): class_ptr already in hand
        // from the virtual IC above; skip the by-name get in resolve_method_ref.
        let (class_name, method_name, method_type) = match vm!(self, class_loader)
            .resolve_method_ref_cached(class_ptr as usize, curr_class_name, index) {
            Ok(v) => v,
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        // Signature-polymorphic dispatch: invokeBasic on MethodHandle in hidden class
        // bytecode must NOT resolve the receiver's class from the stack — the receiver
        // slot may contain a raw long/int in erased LambdaForm bytecode.
        // invokeBasic is a VM intrinsic (vmIntrinsics::_invokeBasic) for every
        // caller: LambdaForm$MH hidden classes and the pregenerated
        // DelegatingMethodHandle/Invokers $Holder classes alike.
        if &*class_name == "java/lang/invoke/MethodHandle" && &*method_name == "invokeBasic"
        {
            // Link the call site once (see INVOKE_BASIC_SLOT).
            let arg_count = JavaThread::parse_argument_stack_slots(&method_type);
            if !class_ptr.is_null() {
                let caller = unsafe { &mut *(class_ptr as *mut class_file::ClassFile) };
                if (index as usize) < caller.resolved_virtuals.len() {
                    caller.resolved_virtuals.cell(index as usize).set(class_file::ResolvedVirtual {
                        declaring_class: class_name.clone(),
                        method_name: method_name.clone(),
                        method_desc: method_type.clone(),
                        arg_count,
                        is_native: true,
                        vtable_slot: Self::INVOKE_BASIC_SLOT,
                        receiver_klass: 0,
                        linked_method: 0,
                        cached_code: None,
                        intrinsic: false,
                        mono_fast: false,
                        itable: None,
                        native_link: crate::native::native_args::NativeLink::new(),
                    });
                }
            }
            if let Err(e) = self.invoke_basic_intrinsic(arg_count) { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); }
            return None;
        }

        // invokehandle: a VarHandle access mode or MethodHandle.invoke/
        // invokeExact (HotSpot rewrites these invokevirtuals to invokehandle).
        // Link the call site once — LinkResolver::lookup_polymorphic_method via
        // MethodHandleNatives.linkMethod — keeping the adapter in the IC entry
        // and the appendix in resolved_references[index], then enter it.
        if (&*class_name == "java/lang/invoke/VarHandle"
            && crate::native::java::lang::invoke::varhandle::is_access_mode_method(&method_name))
            || (&*class_name == "java/lang/invoke/MethodHandle"
                && matches!(&*method_name, "invoke" | "invokeExact"))
        {
            let linked = self.invokehandle_linkage(curr_class_name, &class_name, &method_name, &method_type);
            let (adapter, appendix) = match linked {
                Ok(v) => v,
                Err(e) => {
                    if let Some(p) = e.downcast_ref::<crate::runtime::errors::PendingException>() { self.pending_exception = Some(p.0); return None; }
                    let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None;
                }
            };
            if !class_ptr.is_null() {
                let caller = unsafe { &*class_ptr };
                let i = index as usize;
                if i < caller.resolved_virtuals.len() && i < caller.resolved_references.len() {
                    // Appendix first: a reader that sees the IC entry finds it.
                    caller.set_resolved_reference(i, appendix);
                    caller.resolved_virtuals.cell(i).set(class_file::ResolvedVirtual {
                        declaring_class: class_name.clone(),
                        method_name: method_name.clone(),
                        method_desc: method_type.clone(),
                        arg_count: JavaThread::parse_argument_stack_slots(&method_type),
                        is_native: true,
                        vtable_slot: Self::INVOKEHANDLE_SLOT,
                        receiver_klass: 0,
                        linked_method: adapter,
                        cached_code: None,
                        intrinsic: false,
                        mono_fast: false,
                        itable: None,
                        native_link: crate::native::native_args::NativeLink::new(),
                    });
                }
            }
            if let Err(e) = self.invokehandle_enter(adapter, appendix, &method_type) {
                if let Some(p) = e.downcast_ref::<crate::runtime::errors::PendingException>() { self.pending_exception = Some(p.0); return None; }
                let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0);
            }
            return None;
        }

        match self.try_virtual_intrinsic(&class_name, &method_name, &method_type) {
            Ok(Some(())) => return None,
            Ok(None) => {}
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        }

        debug!(
            "        [~] InvokeVirtual {} {} {} from {}",
            class_name, method_name, method_type, curr_class_name
        );

        let arg_count = JavaThread::parse_argument_stack_slots(&method_type);

        // Peek at receiver on the stack without popping
        let total_pops = arg_count + 1; // +1 for receiver
        let frame = self.frames.last().unwrap();
        let receiver_idx = frame.stack_top - total_pops;
        let receiver_slot = self.arena.buf()[receiver_idx];
        if receiver_slot.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return None;
        }

        let caller_class: &str = {
            let cn = vm!(self, heap).classname_of(receiver_slot.as_ref()) as *const str;
            unsafe { &*cn }
        };

        // JVMS §invokevirtual "Selection": if the resolved method is PRIVATE, it is
        // NOT overridable, so selection does NOT walk the receiver's runtime class —
        // it invokes the resolved method directly (same class as invokespecial would).
        // Without this, a superclass method (e.g. Handler.setEncoding) that does
        // `invokevirtual thisClass.privateHelper()` (Handler.setEncoding0) is
        // mis-dispatched to a same-named private method in the receiver's subclass
        // (StreamHandler.setEncoding0), which calls back up → infinite recursion →
        // StackOverflowError. (Found via Mauve java.util.logging.{StreamHandler,
        // SocketHandler,XMLFormatter} cluster.) Detect it on the CP-resolved
        // (class_name, method_name, method_type) and dispatch to class_name.
        let resolved_private: Option<Arc<str>> =
            vm_mut!(self, class_loader).resolved_private_probe(&class_name, &method_name, &method_type);


        debug!(
            "        [~] InvokeVirtual {} {} {} {}",
            caller_class, method_name, method_type, arg_count
        );

        // For a private resolved method, selection uses the resolved class, NOT the
        // receiver's runtime class (JVMS selection rule; see resolved_private above).
        let dispatch_class: &str = resolved_private.as_deref().unwrap_or(caller_class);

        let method_result =
            vm!(self, class_loader)
                .get_method_is_native(dispatch_class, &method_name, &method_type);
        if method_result.is_err() && *method_name == *"clone" && caller_class.starts_with("[") {
            // Arrays select Object.clone: an array klass has
            // java.lang.Object's vtable (HotSpot Universe::base_vtable).
            if !class_ptr.is_null() {
                self.virtual_ic_populate(class_ptr, index, caller_class, &method_name, &method_type, arg_count, true, None);
            }
            if let Err(e) = self.call_native(false, "java/lang/Object", &method_name, &method_type) { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            return None;
        }
        let (method_class, is_native) = match method_result {
            Ok(v) => v,
            Err(_) => {
                let error = self.missing_virtual_method(&class_name, &method_name, &method_type, receiver_slot.as_ref());
                self.pending_exception = Some(self.report_to_exception(&error).0);
                return None;
            }
        };

        // Populate IC for next call. An array receiver links like any other:
        // its klass has java.lang.Object's vtable (HotSpot
        // Universe::base_vtable), so the entry is valid for every receiver.
        if !class_ptr.is_null() {
            if let Some(ref private_class) = resolved_private {
                // Private resolved method: statically bound (JVMS §5.4.6,
                // HotSpot CallInfo::direct_call → ConstantPoolCache entry).
                // Cache a DIRECT entry (vtable_slot = PRIVATE_DIRECT sentinel)
                // that dispatches to the RESOLVED class's method without
                // receiver-type selection — never the receiver's same-named
                // override. Skipping the IC here (the old behavior) sent every
                // nest-private invokevirtual (javac compiles same-class private
                // calls as invokevirtual) through the cold resolve path —
                // Minecraft worldgen worker threads spent ~all their time in
                // get_method_is_native re-resolving the same private methods.
                self.private_ic_populate(
                    class_ptr,
                    index,
                    private_class,
                    &method_name,
                    &method_type,
                    arg_count,
                    is_native,
                    None,
                );
            } else {
                self.virtual_ic_populate(
                    class_ptr,
                    index,
                    caller_class,
                    &method_name,
                    &method_type,
                    arg_count,
                    is_native,
                    None,
                );
            }
        }

        match (&*method_class, &*method_name, &*method_type) {
            _ if is_native => {
                debug!(
                    "[!] {} {} is native virtual in {}",
                    method_name, method_type, method_class
                );
                if let Err(e) = self.call_native(false, &method_class, &method_name, &method_type) { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            }
            _ => {
                if let Err(e) = self.pop_args_and_push_frame(&method_class, &method_name, &method_type, arg_count, true) { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            }
        }

        None
    }

    // https://docs.oracle.com/javase/specs/jvms/se17/html/jvms-4.html#jvms-4.10.1.9.invokespecial
    // compile time
    /// The receiver of an invokespecial with `arg_slots` argument slots above it.
    #[inline]
    fn invokespecial_receiver_is_null(&self, arg_slots: usize) -> bool {
        let frame = self.frames.last().unwrap();
        frame.stack_top > arg_slots && self.arena.buf()[frame.stack_top - arg_slots - 1].is_null()
    }

    /// LinkResolver::runtime_resolve_special_method: the verifier leaves the receiver of a call from an
    /// interface to this.
    fn check_special_receiver(&mut self, sender: &class_file::ClassFile, arg_slots: usize) -> Result<()> {
        let receiver = self.arena.buf()[self.frames.last().expect("a caller").stack_top - arg_slots - 1].as_ref();
        // SAFETY: classes stay as long as the VM.
        let class = unsafe { &*vm!(self, heap).obj_klass(receiver) };
        if self.klass_is_subtype_of(class, sender)? { return Ok(()); }
        let message = format!("Receiver class {} must be the current class or a subtype of interface {}", class.external_name(), sender.external_name());
        Err(self.alloc_exception_msg("java/lang/IllegalAccessError", &message).into())
    }

    pub(crate) fn exec_invokespecial(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_instruction().is_break() { return None; }
        let index = match self.get_current_frame_mut().unwrap().read_ju2() {
            Ok(v) => v,
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        let curr_class_name: &str =
            unsafe { &*(self.frames.last().unwrap().get_classname() as *const str) };

        // Per-call-site resolution IC (like HotSpot's ConstantPoolCache and the
        // exec_invokestatic IC). invokespecial is monomorphic — the target is
        // fixed by the CP index (constructors, private, super-calls), so we can
        // cache the resolved ResolvedMethod (incl. CachedMethodCode = Method* +
        // code + is_native) and skip BOTH the per-call is_method_native resolve
        // AND push_frame_direct_arc's get_method_code_and_holder resolve. This is
        // the hot path of `new X(...)` — e.g. the new String(byte[],byte) every
        // string concat runs (the makeConcat LambdaForm's invokespecial).
        let caller_ptr = self.frames.last().unwrap().class_ptr;
        if !caller_ptr.is_null() {
            let caller_cf = unsafe { &*caller_ptr };
            if let Some(entry) = caller_cf.resolved_methods.get(index as usize).and_then(|ao| ao.get()) {
                if self.invokespecial_receiver_is_null(entry.arg_slots as usize) {
                    self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
                    return None;
                }
                if entry.is_native {
                    if let Err(e) = self.call_native_linked(&entry.native_link, false, &entry.declaring_class, &entry.method_name, &entry.method_desc) {
                        let exc = self.report_to_exception(&e);
                        self.pending_exception = Some(exc.0);
                        return None;
                    }
                } else if let Some(cached) = entry.cached_code {
                    if let Err(e) = self.pop_args_and_push_frame_cached(cached, entry.arg_slots as usize) {
                        let exc = self.report_to_exception(&e);
                        self.pending_exception = Some(exc.0);
                        return None;
                    }
                } else if let Err(e) = self.pop_args_and_push_frame(
                    &entry.declaring_class, &entry.method_name, &entry.method_desc,
                    entry.arg_slots as usize, true) {
                    let exc = self.report_to_exception(&e);
                    self.pending_exception = Some(exc.0);
                    return None;
                }
                return None;
            }
        }

        // Resolve by (caller class_ptr, cp_index): the holder ptr the caller
        // already holds, skipping the by-name get inside resolve_method_ref.
        let (class_name, method_name, method_type) = match vm!(self, class_loader)
            .resolve_method_ref_cached(caller_ptr as usize, curr_class_name, index) {
            Ok(v) => v,
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        if !vm!(self, heap).has_class_instance(&class_name) {
            if let Err(e) = vm!(self, heap)
                .alloc_class_obj( vm_mut!(self, class_loader), &class_name) {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        }

        // SAFETY: classes stay as long as the VM.
        let class_name = match unsafe { caller_ptr.as_ref() }.map(|caller| self.link_method(caller, index, Call::Special)) {
            Some(Ok(Some(method))) => vm!(self, class_loader).intern(unsafe { &*method.holder() }.get_name()),
            Some(Err(e)) => {
                self.pending_exception = Some(self.report_to_exception(&e).0);
                return None;
            }
            _ => class_name,
        };

        let is_native = match vm!(self, class_loader)
            .is_method_native(&class_name, &method_name, &method_type) {
            Ok(v) => v,
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        // Populate the per-call-site IC (mirrors exec_invokestatic). arg_slots
        // excludes the receiver (pop_args_and_push_frame_cached adds it via has_receiver).
        let arg_count = JavaThread::parse_argument_stack_slots(&method_type);
        // invokespecial null-checks its receiver (HotSpot
        // TemplateTable::invokespecial: null_check(recv)).
        if self.invokespecial_receiver_is_null(arg_count) {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return None;
        }
        // SAFETY: as above.
        let sender = unsafe { caller_ptr.as_ref() }.filter(|caller| caller.is_interface() && &*method_name != "<init>");
        if let Some(Err(e)) = sender.map(|sender| self.check_special_receiver(sender, arg_count)) {
            self.pending_exception = Some(self.report_to_exception(&e).0);
            return None;
        }
        // As InterpreterRuntime::resolve_invoke, for that check: calls from an interface are resolved each time.
        if !caller_ptr.is_null() && sender.is_none()
        {
            let cached_code = if is_native { None } else {
                vm!(self, class_loader).linked_code(&class_name, &method_name, &method_type)
            };
            let caller_cf_mut = unsafe { &mut *(caller_ptr as *mut crate::class_loader::class_file::ClassFile) };
            if (index as usize) < caller_cf_mut.resolved_methods.len() {
                caller_cf_mut.resolved_methods.cell(index as usize).set(
                    crate::class_loader::class_file::ResolvedMethod {
                        declaring_class: class_name.clone(),
                        method_name: method_name.clone(),
                        method_desc: method_type.clone(),
                        is_native,
                        cached_code,
                        arg_slots: arg_count as u16,
                        intrinsic_id: 0,
                        mh_link: crate::class_loader::class_file::MH_LINK_NONE,
                        native_link: crate::native::native_args::NativeLink::new(),
                        entry: crate::class_loader::class_file::MethodEntry::General,
                    }.linked(),
                );
            }
        }

        if is_native {
            debug!("[!] {} is native in {}", method_name, class_name);

            if let Err(e) = self.call_native(false, &class_name, &method_name, &method_type) {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }

            return None;
        }

        // method_name/method_type are already interned Arcs (from
        // resolve_method_ref_cached) — pass them straight to the _arc path,
        // skipping push_frame_direct's re-intern (MH_INTERP_PERF_PLAN Lever 1).
        if self
            .push_frame_direct_arc(&class_name, method_name.clone(), method_type.clone(), true)
            .is_err()
        {
            if let Err(e) = self.pop_args_and_push_frame(&class_name, &method_name, &method_type, arg_count, true) {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        }

        None
    }

    /// The method of a reference that is linked.
    fn resolved_method(&mut self, class: &str, name: &str, descriptor: &str) -> Result<&'static MethodInfo> {
        let class = self.class_named(class)?;
        vm!(self, class_loader).look_up_method(class, name, descriptor)?
            .ok_or_else(|| eyre!(errors::InternalError::CodeNotFound(class.get_name().to_owned(), name.to_owned(), descriptor.to_owned())))
    }

    /// Why the class of `receiver` has no method to call for an invokevirtual.
    fn missing_virtual_method(&mut self, class: &str, name: &str, descriptor: &str, receiver: ju4) -> color_eyre::Report {
        // SAFETY: classes stay as long as the VM.
        let receiver = unsafe { &*vm!(self, heap).obj_klass(receiver) };
        let methods = self.resolved_method(class, name, descriptor)
            .and_then(|resolved| Ok((resolved, vm!(self, class_loader).look_up_method(receiver, name, descriptor)?)));
        match methods {
            Ok((resolved, selected)) => self.abstract_method_error(resolved, selected, Some(receiver)),
            Err(e) => e,
        }
    }

    /// InterpreterRuntime::throw_IncompatibleClassChangeErrorVerbose
    pub(crate) fn throw_not_implemented(&mut self, class: &str, interface: &str) {
        let message = format!("Class {} does not implement the requested interface {}", class.replace('/', "."), interface.replace('/', "."));
        self.pending_exception = Some(self.alloc_exception_msg("java/lang/IncompatibleClassChangeError", &message).0);
    }

    pub(crate) fn exec_invokeinterface(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_instruction().is_break() { return None; }
        let index = match self.get_current_frame_mut().unwrap().read_ju2() {
            Ok(v) => v,
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        // The redundancy is historical -> not needed
        let _count = match self.get_current_frame_mut().unwrap().read_ju1() {
            Ok(v) => v,
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        // The value of the fourth operand byte must always be zero.
        let _zero = match self.get_current_frame_mut().unwrap().read_ju1() {
            Ok(v) => v,
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        assert!(_zero == 0);

        let curr_class_name: &str =
            unsafe { &*(self.frames.last().unwrap().get_classname() as *const str) };

        // IC fast path for interface dispatch
        let iface_class_ptr = self.frames.last().unwrap().class_ptr;
        if !iface_class_ptr.is_null() {
            match self.virtual_ic_dispatch(iface_class_ptr, index) {
                Ok(Some(())) => return None,
                Ok(None) => {}
                Err(e) => {
                    let exc = self.report_to_exception(&e);
                    self.pending_exception = Some(exc.0);
                    return None;
                }
            }
        }

        debug!("{} {}", curr_class_name, index);

        // Resolve by (caller class_ptr, cp_index): iface_class_ptr already in
        // hand from the IC above; skip the by-name get in resolve_method_ref.
        let (class_name, method_name, method_type) = match vm!(self, class_loader)
            .resolve_method_ref_cached(iface_class_ptr as usize, curr_class_name, index) {
            Ok(v) => v,
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        debug!(
            "INVOKEINTERFACE {} {} {}",
            class_name, method_name, method_type
        );

        match self.try_virtual_intrinsic(&class_name, &method_name, &method_type) {
            Ok(Some(())) => return None,
            Ok(None) => {}
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        }

        if !vm!(self, heap).has_class_instance(&class_name) {
            if let Err(e) = vm!(self, heap)
                .alloc_class_obj( vm_mut!(self, class_loader), &class_name) {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        }

        if *method_name == *"synchronized" {
            panic!("Not handled synchronized yet")
        }

        let arg_count = JavaThread::parse_argument_stack_slots(&method_type);

        let args = match self.pop_arguments(arg_count, &class_name, true) {
            Ok(v) => v,
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };
        let args_start = args.start;
        let args_len = args.len;

        let caller = match self.arena.buf().get(args_start).copied() {
            Some(v) => v,
            None => {
                let e = eyre!(errors::InternalError::General(
                    "Caller not found in InvokeInterface".to_string()
                ));
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        let caller_class: &str = if caller.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return None;
        } else {
            let caller_ref = caller.as_ref();
            let cn = vm!(self, heap).classname_of(caller_ref) as *const str;
            unsafe { &*cn }
        };

        // LinkResolver::runtime_resolve_interface_method: the receiver has to implement the
        // interface. The verifier doesn't check that.
        let receiver_class = vm!(self, heap).obj_klass(caller.as_ref());
        let implements = vm_mut!(self, class_loader).get(&class_name).map(|c| c as *const _)
            .and_then(|interface| self.klass_is_subtype_of(receiver_class, interface));
        match implements {
            Ok(true) => {}
            Ok(false) => {
                self.throw_not_implemented(caller_class, &class_name);
                return None;
            }
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        }

        // SAFETY: classes and methods stay as long as the VM.
        let selected = self.resolved_method(&class_name, &method_name, &method_type)
            .and_then(|resolved| Ok((resolved, self.select_interface_method(resolved, unsafe { &*receiver_class })?)));
        let (resolved, method) = match selected {
            Ok(methods) => methods,
            Err(e) => {
                self.pending_exception = Some(self.report_to_exception(&e).0);
                return None;
            }
        };
        let method_class = vm!(self, class_loader).intern(unsafe { &*method.holder() }.get_name());

        // Populate IC for next call.
        if !iface_class_ptr.is_null() && resolved.is_private() {
            self.private_ic_populate(iface_class_ptr, index, &method_class, &method_name, &method_type, arg_count, method.is_native(),
                Some((receiver_class, unsafe { &*resolved.holder() })));
        } else if !iface_class_ptr.is_null() && (unsafe { &*resolved.holder() }.is_interface() || resolved.is_final()) {
            // As ConstantPoolCache::set_direct_or_vtable_call, calls of java.lang.Object's methods are
            // resolved each time, but for final ones: the vtable doesn't tell who implements the interface.
            // Link-time interface method resolution (JVMS §5.4.3.4, HotSpot
            // LinkResolver::resolve_interface_call): an interface method is
            // selected through the receiver's itable by (interface, index);
            // a java/lang/Object method is selected through the vtable.
            // SAFETY: as above.
            let interface = unsafe { &*resolved.holder() };
            let itable = interface.is_interface().then(|| interface.get_methods().iter().position(|m| std::ptr::eq(&**m, resolved))).flatten()
                .map(|index| class_file::ItableRef { iface: interface, index: index as u32 });
            self.virtual_ic_populate(
                iface_class_ptr,
                index,
                caller_class,
                &method_name,
                &method_type,
                arg_count,
                method.is_native(),
                itable,
            );
        }

        // Undo the pop — put args back on stack
        self.frames.last_mut().unwrap().stack_top = args_start + args_len;

        if method.is_native() {
            if let Err(e) = self.call_native(false, &method_class, &method_name, &method_type) { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            return None;
        }

        if let Err(e) = self.pop_args_and_push_frame(&method_class, &method_name, &method_type, arg_count, true) { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }

        None
    }

    /// Resolve a field reference for an object that has the field and cache the
    /// entry (InterpreterRuntime::resolve_get_put), so that later executions take
    /// the interpreter's fast path. None if the object's class has no such field.
    fn resolve_field_and_cache(
        &mut self,
        reference: ju4,
        index: ju2,
        class_ptr: *const class_file::ClassFile,
        class_name: &str,
        field_name: &str,
        field_type: &str,
    ) -> Option<class_file::ResolvedFieldEntry> {
        // JVMS §5.4.3.2 field resolution: the field may be declared in a
        // superclass of the symbolic class (BlockStateBase.owner is
        // StateHolder.owner); the layout is keyed by the declaring class.
        let resolved = vm!(self, class_loader)
            .get_field_by_name_with_index(class_name, field_name, field_type, 0).ok();
        let declaring: &str = resolved.as_ref().map(|(dc, _, _)| dc.as_str()).unwrap_or(class_name);
        let field = {
            let inst = vm!(self, heap).get_obj_view(reference).ok()?;
            if inst.get_classname() != declaring {
                inst.layout().find_field(declaring, field_name)
            } else {
                inst.layout().find_field_by_name(field_name)
            }
        }?;
        let entry = class_file::ResolvedFieldEntry {
            field,
            tos_state: class_file::TosState::from_descriptor(field_type),
            is_volatile: resolved.as_ref().is_some_and(|(_, fi, _)| (fi.get_access_flags() & 0x0040) != 0),
        };
        if !class_ptr.is_null() {
            let class_mut = unsafe { &mut *(class_ptr as *mut class_file::ClassFile) };
            if (index as usize) < class_mut.resolved_fields.len() {
                class_mut.resolved_fields.cell(index as usize).set(entry);
            }
        }
        Some(entry)
    }

    /// The cached entry of the current method's field reference `index`.
    fn cached_field_entry(&self, index: ju2) -> Option<class_file::ResolvedFieldEntry> {
        let class_ptr = self.frames.last()?.class_ptr;
        if class_ptr.is_null() { return None; }
        unsafe { &*class_ptr }.resolved_fields.get(index as usize)?.get()
    }

    pub(crate) fn exec_getfield(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_instruction().is_break() { return None; }
        if let Err(e) = self.getfield() {
            let exc = self.report_to_exception(&e);
            self.pending_exception = Some(exc.0);
        }
        None
    }

    fn getfield(&mut self) -> Result<()> {
        let index = self.get_current_frame_mut().unwrap().read_ju2()?;
        let obj_ref = self.pop_stack()?.as_ref();
        if obj_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return Ok(());
        }
        if let Some(entry) = self.cached_field_entry(index) {
            // SAFETY: the verifier guarantees the receiver has the resolved field.
            return self.push_slot_by_tos(unsafe { entry.load(obj_ref) }, entry.tos_state);
        }

        let (curr_class_name, class_ptr) = {
            let f = self.frames.last().unwrap();
            (unsafe { &*(f.get_classname() as *const str) }, f.class_ptr)
        };
        let (class_name, field_name, field_type) = vm!(self, class_loader)
            .resolve_field_ref(curr_class_name, index)?;
        match self.resolve_field_and_cache(obj_ref, index, class_ptr, &class_name, &field_name, &field_type) {
            // SAFETY: found in the receiver's layout.
            Some(entry) => self.push_slot_by_tos(unsafe { entry.load(obj_ref) }, entry.tos_state),
            None => {
                let value = vm!(self, heap).get_obj_view(obj_ref)?.get_field(&field_name)?;
                self.push_slot_by_desc(value, &field_type)
            }
        }
    }

    pub(crate) fn exec_putfield(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_instruction().is_break() { return None; }
        if let Err(e) = self.putfield() {
            let exc = self.report_to_exception(&e);
            self.pending_exception = Some(exc.0);
        }
        None
    }

    fn putfield(&mut self) -> Result<()> {
        let index = self.get_current_frame_mut().unwrap().read_ju2()?;
        if let Some(entry) = self.cached_field_entry(index) {
            let value = self.pop_slot_by_tos(entry.tos_state)?;
            let reference = self.pop_stack()?.as_ref();
            if reference == 0 {
                self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
                return Ok(());
            }
            // SAFETY: the verifier guarantees the receiver has the resolved field.
            unsafe { entry.store(reference, value); }
            return Ok(());
        }

        let (curr_class_name, class_ptr) = {
            let f = self.frames.last().unwrap();
            (unsafe { &*(f.get_classname() as *const str) }, f.class_ptr)
        };
        let (class_name, field_name, field_type) = vm!(self, class_loader)
            .resolve_field_ref(curr_class_name, index)?;
        let value = self.pop_slot_by_desc(&field_type)?;
        let reference = self.pop_stack()?.as_ref();
        if reference == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return Ok(());
        }
        match self.resolve_field_and_cache(reference, index, class_ptr, &class_name, &field_name, &field_type) {
            // SAFETY: found in the receiver's layout.
            Some(entry) => { unsafe { entry.store(reference, value); } Ok(()) }
            None => vm!(self, heap).get_obj_view(reference)?.put_field(&field_name, value),
        }
    }

    /// vtable_slot sentinel for a statically-bound PRIVATE method IC entry:
    /// dispatch goes directly to cached_code / declaring_class, NEVER through
    /// the receiver's vtable (JVMS §5.4.6 — private methods don't select).
    pub(crate) const PRIVATE_DIRECT_SLOT: i32 = -2;

    /// vtable_slot sentinel for a call site linked to the signature-polymorphic
    /// MethodHandle.invokeBasic intrinsic (HotSpot: LinkResolver::
    /// lookup_polymorphic_method links the CP cache entry to the _invokeBasic
    /// adapter once; each call then jumps to the method-handle entry).
    /// `method_desc` is the call-site descriptor, `arg_count` its slot count.
    pub(crate) const INVOKE_BASIC_SLOT: i32 = -3;
    /// Linked invokehandle call site — VarHandle access mode or MethodHandle
    /// invoke/invokeExact (HotSpot invokehandle: the
    /// CP-cache entry holds the adapter, resolved_references the appendix).
    pub(crate) const INVOKEHANDLE_SLOT: i32 = -4;

    /// IC-populate for a private (statically bound) invokevirtual target.
    /// Mirrors HotSpot's ConstantPoolCache direct_call entry. `implementor`, for a method of an
    /// interface: a class that implements it, and the interface.
    fn private_ic_populate(
        &mut self,
        caller_class_ptr: *const class_file::ClassFile,
        cp_index: u16,
        declaring_class: &Arc<str>,
        method_name: &Arc<str>,
        method_type: &Arc<str>,
        arg_count: usize,
        is_native: bool,
        implementor: Option<(*const class_file::ClassFile, &class_file::ClassFile)>,
    ) {
        let caller = unsafe { &mut *(caller_class_ptr as *mut class_file::ClassFile) };
        if (cp_index as usize) >= caller.resolved_virtuals.len() {
            return;
        }
        let cached_code = if !is_native {
            vm!(self, class_loader).linked_code(declaring_class, method_name, method_type)
        } else {
            None
        };
        caller.resolved_virtuals.cell(cp_index as usize).set(
            class_file::ResolvedVirtual {
                declaring_class: declaring_class.clone(),
                method_name: method_name.clone(),
                method_desc: method_type.clone(),
                arg_count,
                is_native,
                vtable_slot: Self::PRIVATE_DIRECT_SLOT,
                receiver_klass: implementor.map_or(0, |(class, _)| class as u64),
                linked_method: 0,
                cached_code,
                intrinsic: false,
                mono_fast: false,
                itable: implementor.map(|(_, interface)| class_file::ItableRef { iface: interface, index: 0 }),
                native_link: crate::native::native_args::NativeLink::new(),
            });
    }


    fn virtual_ic_populate(
        &mut self,
        caller_class_ptr: *const class_file::ClassFile,
        cp_index: u16,
        receiver_class: &str,
        method_name: &Arc<str>,
        method_type: &Arc<str>,
        arg_count: usize,
        is_native: bool,
        itable: Option<class_file::ItableRef>,
    ) {
        if let Ok(receiver_class_file) = vm!(self, class_loader).get(receiver_class) {
            let receiver_klass = receiver_class_file as *const _ as u64;
            if let Ok(vtable_slot) =
                vm!(self, class_loader)
                    .resolve_vtable_slot(receiver_class, method_name, method_type)
            {
                let caller = unsafe { &mut *(caller_class_ptr as *mut class_file::ClassFile) };
                if (cp_index as usize) < caller.resolved_virtuals.len() {
                    let cached_code = if !is_native {
                        vm!(self, class_loader).linked_code(receiver_class, method_name, method_type)
                    } else {
                        None
                    };
                    caller.resolved_virtuals.cell(cp_index as usize).set(
                        class_file::ResolvedVirtual {
                            declaring_class: vm!(self, class_loader).intern(receiver_class),
                            // Interned like the vtable entries (HotSpot Symbol*),
                            // so the dispatch guard is an identity compare.
                            method_name: vm!(self, class_loader).intern(method_name),
                            method_desc: vm!(self, class_loader).intern(method_type),
                            arg_count,
                            is_native,
                            vtable_slot,
                            receiver_klass,
                            linked_method: 0,
                            intrinsic: cached_code.is_none_or(|c| c.may_be_intrinsic),
                            mono_fast: receiver_klass != 0 && vtable_slot >= 0 && !is_native && cached_code.is_some()
                                && !cached_code.is_none_or(|c| c.may_be_intrinsic),
                            itable,
                            cached_code,
                            native_link: crate::native::native_args::NativeLink::new(),
                        });
                }
            }
        }
    }

    #[inline(always)]
    pub(crate) fn virtual_ic_dispatch(
        &mut self,
        caller_class_ptr: *const class_file::ClassFile,
        cp_index: u16,
    ) -> Result<Option<()>> {
        // Read resolved entry through raw pointer (ClassFile is pinned)
        let resolved: *const class_file::ResolvedVirtual = {
            let caller = unsafe { &*caller_class_ptr };
            match caller.resolved_virtuals.get(cp_index as usize).and_then(|ao| ao.get()) {
                Some(r) => r as *const _,
                _ => return Ok(None),
            }
        };
        let r = unsafe { &*resolved };
        if r.vtable_slot == Self::INVOKE_BASIC_SLOT {
            self.invoke_basic_intrinsic(r.arg_count)?;
            return Ok(Some(()));
        }
        if r.vtable_slot == Self::INVOKEHANDLE_SLOT {
            let caller = unsafe { &*caller_class_ptr };
            let appendix = match caller.resolved_references.get(cp_index as usize).and_then(|c| c.get()) {
                Some(&a) => a,
                None => return Ok(None),
            };
            self.invokehandle_enter(r.linked_method, appendix, &r.method_desc)?;
            return Ok(Some(()));
        }
        // PRIVATE_DIRECT: statically-bound private method (JVMS §5.4.6) —
        // dispatch straight to the cached declaring-class method, no
        // receiver-type selection (private never overrides). Null-check the
        // receiver (invokevirtual still NPEs on null), then push directly.
        if r.vtable_slot == Self::PRIVATE_DIRECT_SLOT {
            let frame = match self.frames.last() {
                Some(f) => f,
                None => return Ok(None),
            };
            let stack_len = frame.stack_len();
            if stack_len <= r.arg_count {
                return Ok(None);
            }
            let receiver_pos = frame.stack_start + stack_len - r.arg_count - 1;
            if self.arena.buf()[receiver_pos].as_ref() == 0 {
                return Ok(None); // cold path throws the NPE
            }
            if let Some(checked) = r.itable {
                // SAFETY: classes stay as long as the VM.
                let interface = unsafe { &*checked.iface };
                let receiver_class = vm!(self, heap).obj_klass(self.arena.buf()[receiver_pos].as_ref());
                if !self.klass_is_subtype_of(receiver_class, interface)? { return Ok(None); } // the cold path throws
            }
            if r.is_native {
                self.call_native_linked(&r.native_link, false, &r.declaring_class, &r.method_name, &r.method_desc)?;
                return Ok(Some(()));
            }
            if let Some(cached) = r.cached_code {
                self.pop_args_and_push_frame_cached(cached, r.arg_count)?;
                return Ok(Some(()));
            }
            self.pop_args_and_push_frame(&r.declaring_class, &r.method_name, &r.method_desc, r.arg_count, true)?;
            return Ok(Some(()));
        }
        if r.vtable_slot < 0 { return Ok(None); }

        // Check receiver klass matches (monomorphic IC guard)
        let frame = match self.frames.last() {
            Some(f) => f,
            None => return Ok(None),
        };
        let stack_len = frame.stack_len();
        if stack_len <= r.arg_count {
            return Ok(None);
        }
        let receiver_pos = frame.stack_start + stack_len - r.arg_count - 1;
        let receiver_ref = self.arena.buf()[receiver_pos].as_ref();
        if receiver_ref == 0 {
            return Ok(None);
        }
        let heap = vm!(self, heap);
        if !heap.is_valid_ref(receiver_ref) { return Ok(None); }
        let oop = heap.oop(receiver_ref);
        // The inline cache: the klass of the first receiver has its method here.
        if r.receiver_klass != 0 && oop.klass.0 as u64 == r.receiver_klass && !r.is_native && !r.intrinsic {
            if let Some(cached) = r.cached_code {
                self.pop_args_and_push_frame_cached(cached, r.arg_count)?;
                return Ok(Some(()));
            }
        }
        // An array klass has java.lang.Object's vtable.
        let Some(klass) = oop.klass.get() else { return Ok(None) };
        let entry = match r.itable {
            // The itable stub: find the interface, then index the method. None: not
            // implemented, and the slow path throws or finds a default method.
            Some(interface) => klass.itable_slot(interface).and_then(|slot| klass.vtable.get(slot)),
            // vtable_call: a method has the same slot in all subclasses. The receiver of a
            // call through an interface can be of an unrelated class, with another layout.
            None => {
                #[inline(always)]
                fn same(a: &Arc<str>, b: &Arc<str>) -> bool { Arc::ptr_eq(a, b) || **a == **b }
                let is_it = |e: &&class_file::VTableEntry| same(e.name_symbol(), &r.method_name) && same(e.descriptor_symbol(), &r.method_desc);
                klass.vtable.get(r.vtable_slot as usize).filter(is_it).or_else(|| klass.vtable.iter().find(is_it))
            }
        };
        let Some(entry) = entry else { return Ok(None) };
        // SAFETY: methods and classes stay as long as the VM.
        let method = unsafe { &*entry.0 };
        let (name, descriptor) = (method.get_name(), method.get_descriptor());
        if method.is_native() {
            self.call_native_linked(&method.native_link, false, unsafe { &*method.holder() }.get_name(), name, descriptor)?;
        } else if let Some(code) = method.linked_code() {
            if code.may_be_intrinsic && self.try_virtual_intrinsic(&code.method_class, name, descriptor)?.is_some() { return Ok(Some(())); }
            self.pop_args_and_push_frame_cached(code, r.arg_count)?;
        } else if method.is_abstract() {
            return Err(self.abstract_method_error(method, None, Some(klass)));
        } else {
            // Without code: resolved from the receiver's class.
            let class = klass.get_name_arc().clone();
            self.pop_args_and_push_frame(&class, name, descriptor, r.arg_count, true)?;
        }
        Ok(Some(()))
    }

}
