use super::*;

impl JavaThread {
    pub(crate) fn push_stack(&mut self, value: types::Slot) -> Result<()> {
        let (frames, arena) = (&mut self.frames, &mut self.arena);
        let frame = frames
            .last_mut()
            .ok_or_eyre(errors::InternalError::FrameNotFound)?;
        let buf = arena.buf_mut();
        frame.push_stack(buf, value);
        Ok(())
    }

    pub(crate) fn push_stack_cat2(&mut self, value: types::Slot) -> Result<()> {
        let (frames, arena) = (&mut self.frames, &mut self.arena);
        let frame = frames
            .last_mut()
            .ok_or_eyre(errors::InternalError::FrameNotFound)?;
        let buf = arena.buf_mut();
        frame.push_stack(buf, value);
        frame.stack_top += 1; // padding slot
        Ok(())
    }

    pub(crate) fn pop_stack(&mut self) -> Result<types::Slot> {
        let (frames, arena) = (&mut self.frames, &mut self.arena);
        let frame = frames
            .last_mut()
            .ok_or_eyre(errors::InternalError::FrameNotFound)?;
        let buf = arena.buf_mut();
        let val = frame.pop_stack_unchecked(buf);
        Ok(val)
    }

    pub(crate) fn pop_stack_cat2(&mut self) -> Result<types::Slot> {
        let (frames, arena) = (&mut self.frames, &mut self.arena);
        let frame = frames
            .last_mut()
            .ok_or_eyre(errors::InternalError::FrameNotFound)?;
        let buf = arena.buf_mut();
        frame.stack_top -= 1; // skip padding slot
        let val = frame.pop_stack_unchecked(buf);
        Ok(val)
    }

    pub(crate) fn push_slot_by_desc(&mut self, slot: types::Slot, desc: &str) -> Result<()> {
        match desc.as_bytes().first() {
            Some(b'J') | Some(b'D') => self.push_stack_cat2(slot),
            _ => self.push_stack(slot),
        }
    }

    pub(crate) fn pop_slot_by_desc(&mut self, desc: &str) -> Result<types::Slot> {
        match desc.as_bytes().first() {
            Some(b'J') | Some(b'D') => self.pop_stack_cat2(),
            _ => self.pop_stack(),
        }
    }

    pub(crate) fn push_slot_by_tos(&mut self, slot: types::Slot, tos: crate::class_loader::class_file::TosState) -> Result<()> {
        if tos.is_wide() {
            self.push_stack_cat2(slot)
        } else {
            self.push_stack(slot)
        }
    }

    pub(crate) fn pop_slot_by_tos(&mut self, tos: crate::class_loader::class_file::TosState) -> Result<types::Slot> {
        if tos.is_wide() {
            self.pop_stack_cat2()
        } else {
            self.pop_stack()
        }
    }

    /// Collapse raw slots into typed args using a method descriptor.
    /// Cat2 params (J/D) consume 2 consecutive slots; cat1 params consume 1.
    /// Used for Holder dispatch where the stack has true types but the Holder
    /// descriptor uses Object for everything (type erasure).
    #[cfg(test)]
    pub(crate) fn collapse_slots_by_descriptor(
        slots: &[types::Slot],
        descriptor: &str,
    ) -> Vec<types::Slot> {
        let param_descs = crate::utils::parse_parameter_types(
            crate::utils::get_parameters_type_descriptor(descriptor),
        );
        let mut result = Vec::with_capacity(param_descs.len());
        let mut i = 0;
        for pd in &param_descs {
            if i >= slots.len() {
                break;
            }
            match pd.as_bytes().first() {
                Some(b'J') | Some(b'D') => {
                    result.push(slots[i]);
                    i += 2; // skip dup slot
                }
                _ => {
                    result.push(slots[i]);
                    i += 1;
                }
            }
        }
        result
    }

