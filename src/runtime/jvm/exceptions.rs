use super::*;

impl JavaThread {
    /// Call a Java constructor on an allocated object. Like HotSpot's JNU_NewObjectByName.
    /// If the constructor fails (e.g. triggers another exception), silently ignores — the
    /// object still exists on the heap with default field values.
    pub(crate) fn call_init(&mut self, obj_ref: ju4, class: &str, sig: &str, args: &[types::Slot]) {
        let mut full_args = Vec::with_capacity(1 + args.len());
        full_args.push(types::Slot::obj_ref(obj_ref));
        full_args.extend_from_slice(args);
        let _ = self.call_and_resolve_method(class, "<init>", sig, &full_args);
    }

    /// Allocate a Java exception and call its (String)V constructor.
    pub(crate) fn throw_exception_msg(&mut self, class: &str, msg: &str) -> errors::PendingException {
        let r = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), class)
            .or_else(|_| vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), "java/lang/Error"))
            .unwrap_or(0);
        if r != 0 {
            if let Ok(msg_ref) = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), msg) {
                self.call_init(r, class, "(Ljava/lang/String;)V", &[types::Slot::obj_ref(msg_ref)]);
            }
        }
        errors::PendingException(r)
    }

    /// HotSpot `Exceptions::wrap_dynamic_exception` (JVMS §6.5 invokedynamic,
    /// "Linking Exceptions"): a throwable raised while running a call site's
    /// bootstrap method passes through unchanged if it is an `Error` (including
    /// BootstrapMethodError itself); anything else is wrapped as
    /// `new BootstrapMethodError(cause)` (THROW_CAUSE → the (Throwable)V ctor).
    pub(crate) fn wrap_dynamic_exception(&mut self, exc: ju4) -> ju4 {
        let thrown_class = vm!(self, heap).get_obj_view(exc)
            .map(|o| o.get_classname().to_string())
            .unwrap_or_default();
        let is_error = !thrown_class.is_empty()
            && types::is_subtype(vm_mut!(self, class_loader), "java/lang/Error", &thrown_class)
                .unwrap_or(false);
        if is_error {
            return exc;
        }
        const BME: &str = "java/lang/BootstrapMethodError";
        let exc_root = self.gc_root(exc);
        let Ok(bme) = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), BME) else {
            return exc_root.get();
        };
        let bme_root = self.gc_root(bme);
        let cause = exc_root.get();
        self.call_init(bme, BME, "(Ljava/lang/Throwable;)V", &[types::Slot::obj_ref(cause)]);
        bme_root.get()
    }

    /// Exceptions::new_exception: `klass->initialize`. Without its class initialized the
    /// exception is thrown anyway.
    pub(super) fn init_exception_class(&mut self, class: &str) {
        // For an erroneous class this would make a NoClassDefFoundError: without end if it
        // is that class.
        if !vm!(self, erroneous_classes).contains(class) { let _ = self.init_class(class); }
    }

    /// Allocate exception WITHOUT calling constructor. Used by report_to_exception
    /// where frame state is dirty (mid-error-handling). Like HotSpot's pre-allocated
    /// exceptions. We still capture the backtrace inline (HotSpot's
    /// `Throwable::fill_in_stack_trace()` runs even for fast-path/preallocated
    /// exceptions) so user code's `e.printStackTrace()` produces frames instead
    /// of just the type+message line.
    pub(crate) fn alloc_exception(&mut self, class: &str) -> errors::PendingException {
        self.init_exception_class(class);
        match vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), class) {
            Ok(r) => {
                self.populate_backtrace(r);
                // As its fillInStackTrace does: the message is made from this backtrace.
                if class == "java/lang/NullPointerException" {
                    let _ = vm!(self, heap).get_obj_view(r).and_then(|e| e.put(&types::NPE_MESSAGE_STATE, types::Slot::int(1)));
                }
                errors::PendingException(r)
            }
            Err(_) => self.alloc_exception_msg("java/lang/Error", class),
        }
    }

    /// Allocate exception with detailMessage WITHOUT calling constructor.
    /// Backtrace populated inline (see alloc_exception).
    pub(crate) fn alloc_exception_msg(&mut self, class: &str, msg: &str) -> errors::PendingException {
        self.init_exception_class(class);
        let r = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), class)
            .or_else(|_| vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), "java/lang/Error"))
            .unwrap_or(0);
        if r != 0 {
            if let Ok(msg_ref) = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), msg) {
                let _ = vm!(self, heap).get_obj_view(r).and_then(|obj| {
                    obj.put(&types::THROWABLE_MESSAGE, types::Slot::obj_ref(msg_ref))
                });
            }
            self.populate_backtrace(r);
        }
        errors::PendingException(r)
    }

    /// throwUnixException of UnixNativeDispatcher.c
    pub(crate) fn throw_unix(&mut self, errno: i32) -> color_eyre::eyre::Result<types::Slot> {
        Err(self.alloc_exception_int("sun/nio/fs/UnixException", crate::utils::errno_for_java(errno)).into())
    }

    /// Allocate exception with int field (e.g. errno) WITHOUT calling constructor.
    /// Backtrace populated inline (see alloc_exception).
    pub(crate) fn alloc_exception_int(&mut self, class: &str, val: i32) -> errors::PendingException {
        self.init_exception_class(class);
        let r = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), class)
            .or_else(|_| vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), "java/lang/Error"))
            .unwrap_or(0);
        if r != 0 {
            let _ = vm!(self, heap).get_obj_view(r).and_then(|obj| {
                obj.put_field("errno", types::Slot::int(val))
            });
            self.populate_backtrace(r);
        }
        errors::PendingException(r)
    }

    pub(crate) fn handle_java_exception(
        &mut self,
        exec_ref: ju4,
        stop_at: usize,
    ) -> Result<Option<types::Slot>> {
        let mut exc = exec_ref;
        let mut ex_klass = self.klass_with_supers(exc)?;
        while !self.frames.is_empty() && self.frames.len() >= stop_at {
            let frame = self.get_current_frame()?;
            let method = frame.method_ptr();
            // frame.pc is one past the throwing bci.
            let mut bci = frame.get_pc() as ju2;
            let code = if method.is_null() { None } else { unsafe { &*method }.get_code() };
            while let (Some(code), true) = (code, bci > 0) {
                // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
                match self.exception_handler_for(unsafe { &*method }, code, bci - 1, unsafe { &*ex_klass }, &mut exc) {
                    Ok(Some(handler_pc)) => {
                        // JVMS §6.5 (athrow): the handler's operand stack holds
                        // only the exception.
                        let frame = self.get_current_frame_mut()?;
                        frame.stack_top = frame.stack_start;
                        self.push_stack(types::Slot::obj_ref(exc))?;
                        self.jump_to(handler_pc as usize)?;
                        return Ok(Some(types::Slot::obj_ref(exc)));
                    }
                    Ok(None) => break,
                    // InterpreterRuntime::exception_handler_for_exception: the
                    // error from resolving a catch type replaces the exception,
                    // and is thrown at that handler.
                    Err((handler_pc, e)) => {
                        exc = self.report_to_exception(&e).0;
                        ex_klass = self.klass_with_supers(exc)?;
                        bci = handler_pc + 1;
                    }
                }
            }
            self.pop_frame();
        }
        Ok(None)
    }

    /// `Code::exception_handler_for` in a method that has thrown `exception`. Loading a catch type runs
    /// Java code, which can move that.
    pub(crate) fn exception_handler_for(
        &mut self, method: &crate::class_loader::methods::MethodInfo, code: &crate::class_loader::attributes::Code, bci: ju2,
        class: &crate::class_loader::class_file::ClassFile, exception: &mut ju4,
    ) -> std::result::Result<Option<ju2>, (ju2, color_eyre::Report)> {
        let root = self.gc_root(*exception);
        // SAFETY: the holder outlives its method.
        let holder = unsafe { &*method.holder() };
        let found = code.exception_handler_for(&mut |name| {
            let name = self.resolve_class_for(holder, name)?;
            Ok(vm!(self, class_loader).get(&name)? as *const _)
        }, bci, class);
        *exception = root.get();
        found
    }

    /// The class of `obj_ref`, its supers built for is_subtype_of.
    pub(crate) fn klass_with_supers(&mut self, obj_ref: ju4) -> Result<*const crate::class_loader::class_file::ClassFile> {
        let k = vm!(self, heap).get_obj_view(obj_ref)?.klass() as *const crate::class_loader::class_file::ClassFile;
        // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
        let class = unsafe { &*k };
        if class.super_depth_if_built().is_none() {
            vm!(self, class_loader).build_supers(class.get_name())?;
        }
        Ok(k)
    }

    pub(crate) fn exec_athrow(&mut self) {
        let exec_ref = match self.pop_stack() {
            Ok(s) => s.as_ref(),
            Err(_) => return,
        };
        if exec_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }

        debug!(
            "ATHROW ref={} class={}",
            exec_ref,
            vm!(self, heap).get_obj_view(exec_ref)
                .map(|o| o.get_classname().to_string())
                .unwrap_or_default()
        );

        self.pending_exception = Some(exec_ref);
    }
}
