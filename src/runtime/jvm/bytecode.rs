use super::*;
use crate::class_loader::class_file::ResolvedStaticEntry;

impl JavaThread {
    // https://docs.oracle.com/javase/specs/jvms/se17/html/jvms-6.html#jvms-6.5.ldc
    pub(crate) fn exec_ldc(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_ldc().is_break() { return None; }
        let value: types::Slot = {
            let index = match self.get_current_frame_mut() {
                Ok(f) => match f.read_ju1() {
                    Ok(v) => v as ju2,
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                },
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            };

            // fast_aldc: already-resolved reference constant.
            if let Some(r) = self.get_current_class().ok().and_then(|c| c.ldc_resolved_reference(index as usize)) {
                match self.push_stack(types::Slot::obj_ref(r)) {
                    Ok(_) => {},
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); }
                };
                return None;
            }
            // Fast path for Integer/Float — no clone needed
            {
                let current_class = match self.get_current_class() {
                    Ok(v) => v,
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                };
                let item = match current_class.resolve_index(index) {
                    Ok(v) => v,
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                };
                match item.get_info() {
                    constant_pool::CpInfoInfoEnum::Integer(int) => {
                        let v = types::Slot::int(int.int());
                        match self.push_stack(v) {
                            Ok(_) => {},
                            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                        };
                        return None;
                    }
                    constant_pool::CpInfoInfoEnum::Float(fl) => {
                        let v = types::Slot::float(fl.float());
                        match self.push_stack(v) {
                            Ok(_) => {},
                            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                        };
                        return None;
                    }
                    _ => {}
                }
            }

            // Slow path: clone for String/Class which need further resolution
            let info = {
                let current_class = match self.get_current_class() {
                    Ok(v) => v,
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                };
                let item = match current_class.resolve_index(index) {
                    Ok(v) => v,
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                };
                item.get_info().clone()
            };