    #[cfg(test)]
    pub(crate) fn set_local(&mut self, index: usize, value: types::Slot) -> Result<()> {
        let (frames, arena) = (&mut self.frames, &mut self.arena);
        let frame = frames
            .last()
            .ok_or_eyre(errors::InternalError::FrameNotFound)?;
        frame.set_local(arena.buf_mut(), index, value);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn get_local(&self, index: usize) -> Result<types::Slot> {
        let frame = self
            .frames
            .last()
            .ok_or_eyre(errors::InternalError::FrameNotFound)?;
        frame.get_local(self.arena.buf(), index)
    }

    /// Unbox a boxed primitive (e.g. java/lang/Integer -> int slot)
    pub(crate) fn unbox_if_needed(&self, value: types::Slot) -> Result<types::Slot> {
        let r = value.as_ref();
        if r == 0 {
            return Ok(value);
        }
        let obj = match vm!(self, heap).get_obj_view(r) {
            Ok(o) => o,
            Err(_) => return Ok(value),
        };
        match obj.get_classname() {
            "java/lang/Integer" => Ok(types::Slot::int(obj.get_field("value")?.as_int())),
            "java/lang/Long" => Ok(types::Slot::long(obj.get_field("value")?.as_long())),
            "java/lang/Boolean" => Ok(types::Slot::int(
                if obj.get_field("value")?.as_int() != 0 {
                    1
                } else {
                    0
                },
            )),
            "java/lang/Byte" => Ok(types::Slot::int(
                obj.get_field("value")?.as_int() as i8 as i32,
            )),
            "java/lang/Short" => Ok(types::Slot::int(
                obj.get_field("value")?.as_int() as i16 as i32,
            )),
            "java/lang/Character" => Ok(types::Slot::int(
                obj.get_field("value")?.as_int() & 0xFFFF,
            )),
            "java/lang/Float" => Ok(types::Slot::float(obj.get_field("value")?.as_float())),
            "java/lang/Double" => Ok(types::Slot::double(obj.get_field("value")?.as_double())),
            _ => Ok(value),
        }
    }

    /// Reflection::box: a new wrapper of a primitive; a reference is returned
    /// as it is.
    pub(crate) fn box_value(&mut self, v: types::Slot, elem: types::ElemType) -> Result<types::Slot> {
        use types::ElemType::*;
        let wrapper = match elem {
            Boolean => "java/lang/Boolean",
            Byte => "java/lang/Byte",
            Char => "java/lang/Character",
            Short => "java/lang/Short",
            Int => "java/lang/Integer",
            Float => "java/lang/Float",
            Long => "java/lang/Long",
            Double => "java/lang/Double",
            Ref => return Ok(v),
        };
        let r = self.new_instance(wrapper)?;
        vm!(self, heap).get_obj_view(r)?.put_field("value", v)?;
        Ok(types::Slot::obj_ref(r))
    }

    /// Box an int slot as java/lang/Integer (used by MethodHandle adaptation)
    pub(crate) fn box_int(&mut self, v: i32) -> Result<types::Slot> {
        let r = self.new_instance("java/lang/Integer")?;
        vm!(self, heap)
            .get_obj_view(r)?
            .put_field("value", types::Slot::int(v))?;
        Ok(types::Slot::obj_ref(r))
    }

    pub(crate) fn box_long(&mut self, v: i64) -> Result<types::Slot> {
        let r = self.new_instance("java/lang/Long")?;
        vm!(self, heap)
            .get_obj_view(r)?
            .put_field("value", types::Slot::long(v))?;
        Ok(types::Slot::obj_ref(r))
    }

    pub(crate) fn box_float(&mut self, v: f32) -> Result<types::Slot> {
        let r = self.new_instance("java/lang/Float")?;
        vm!(self, heap)
            .get_obj_view(r)?
            .put_field("value", types::Slot::float(v))?;
        Ok(types::Slot::obj_ref(r))
    }

    pub(crate) fn box_double(&mut self, v: f64) -> Result<types::Slot> {
        let r = self.new_instance("java/lang/Double")?;
        vm!(self, heap)
            .get_obj_view(r)?
            .put_field("value", types::Slot::double(v))?;
        Ok(types::Slot::obj_ref(r))
    }

    /// A native's array/object argument that must be non-null: NPE otherwise.
    pub(crate) fn non_null_ref(&mut self, r: ju4) -> Result<ju4> {
        if r == 0 {
            return Err(eyre!(self.alloc_exception("java/lang/NullPointerException")));
        }
        Ok(r)
    }

    /// The value of a java.lang.String argument.
    pub(crate) fn java_string_value(&mut self, string_ref: ju4) -> Result<String> { vm!(self, heap).get_string(string_ref) }

    pub(crate) fn jump_to(&mut self, pc: usize) -> Result<()> {
        let frame = self.get_current_frame_mut()?;
        frame.jump_to(pc);
        Ok(())
    }

    /// Pop ONLY the trailing MemberName off the operand stack (the single ref
    /// slot on top), leaving the call args in place below it in raw layout.
    /// Mirrors HotSpot Zero's `popFromStack` of the linkTo* appendix
    /// (methodHandles_zero.cpp) — the MemberName is always exactly one ref slot,
    /// never cat-2. Returns the MemberName reference.
    pub(crate) fn pop_member_name(&mut self) -> Result<ju4> {
        Ok(self.pop_stack()?.as_ref())
    }

    /// Push logical args onto the stack, expanding cat-2 (J/D) to 2 slots.
    pub(crate) fn restore_stack_expanding(&mut self, args: &[types::Slot], descriptor: &str) -> Result<()> {
        let param_descs = crate::utils::parse_parameter_types(
            crate::utils::get_parameters_type_descriptor(descriptor));
        let offset = if args.len() > param_descs.len() { args.len() - param_descs.len() } else { 0 };
        for &s in &args[..offset] {
            self.push_stack(s)?;
        }
        for (i, pd) in param_descs.iter().enumerate() {
            let idx = offset + i;
            if idx >= args.len() { break; }
            if types::is_cat2(pd) {
                self.push_stack_cat2(args[idx])?;
            } else {
                self.push_stack(args[idx])?;
            }
        }
        Ok(())
    }

    pub(crate) fn parse_argument_stack_slots(descriptor: &str) -> usize {
        let mut slots = 0;
        let mut chars = descriptor.chars();
        if chars.next() != Some('(') {
            return 0;
        }
        while let Some(ch) = chars.next() {
            match ch {
                ')' => break,
                '[' => {
                    // Array ref: skip element type descriptor, counts as 1 slot
                    while let Some(c) = chars.next() {
                        match c {
                            '[' => continue,
                            'L' => {
                                for cc in chars.by_ref() {
                                    if cc == ';' {
                                        break;
                                    }
                                }
                                break;
                            }
                            _ => break, // primitive element type
                        }
                    }
                    slots += 1;
                }
                'L' => {
                    for c in chars.by_ref() {
                        if c == ';' {
                            break;
                        }
                    }
                    slots += 1;
                }
                'D' | 'J' => slots += 2,
                'B' | 'C' | 'F' | 'I' | 'S' | 'Z' => slots += 1,
                _ => break,
            }
        }
        slots
    }

    pub(crate) fn parse_argument_count(descriptor: &str) -> Result<usize> {
        Ok(crate::utils::get_argument_classnames(descriptor).len())
    }

    pub(super) fn pop_arguments(
        &mut self,
        arg_count: usize,
        _class_name: &str,
        not_static: bool,
    ) -> Result<types::StackSlice> {
        let total = arg_count + (not_static as usize);
        let (frames, arena) = (&mut self.frames, &mut self.arena);
        let frame = frames.last_mut().ok_or_eyre(errors::InternalError::FrameNotFound)?;

        if frame.stack_top < frame.stack_start + total {
            internal_error!("pop_arguments: stack underflow");
        }

        let pop_start = frame.stack_top - total;
        frame.stack_top = pop_start;

        if not_static && arena.buf()[pop_start].is_null() {
            return Err(eyre!(self.alloc_exception("java/lang/NullPointerException")));
        }

        Ok(types::StackSlice::new(pop_start, total))
    }

    pub(crate) fn pop_ioperand(&mut self) -> Result<i32> {
        Ok(self.pop_stack()?.as_int())
    }

    #[cfg(test)]
    pub(crate) fn pop_ioperands(&mut self) -> Result<(i32, i32)> {
        let v2 = self.pop_ioperand()?;
        let v1 = self.pop_ioperand()?;
        Ok((v1, v2))
    }

}