            match info {
                constant_pool::CpInfoInfoEnum::Integer(int) => types::Slot::int(int.int()),
                constant_pool::CpInfoInfoEnum::Float(fl) => types::Slot::float(fl.float()),
                constant_pool::CpInfoInfoEnum::String(st) => {
                    // Resolve as raw UTF-16 so lone surrogates in the literal are
                    // preserved (a Rust String would collapse them to U+FFFD;
                    // Mauve Pattern.UnicodeSimpleCategory's \p{Cs} test relies on
                    // a lone-surrogate String literal).
                    let units = match self.get_current_class() {
                        Ok(c) => match c.resolve_name_utf16(st.get_string_index()) {
                            Ok(v) => v,
                            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                        },
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    };

                    let obj_ref = match vm!(self, heap).alloc_string_utf16(vm_mut!(self, class_loader), &units) {
                        Ok(v) => v,
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    };
                    // Cache in resolved_references (like HotSpot's set_resolved_reference_at)
                    let class_ptr = self.frames.last().unwrap().class_ptr;
                    if !class_ptr.is_null() {
                        let class_mut = unsafe { &mut *(class_ptr as *mut crate::class_loader::class_file::ClassFile) };
                        if (index as usize) < class_mut.resolved_references.len() {
                            class_mut.set_resolved_reference(index as usize, obj_ref);
                        }
                    }
                    types::Slot::obj_ref(obj_ref)
                }
                constant_pool::CpInfoInfoEnum::Long(_)
                | constant_pool::CpInfoInfoEnum::Double(_) => {
                    let e = eyre!("long/double not allowed in LDC");
                    let exc = self.report_to_exception(&e);
                    self.pending_exception = Some(exc.0);
                    return None;
                }
                constant_pool::CpInfoInfoEnum::Class(_) => {
                    let class_name = match self.get_current_class() {
                        Ok(c) => match c.resolve_class_name(index) {
                            Ok(v) => v,
                            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                        },
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    };

                    match vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), &class_name) {
                        Ok(v) => types::Slot::obj_ref(v),
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    }
                }
                constant_pool::CpInfoInfoEnum::MethodType(_)
                | constant_pool::CpInfoInfoEnum::MethodHandle(_)
                | constant_pool::CpInfoInfoEnum::Dynamic(_) => match self.ldc_resolve_linked_constant(index) {
                    Ok(v) => v,
                    Err(e) => {
                        if let Some(p) = e.downcast_ref::<crate::runtime::errors::PendingException>() { self.pending_exception = Some(p.0); return None; }
                        let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None;
                    }
                },
                _ => notimpl!(format!("ldc not implemented: {}", info)),
            }
        };

        match self.push_stack(value) {
            Ok(_) => {},
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        None
    }

    /// ldc / ldc_w / ldc2_w of a constant that needs linkage
    /// (ConstantPool::resolve_constant_at_impl): CONSTANT_MethodType and
    /// CONSTANT_MethodHandle (resolved once, then served from
    /// resolved_references) and CONSTANT_Dynamic (BSM-computed, unboxed for a
    /// primitive type). Returns the operand-stack value.
    pub(crate) fn ldc_resolve_linked_constant(&mut self, index: ju2) -> Result<types::Slot> {
        let class: *const crate::class_loader::class_file::ClassFile = self.get_current_class()?;
        // SAFETY: Box-pinned ClassFile.
        let class = unsafe { &*class };
        if let Some(r) = class.ldc_resolved_reference(index as usize) {
            return Ok(types::Slot::obj_ref(r));
        }
        let classname: &str = unsafe { &*(class.get_name() as *const str) };
        let is_dynamic = class.constant_pool.tags[index as usize] == 17;
        if is_dynamic {
            return self.resolve_dynamic_constant_value(classname, index);
        }
        let value = self.resolve_bootstrap_argument(classname, index)?.as_ref();
        class.set_resolved_reference(index as usize, value);
        Ok(types::Slot::obj_ref(*class.resolved_references.get(index as usize).and_then(|c| c.get()).unwrap_or(&value)))
    }

    /// ldc2_w of a CONSTANT_Dynamic whose type is J or D (the hot arm serves
    /// CONSTANT_Long/Double from the pool's values and sends tag 17 here). The pc
    /// points at the opcode; consumes its 2-byte index and pushes the value.
    pub(crate) fn cold_ldc2w_dynamic(&mut self, pc: usize) {
        let frame = self.frames.last_mut().unwrap();
        frame.last_opcode_pc = pc;
        let index = match frame.read_ju2() {
            Ok(v) => v,
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return; }
        };
        let value = match self.ldc_resolve_linked_constant(index) {
            Ok(v) => v,
            Err(e) => {
                if let Some(p) = e.downcast_ref::<crate::runtime::errors::PendingException>() { self.pending_exception = Some(p.0); return; }
                let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return;
            }
        };
        if let Err(e) = self.push_stack_cat2(value) {
            let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0);
        }
    }

    pub(crate) fn exec_ldcw(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_instruction().is_break() { return None; }
        let index = match self.get_current_frame_mut() {
            Ok(f) => match f.read_ju2() {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            },
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };
        // fast_aldc: already-resolved reference constant.
        if let Some(r) = self.get_current_class().ok().and_then(|c| c.ldc_resolved_reference(index as usize)) {
            if let Err(e) = self.push_stack(types::Slot::obj_ref(r)) {
                let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0);
            }
            return None;
        }
        let value: types::Slot = {
            let info = {
                let current_class = match self.get_current_class() {
                    Ok(v) => v,
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                };
                let item = match current_class.resolve_index(index) {
                    Ok(v) => v,
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                };
                item.get_info().clone()
            };

            match info {
                constant_pool::CpInfoInfoEnum::Integer(int) => types::Slot::int(int.int()),
                constant_pool::CpInfoInfoEnum::Float(fl) => types::Slot::float(fl.float()),
                constant_pool::CpInfoInfoEnum::String(st) => {
                    // Resolve as raw UTF-16 so lone surrogates in the literal are
                    // preserved (a Rust String would collapse them to U+FFFD;
                    // Mauve Pattern.UnicodeSimpleCategory's \p{Cs} test relies on
                    // a lone-surrogate String literal).
                    let units = match self.get_current_class() {
                        Ok(c) => match c.resolve_name_utf16(st.get_string_index()) {
                            Ok(v) => v,
                            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                        },
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    };

                    let obj_ref = match vm!(self, heap).alloc_string_utf16(vm_mut!(self, class_loader), &units) {
                        Ok(v) => v,
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    };
                    let class_ptr = self.frames.last().unwrap().class_ptr;
                    if !class_ptr.is_null() {
                        let class_mut = unsafe { &mut *(class_ptr as *mut crate::class_loader::class_file::ClassFile) };
                        if (index as usize) < class_mut.resolved_references.len() {
                            class_mut.set_resolved_reference(index as usize, obj_ref);
                        }
                    }
                    types::Slot::obj_ref(obj_ref)
                }
                constant_pool::CpInfoInfoEnum::Long(_)
                | constant_pool::CpInfoInfoEnum::Double(_) => {
                    let e = eyre!("long/double not implemented in LDCW");
                    let exc = self.report_to_exception(&e);
                    self.pending_exception = Some(exc.0);
                    return None;
                }
                constant_pool::CpInfoInfoEnum::Class(_) => {
                    let class_name = match self.get_current_class() {
                        Ok(c) => match c.resolve_class_name(index) {
                            Ok(v) => v,
                            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                        },
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    };

                    match vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), &class_name) {
                        Ok(v) => types::Slot::obj_ref(v),
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    }
                }
                constant_pool::CpInfoInfoEnum::MethodType(_)
                | constant_pool::CpInfoInfoEnum::MethodHandle(_)
                | constant_pool::CpInfoInfoEnum::Dynamic(_) => match self.ldc_resolve_linked_constant(index) {
                    Ok(v) => v,
                    Err(e) => {
                        if let Some(p) = e.downcast_ref::<crate::runtime::errors::PendingException>() { self.pending_exception = Some(p.0); return None; }
                        let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None;
                    }
                },
                _ => notimpl!(format!("ldc not implemented: {}", info)),
            }
        };

        match self.push_stack(value) {
            Ok(_) => {},
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        None
    }

    /// Static half of InterpreterRuntime::resolve_get_put: find the class that
    /// declares the field, initialize it, and record the entry that getstatic
    /// and putstatic at this constant-pool index share.
    fn resolve_static_field(
        &mut self, cp_index: ju2, class_name: &str, field_name: &str, field_type: &str,
    ) -> Result<ResolvedStaticEntry> {
        let caller = self.frames.last().unwrap().class_ptr;
        let declaring = match vm!(self, class_loader).find_static_field_declaring_class(class_name, field_name) {
            Ok(name) => name,
            Err(_) => {
                // Failing to load the class is that error, not a missing field.
                vm!(self, class_loader).get(class_name)?;
                let msg = format!("Class {} does not have member field '{} {}'",
                    class_name.replace('/', "."), external_type_name(field_type), field_name);
                return Err(eyre!(self.alloc_exception_msg("java/lang/NoSuchFieldError", &msg)));
            }
        };
        self.init_class(&declaring)?;

        let holder = vm!(self, class_loader).get(&declaring)?;
        let index = holder.static_field_index(field_name)
            .ok_or_else(|| eyre!("static field {}.{} has no storage", declaring, field_name))?;
        let is_volatile = holder.get_fields().iter()
            .any(|f| f.is_static() && f.get_name() == field_name && f.get_access_flags() & 0x0040 != 0);
        let entry = ResolvedStaticEntry {
            holder: holder as *const _,
            index: index as ju2,
            tos_state: crate::class_loader::class_file::TosState::from_descriptor(field_type),
            is_volatile,
        };
        // Not while this thread is still running <clinit>: another thread using
        // the entry wouldn't wait for the class to be initialized.
        if holder.is_fully_initialized() && !caller.is_null() {
            // SAFETY: Box-pinned klass of the running frame.
            let statics = unsafe { &(*caller).resolved_statics };
            if (cp_index as usize) < statics.len() { statics.cell(cp_index as usize).set(entry); }
        }
        Ok(entry)
    }

    pub(crate) fn exec_getstatic(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_instruction().is_break() { return None; }
        if let Err(e) = self.getstatic() {
            let exc = self.report_to_exception(&e);
            self.pending_exception = Some(exc.0);
        }
        None
    }

    fn getstatic(&mut self) -> Result<()> {
        let index = self.get_current_frame_mut()?.read_ju2()?;
        let class_ptr = self.frames.last().unwrap().class_ptr;
        if !class_ptr.is_null() {
            // SAFETY: Box-pinned klass of the running frame.
            if let Some(e) = unsafe { &(*class_ptr).resolved_statics }.get(index as usize).and_then(|c| c.get()) {
                return self.push_slot_by_tos(e.load(), e.tos_state);
            }
        }
        let caller: &str = unsafe { &*(self.frames.last().unwrap().get_classname() as *const str) };
        let (class_name, field_name, field_type) = vm!(self, class_loader).resolve_field_ref(caller, index)?;
        let entry = self.resolve_static_field(index, &class_name, &field_name, &field_type)?;
        self.push_slot_by_tos(entry.load(), entry.tos_state)
    }

    pub(crate) fn exec_putstatic(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_instruction().is_break() { return None; }
        if let Err(e) = self.putstatic() {
            let exc = self.report_to_exception(&e);
            self.pending_exception = Some(exc.0);
        }
        None
    }

    fn putstatic(&mut self) -> Result<()> {
        let index = self.get_current_frame_mut()?.read_ju2()?;
        let caller: &str = unsafe { &*(self.frames.last().unwrap().get_classname() as *const str) };
        let (class_name, field_name, field_type) = vm!(self, class_loader).resolve_field_ref(caller, index)?;

        // Pop the value before resolving. The pc is already past the putstatic,
        // so the frame's oop map no longer has the value, and resolving can run
        // <clinit>, which can collect: a reference is held in a root meanwhile.
        #[allow(unused_mut)]
        let mut value = self.pop_slot_by_desc(&field_type)?;
        let root = (matches!(field_type.as_bytes().first(), Some(b'L' | b'[')) && value.as_ref() != 0)
            .then(|| self.gc_root(value.as_ref()));
        let entry = self.resolve_static_field(index, &class_name, &field_name, &field_type)?;
        if let Some(root) = &root {
            value = types::Slot::obj_ref(root.get());
        }

        if &*class_name == "jdk/internal/misc/UnsafeConstants" {
            match &*field_name {
                // 64-bit
                "ADDRESS_SIZE0" => value = types::Slot::int(8),
                "PAGE_SIZE" => value = types::Slot::int(4096),
                "BIG_ENDIAN" => value = types::Slot::int(0),
                _ => {}
            }
        }
        entry.store(value);
        Ok(())
    }

    /// InstanceKlass::check_valid_for_instantiation, and the same for arrays. `error`: throws Errors
    /// as `new` does, and not Exceptions.
    pub(crate) fn check_valid_for_instantiation(&mut self, class: &class_file::ClassFile, error: bool) -> Result<()> {
        let refusal = if class.is_interface() || class.is_abstract_class() || class.is_array_klass {
            if error { "java/lang/InstantiationError" } else { "java/lang/InstantiationException" }
        } else if class.get_name() == "java/lang/Class" {
            if error { "java/lang/IllegalAccessError" } else { "java/lang/IllegalAccessException" }
        } else { return Ok(()) };
        Err(self.alloc_exception_msg(refusal, &class.external_name()).into())
    }

    pub(crate) fn exec_new(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_instruction().is_break() { return None; }
        let index = match self.get_current_frame_mut() {
            Ok(f) => match f.read_ju2() {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            },
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        // Fast path: resolved_klasses cache (like HotSpot's resolved_klass_at).
        // JVMS §6.5.new requires <clinit> to run before allocation. Other bytecodes, like
        // checkcast, resolve a class without initializing it.
        let caller_class_ptr = self.frames.last().unwrap().class_ptr;
        if !caller_class_ptr.is_null() {
            let caller = unsafe { &*caller_class_ptr };
            if let Some(target_ptr) = caller.resolved_klass(index as usize) {
                let class = unsafe { &*target_ptr }.initialized();
                if let Some((class, size)) = class.and_then(|c| Some((c, c.size_if_known()?))) {
                    if !self.ensure_heap_capacity(Self::bytes_of_slots(size)) {
                        return None;
                    }
                    let curr_ref = self.alloc_obj_fast(types::KlassPtr::from_ref(&class), size);

                    match self.push_stack(types::Slot::obj_ref(curr_ref)) {
                        Ok(_) => {},
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    };
                    return None;
                }
            }
        }

        let class_name = match self.get_current_class() {
            Ok(c) => match c.resolve_class_name(index) {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            },
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        // JVMS §6.5.new: if the class is not initialized, initialize it before allocating.
        if let Err(e) = self.class_named(&class_name).and_then(|class| self.check_valid_for_instantiation(class, true)).and_then(|()| self.init_class(&class_name)) {
            let exc = self.report_to_exception(&e);
            self.pending_exception = Some(exc.0);
            return None;
        }

        // First time — force cache population via full alloc_obj
        let class = match vm!(self, class_loader).get(&class_name) {
            Ok(v) => v,
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };
        if class.size_if_known().is_none() {
            let obj = match vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), &class_name) {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            };
            match self.push_stack(types::Slot::obj_ref(obj)) {
                Ok(_) => {},
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            };
            // Cache the resolved klass
            if !caller_class_ptr.is_null() {
                if let Ok(target) = vm!(self, class_loader).get(&class_name) {
                    unsafe { &*caller_class_ptr }.set_resolved_klass(index as usize, target as *const _);
                }
            }
            return None;
        }
        let size = class.size_if_known().unwrap();
        if !self.ensure_heap_capacity(Self::bytes_of_slots(size)) {
            return None;
        }
        // ensure_heap_capacity may have collected: re-fetch the (Box-pinned,
        // never-moving) ClassFile so no borrow spans the safepoint.
        let class = match vm!(self, class_loader).get(&class_name) {
            Ok(v) => v,
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };
        let klass = types::KlassPtr::from_ref(class);

        // Cache the resolved klass for next time
        if !caller_class_ptr.is_null() {
            unsafe { &*caller_class_ptr }.set_resolved_klass(index as usize, class as *const _);
        }

        let curr_ref = self.alloc_obj_fast(klass, size);

        match self.push_stack(types::Slot::obj_ref(curr_ref)) {
            Ok(_) => {},
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        None
    }

    pub(crate) fn exec_newarray(&mut self) -> Option<types::Slot> {
        let atype = match self.get_current_frame_mut() {
            Ok(f) => match f.read_ju1() {
                Ok(v) => v as ju2,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            },
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        use types::ElemType;
        let (class_name, elem) = match atype {
            4 => ("boolean", ElemType::Boolean),
            5 => ("char", ElemType::Char),
            6 => ("float", ElemType::Float),
            7 => ("double", ElemType::Double),
            8 => ("byte", ElemType::Byte),
            9 => ("short", ElemType::Short),
            10 => ("int", ElemType::Int),
            11 => ("long", ElemType::Long),
            _ => {
                let e = eyre!(format!("Array type not recognized {}", atype));
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        // Checks BEFORE popping the count (stack in entry state).
        if let Some(n) = self.peek_int_operand(0) {
            if !self.check_array_allocation_length(n) { return None; }
            if !self.ensure_heap_capacity(Self::bytes_of_slots(elem.array_slots(n as usize))) { return None; }
        }

        let size = match self.pop_ioperand() {
            Ok(v) => v,
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        // TLAB fast path: primitive-array klass is pre-resolved, no lock needed.
        {
            let klass = vm!(self, heap).resolve_array_klass_pub(class_name);
            if !klass.is_null() {
                let array_ref = self.tlab_alloc_array(klass, size as usize);
                match self.push_stack(types::Slot::obj_ref(array_ref)) {
                    Ok(_) => {},
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                };
                return None;
            }
        }

        let array_ref = match vm!(self, heap)
            .alloc_array_primitive(class_name, vec![], size as usize) {
            Ok(v) => v,
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        match self.push_stack(types::Slot::obj_ref(array_ref)) {
            Ok(_) => {},
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        None
    }

    pub(crate) fn exec_anewarray(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_instruction().is_break() { return None; }
        let (index, info) = {
            let index = match self.get_current_frame_mut() {
                Ok(f) => match f.read_ju2() {
                    Ok(v) => v as ju2,
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                },
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            };

            let current_class = match self.get_current_class() {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            };

            let item = match current_class.resolve_index(index) {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            };

            (index, item.get_info().clone())
        };

        // Checks BEFORE popping the count (stack in entry state).
        if let Some(n) = self.peek_int_operand(0) {
            if !self.check_array_allocation_length(n) { return None; }
            if !self.ensure_heap_capacity(Self::bytes_of_slots(types::ElemType::Ref.array_slots(n as usize))) { return None; }
        }

        let size = match self.pop_ioperand() {
            Ok(v) => v,
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        // TemplateTable::anewarray: resolved_klass_at(index)->array_klass(),
        // allocated in the TLAB, with no name lookup once the CP entry is resolved.
        {
            let caller_ptr = self.frames.last().map(|f| f.class_ptr).unwrap_or(std::ptr::null());
            let cached = if caller_ptr.is_null() { None } else {
                unsafe { &*caller_ptr }.resolved_klass(index as usize)
            };
            if let Some(elem_k) = cached {
                // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
                let ak = match vm!(self, class_loader).array_klass_of(unsafe { &*elem_k }) {
                    Ok(v) => v,
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                };
                let array_ref = self.tlab_alloc_array(types::KlassPtr::from_ref(unsafe { &*ak }), size as usize);
                if let Err(e) = self.push_stack(types::Slot::obj_ref(array_ref)) {
                    let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0);
                }
                return None;
            }
        }

        let class_name = match info {
            CpInfoInfoEnum::Class(_) => match self.get_current_class() {
                Ok(c) => match c.resolve_class_name(index) {
                    Ok(v) => v.clone(),
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                },
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            },
            CpInfoInfoEnum::Interfaceref(_) => {
                notimpl!()
            }
            _ => {
                let e = eyre!(format!(
                    "Array elements must be either Classes or Interfaces: {}",
                    info
                ));
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        let array_ref = match vm!(self, heap).alloc_array(&class_name, vec![], size as usize) {
            Ok(v) => v,
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };
        // Resolve the CP Class entry for next time (resolved_klasses holds
        // plain classes only; array element types keep this path).
        if !class_name.starts_with('[') {
            let caller_ptr = self.frames.last().map(|f| f.class_ptr).unwrap_or(std::ptr::null());
            if !caller_ptr.is_null() {
                if let Ok(target) = vm!(self, class_loader).get(&class_name) {
                    let target = target as *const crate::class_loader::class_file::ClassFile;
                    unsafe { &*caller_ptr }.set_resolved_klass(index as usize, target);
                }
            }
        }

        match self.push_stack(types::Slot::obj_ref(array_ref)) {
            Ok(_) => {},
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        None
    }

    /// Check the lengths of an array of arrays, and make room for the whole
    /// tree — one d0-array, d0 d1-arrays, … — stopping below a zero dimension
    /// (no sub-arrays are created under it). False: an exception is pending.
    fn reserve_multi_array(&mut self, class_name: &str, lengths: &[i32]) -> bool {
        if !self.check_multiarray_lengths(lengths.iter().copied()) { return false; }
        {
            // Element type of the arrays at dimension `level`.
            let elem_at = |level: usize| class_name.get(level..)
                .and_then(types::ElemType::of_array_name).unwrap_or(types::ElemType::Ref);
            let mut total: usize = 0;
            let mut count: usize = 1;
            for (level, &d) in lengths.iter().enumerate() {
                total = total.saturating_add(
                    count.saturating_mul(Self::bytes_of_slots(elem_at(level).array_slots(d as usize))));
                count = count.saturating_mul(d as usize);
                if count == 0 { break; }
            }
            if !self.ensure_heap_capacity(total) { return false; }
        }
        true
    }

    /// Runtime1::new_multi_array. 0 with an exception pending.
    #[cfg(jit)]
    pub(crate) fn new_multi_array(&mut self, class_name: &str, lengths: &[i32]) -> Result<ju4> {
        if !self.reserve_multi_array(class_name, lengths) { return Ok(0); }
        let lengths: Vec<usize> = lengths.iter().map(|&l| l as usize).collect();
        vm!(self, heap).alloc_multiarray(class_name, &lengths)
    }

    pub(crate) fn exec_multianewarray(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_instruction().is_break() { return None; }
        let (index, info) = {
            let index = match self.get_current_frame_mut() {
                Ok(f) => match f.read_ju2() {
                    Ok(v) => v,
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                },
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            };

            let current_class = match self.get_current_class() {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            };

            let item = match current_class.resolve_index(index) {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            };

            (index, item.get_info().clone())
        };

        let num_dimensions = match self.get_current_frame_mut() {
            Ok(f) => match f.read_ju1() {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            },
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        let class_name = match info {
            CpInfoInfoEnum::Class(_) => match self.get_current_class() {
                Ok(c) => match c.resolve_class_name(index) {
                    Ok(v) => v.clone(),
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                },
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            },
            CpInfoInfoEnum::Interfaceref(_) => {
                notimpl!()
            }
            _ => {
                let e = eyre!(format!(
                    "Array elements must be either Classes or Interfaces: {}",
                    info
                ));
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                return None;
            }
        };

        let count = num_dimensions as usize;
        let lengths: Vec<i32> = (0..count).filter_map(|i| self.peek_int_operand(count - 1 - i)).collect();
        // Capacity check BEFORE popping the dimensions (stack in entry state).
        if !self.reserve_multi_array(&class_name, &lengths) { return None; }

        let mut dimensions = Vec::new();

        for _ in 0..num_dimensions {
            let dim = match self.pop_ioperand() {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            };

            dimensions.push(dim as usize);
        }

        dimensions.reverse();

        let array_ref = match vm!(self, heap).alloc_multiarray(&class_name, &dimensions) {
            Ok(v) => v,
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        match self.push_stack(types::Slot::obj_ref(array_ref)) {
            Ok(_) => {},
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        None
    }

    fn throw_class_cast_exception(&mut self, target: &str, object: &str) {
        let mirror = |jt: &mut Self, class: &str| Ok(jt.get_class_instance_mut(class)?.get_ref());
        let message = mirror(self, object).and_then(|object| { let target = mirror(self, target)?; self.class_cast_message(object, target) });
        self.pending_exception = Some(match message {
            Ok(message) => self.alloc_exception_msg("java/lang/ClassCastException", &message),
            Err(e) => self.report_to_exception(&e),
        }.0);
    }

    /// checkcast of an object that isn't null, for compiled code: leaves a
    /// ClassCastException pending if it fails.
    #[cfg(jit)]
    pub(crate) fn check_cast(&mut self, target: &class_file::ClassFile, obj_ref: crate::utils::ju4) {
        let klass = vm!(self, heap).obj_klass(obj_ref);
        match self.klass_is_subtype_of(klass, target) {
            Ok(true) => {}
            Ok(false) => {
                let object = vm!(self, heap).classname_of(obj_ref).to_string();
                self.throw_class_cast_exception(target.get_name(), &object);
            }
            Err(e) => self.pending_exception = Some(self.report_to_exception(&e).0),
        }
    }

    pub(crate) fn exec_checkcast(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_instruction().is_break() { return None; }
        let obj_ref = match self.pop_stack() {
            Ok(v) => v,
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        let index = match self.get_current_frame_mut() {
            Ok(f) => match f.read_ju2() {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            },
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        if obj_ref.is_null() {
            // If objectref is null, then the operand stack is unchanged.
            match self.push_stack(obj_ref) { Ok(_) => {}, Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; } };
            return None;
        }

        // ── Resolved-checkcast fast path (HotSpot's quickened _checkcast) ──
        // The target class for this bytecode index is constant. Cache its
        // *const ClassFile in the caller's resolved_klasses[index] (the same
        // CP cache HotSpot uses), and when the receiver is a plain object with
        // a klass ptr, do the ptr-based two-tier subtype check (Step B's
        // is_subtype_of) directly — skipping the per-call CpInfo clone, the two
        // class-name String allocations, and the loader.get calls inside
        // check_type. Falls through to the slow string path for arrays / when
        // the target isn't yet cacheable.
        let caller_ptr = self.frames.last().map(|f| f.class_ptr).unwrap_or(std::ptr::null());
        if !caller_ptr.is_null() {
            let caller = unsafe { &*caller_ptr };
            if let Some(target_ptr) = caller.resolved_klass(index as usize) {
                // receiver klass ptr (plain object only; arrays use slow path)
                let recv_klass = vm!(self, heap).obj_klass(obj_ref.as_ref());
                // gen_subtype_check's first test: identical klass passes
                // (array klasses included).
                if recv_klass == target_ptr {
                    match self.push_stack(obj_ref) { Ok(_) => {}, Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; } };
                    return None;
                }
                if !recv_klass.is_null() && !unsafe { &*recv_klass }.is_array_klass {
                    let target = unsafe { &*target_ptr };
                    if let Some(td) = target.super_depth_if_built() {
                        let recv = unsafe { &*recv_klass };
                        if recv.is_subtype_of(target_ptr, td) {
                            match self.push_stack(obj_ref) { Ok(_) => {}, Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; } };
                            return None;
                        }
                        // Not a subtype by the fast check — fall through to the
                        // slow path, which handles the MethodHandle/DMH @ForceInline
                        // special-cases and throws CCE otherwise.
                    }
                }
            }
        }

        // ── Cached-name fast path (covers ARRAY targets, which resolved_klasses
        //    doesn't cache). The makeConcat LambdaForm casts the result byte[]
        //    → "[B" on EVERY string concat; the plain slow path below pays a
        //    String alloc (obj name) + resolve_index + CpInfo clone just to end
        //    up comparing "[B" == "[B". Cache the resolved target descriptor as
        //    an Arc<str> per CP index and do a no-alloc &str check_type here. ──
        if !caller_ptr.is_null() {
            let caller = unsafe { &*caller_ptr };
            if let Some(target_name) = caller.resolved_cast_names.get(index as usize).and_then(|ao| ao.get()) {
                let target_name = target_name.clone(); // Arc bump (no String alloc)
                let r = obj_ref.as_ref();
                let recv_name = vm!(self, heap).classname_of(r).to_string();
                // Identity (the "[B" == "[B" common case) needs no loader at all.
                if *target_name == *recv_name {
                    match self.push_stack(obj_ref) { Ok(_) => {}, Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; } };
                    return None;
                }
                let recv_owned = recv_name.to_string();
                match types::check_type(vm_mut!(self, class_loader), &target_name, &recv_owned) {
                    Ok(true) => {
                        match self.push_stack(obj_ref) { Ok(_) => {}, Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; } };
                        return None;
                    }
                    Ok(false) => {
                        // MethodHandle @ForceInline special-case + CCE handled by
                        // the slow path; fall through (rare once cached).
                    }
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                }
            }
        }

        let obj_class_name = {
            let r = obj_ref.as_ref();
            match Ok::<_, color_eyre::eyre::Report>(vm!(self, heap).classname_of(r).to_string()) {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            }
        };

        debug!("{} {}", obj_ref, obj_class_name);

        let info = {
            let class = match self.get_current_class() {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            };

            let item = match class.resolve_index(index) {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            };

            item.get_info().clone()
        };

        match info {
            CpInfoInfoEnum::Class(_) => {
                let class_name = match self.get_current_class() {
                    Ok(c) => match c.resolve_class_name(index) {
                        Ok(v) => v,
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    },
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                };

                // Populate the resolved-checkcast cache for next time: store the
                // target's *const ClassFile in caller.resolved_klasses[index]
                // (HotSpot's resolved klass; for an array target that is its
                // array klass, the same ClassFile array headers point to). Build
                // a plain target's supers so the fast path's is_subtype_of works.
                // Best-effort — skip silently if the target isn't loadable.
                if !caller_ptr.is_null() && vm!(self, class_loader).get(&class_name).is_ok() {
                    if !class_name.starts_with('[') {
                        let _ = vm!(self, class_loader).build_supers(&class_name);
                    }
                    if let Ok(tcf) = vm!(self, class_loader).get(&class_name) {
                        let tptr = tcf as *const class_file::ClassFile;
                        unsafe { &*caller_ptr }.set_resolved_klass(index as usize, tptr);
                    }
                }

                // Cache the resolved target NAME for the cached-name fast path
                // above — covers array targets ("[B" etc.) that resolved_klasses
                // skips. AtomicOption is first-write-wins; cheap to set each miss.
                if !caller_ptr.is_null() {
                    let caller = unsafe { &*caller_ptr };
                    if (index as usize) < caller.resolved_cast_names.len() {
                        let slot = caller.resolved_cast_names.cell(index as usize);
                        if slot.is_none() {
                            slot.set(std::sync::Arc::from(class_name.as_str()));
                        }
                    }
                }

                //  If objectref is a value of the type given by the resolved class, array, or
                // interface type, the operand stack is unchanged.
                let type_ok = match types::check_type( vm_mut!(self, class_loader), &class_name, &obj_class_name) {
                    Ok(v) => v,
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                };
                if type_ok {
                    match self.push_stack(obj_ref) { Ok(_) => {}, Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; } };

                    return None;
                }

                self.throw_class_cast_exception(&class_name, &obj_class_name);
                None
            }
            CpInfoInfoEnum::Interfaceref(ref_info) => {
                let iface_class_index = ref_info.get_class_index();
                let iface_name = match self.get_current_class() {
                    Ok(c) => match c.resolve_class_name(iface_class_index) {
                        Ok(v) => v,
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    },
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                };
                let type_ok = match types::check_type(
      vm_mut!(self, class_loader),
                    &iface_name,
                    &obj_class_name,
                ) {
                    Ok(v) => v,
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                };
                if type_ok {
                    match self.push_stack(obj_ref) { Ok(_) => {}, Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; } };
                    return None;
                }
                self.throw_class_cast_exception(&iface_name, &obj_class_name);
                None
            }
            _ => {
                let e = eyre!("Not a Object Reference: {}", obj_class_name);
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                None
            }
        }
    }

    pub(crate) fn exec_instanceof(&mut self) -> Option<types::Slot> {
        if self.resolve_class_of_instruction().is_break() { return None; }
        let obj_ref = match self.pop_stack() {
            Ok(v) => v,
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        let index = match self.get_current_frame_mut() {
            Ok(f) => match f.read_ju2() {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            },
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
        };

        if obj_ref.is_null() {
            // If objectref is null, the instanceof instruction pushes an int result of 0 onto
            // the operand stack.
            match self.push_stack(types::Slot::int(0)) { Ok(_) => {}, Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; } };
            return None;
        }
        let obj_ref = obj_ref.as_ref();

        // resolve like in checkcast
        let topush = {
            let obj_class_name = vm!(self, heap).classname_of(obj_ref).to_string();

            let class = match self.get_current_class() {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            };

            let item = match class.resolve_index(index) {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
            };

            match &item.get_info() {
                CpInfoInfoEnum::Class(_) => {
                    let class_name = match class.resolve_class_name(index) {
                        Ok(v) => v,
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    };

                    debug!("        INSTANCEOF {} {}", class_name, obj_class_name);

                    let type_ok = match types::check_type(
      vm_mut!(self, class_loader),
                        &class_name,
                        &obj_class_name,
                    ) {
                        Ok(v) => v,
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    };

                    // Populate the resolved-instanceof cache (like exec_new /
                    // exec_checkcast) so hot_instanceof's ptr-based fast path
                    // serves subsequent executions: store the target's
                    // *const ClassFile in caller.resolved_klasses[index] and
                    // build a plain target's supers so is_subtype_of works (an
                    // array target caches its array klass). Best-effort.
                    let caller_ptr = self.frames.last().map(|f| f.class_ptr).unwrap_or(std::ptr::null());
                    if !caller_ptr.is_null() && vm!(self, class_loader).get(&class_name).is_ok() {
                        if !class_name.starts_with('[') {
                            let _ = vm!(self, class_loader).build_supers(&class_name);
                        }
                        if let Ok(tcf) = vm!(self, class_loader).get(&class_name) {
                            let tptr = tcf as *const class_file::ClassFile;
                            unsafe { &*caller_ptr }.set_resolved_klass(index as usize, tptr);
                        }
                    }

                    if type_ok {
                        types::Slot::int(1)
                    } else {
                        types::Slot::int(0)
                    }
                }
                CpInfoInfoEnum::Interfaceref(ref_info) => {
                    let iface_class_index = ref_info.get_class_index();
                    let iface_name = match class.resolve_class_name(iface_class_index) {
                        Ok(v) => v,
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    };
                    let type_ok = match types::check_type(
      vm_mut!(self, class_loader),
                        &iface_name,
                        &obj_class_name,
                    ) {
                        Ok(v) => v,
                        Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; }
                    };
                    if type_ok {
                        types::Slot::int(1)
                    } else {
                        types::Slot::int(0)
                    }
                }
                _ => {
                    let e = eyre!("Not a Object Reference: {}", obj_ref);
                    let exc = self.report_to_exception(&e);
                    self.pending_exception = Some(exc.0);
                    return None;
                }
            }
        };

        match self.push_stack(topush) { Ok(_) => {}, Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return None; } };

        None
    }

}

/// Symbol::print_as_field_external_type: `[Ljava/lang/String;` as `java.lang.String[]`.
fn external_type_name(descriptor: &str) -> String {
    let elem = descriptor.trim_start_matches('[');
    let name = match elem {
        "Z" => "boolean".to_string(), "B" => "byte".to_string(), "C" => "char".to_string(),
        "S" => "short".to_string(), "I" => "int".to_string(), "J" => "long".to_string(),
        "F" => "float".to_string(), "D" => "double".to_string(),
        _ => elem.trim_start_matches('L').trim_end_matches(';').replace('/', "."),
    };
    name + &"[]".repeat(descriptor.len() - elem.len())
}
