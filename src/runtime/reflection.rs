//! Calls of methods and constructors by reflection (HotSpot's runtime/reflection.cpp), for
//! the accessors of jdk.internal.reflect that don't use method handles.

use super::jni::{external_method_name, parameter_types};
use super::jvm::*;
use super::types::{ElemType, Slot};
use crate::class_loader::{class_file::ClassFile, methods::MethodInfo};
use crate::utils::ju4;
use color_eyre::eyre::Result;

const ILLEGAL_ARGUMENT: &str = "java/lang/IllegalArgumentException";

/// Reflection::widen: None if the conversion isn't a widening one.
fn widen(value: Slot, from: ElemType, to: ElemType) -> Option<Slot> {
    use ElemType::*;
    Some(match (from, to) {
        _ if from == to => value,
        (Byte, Short) | (Byte | Char | Short, Int) => value,
        (Byte | Char | Short | Int, Long) => Slot::long(value.as_int().into()),
        (Byte | Char | Short | Int, Float) => Slot::float(value.as_int() as f32),
        (Byte | Char | Short | Int, Double) => Slot::double(value.as_int().into()),
        (Long, Float) => Slot::float(value.as_long() as f32),
        (Long, Double) => Slot::double(value.as_long() as f64),
        (Float, Double) => Slot::double(value.as_float().into()),
        _ => return None,
    })
}

impl JavaThread {
    /// Reflection::invoke_method
    pub(crate) fn reflection_invoke_method(&mut self, method: ju4, receiver: ju4, args: ju4) -> Result<Slot> {
        let (class, reflected, parameters) = self.reflected_method(method)?;
        self.reflection_invoke(class, reflected, receiver, parameters, args)
    }

    /// Reflection::invoke_constructor: the new object.
    pub(crate) fn reflection_invoke_constructor(&mut self, constructor: ju4, args: ju4) -> Result<Slot> {
        let _scope = self.scratch_scope();
        let (class, reflected, parameters) = self.reflected_method(constructor)?;
        let [parameters, args] = [parameters, args].map(|r| self.gc_root(r));
        self.init_class(class.get_name())?;
        self.check_pending()?;
        self.check_valid_for_instantiation(class, false)?;
        let object = self.new_instance(class.get_name())?;
        let object = self.gc_root(object);
        self.reflection_invoke(class, reflected, object.get(), parameters.get(), args.get())?;
        Ok(Slot::obj_ref(object.get()))
    }

    /// The class, the method and the parameter types of a Method or Constructor.
    fn reflected_method(&mut self, mirror: ju4) -> Result<(&'static ClassFile, &'static MethodInfo, ju4)> {
        let executable = vm!(self, heap).get_obj_view(mirror)?;
        let slot = executable.get_field("slot")?.as_int() as usize;
        let parameters = executable.get_field("parameterTypes")?.as_ref();
        let class = self.instance_class_of(executable.get_field("clazz")?.as_ref())?;
        match class.and_then(|class| Some((class, class.get_methods().get(slot)?))) {
            Some((class, method)) => Ok((class, method, parameters)),
            None => Err(self.alloc_exception_msg("java/lang/InternalError", "invoke").into()),
        }
    }

    /// The static function `invoke` of reflection.cpp: the result, boxed.
    fn reflection_invoke(&mut self, class: &'static ClassFile, reflected: &'static MethodInfo, receiver: ju4, parameters: ju4, args: ju4) -> Result<Slot> {
        let [receiver, parameters, args] = self.init_class_with(class.get_name(), [receiver, parameters, args])?;
        self.check_pending()?;

        let method = if reflected.is_static() { reflected } else {
            if receiver == 0 { return Err(self.alloc_exception("java/lang/NullPointerException").into()); }
            let receiver_class = vm!(self, heap).obj_klass(receiver);
            if !self.klass_is_subtype_of(receiver_class, class)? {
                return Err(self.alloc_exception_msg(ILLEGAL_ARGUMENT, "object is not an instance of declaring class").into());
            }
            // SAFETY: the class of an object, and classes stay as long as the VM.
            self.select_reflected(class, reflected, unsafe { &*receiver_class })?
        };

        let descriptor = method.get_descriptor();
        let mut values = vec![];
        if !reflected.is_static() { values.push(Slot::obj_ref(receiver)); }
        self.reflected_arguments(descriptor, parameters, args, &mut values)?;

        // SAFETY: each method has a holder, which outlives it.
        let holder = unsafe { &*method.holder() };
        let result = self.call_and_resolve_method(holder.get_name(), method.get_name(), descriptor, &values);
        match result.and_then(|result| self.check_pending().map(|()| result)) {
            Err(thrown) => Err(self.invocation_target_exception(&thrown)),
            Ok(result) => match descriptor.split_once(')').and_then(|(_, result)| ElemType::of_descriptor(result)) {
                Some(ty) => self.box_value(result, ty),
                None => Ok(Slot::NULL),
            }
        }
    }

    /// The method that a call of `reflected` runs for a receiver of `receiver_class`.
    fn select_reflected(&mut self, class: &ClassFile, reflected: &'static MethodInfo, receiver_class: &ClassFile) -> Result<&'static MethodInfo> {
        if reflected.is_private() || reflected.get_name() == "<init>" { return Ok(reflected); }
        if class.is_interface() {
            return self.select_interface_method(reflected, receiver_class).map_err(|thrown| self.invocation_target_exception(&thrown));
        }
        let (name, descriptor) = (reflected.get_name(), reflected.get_descriptor());
        // SAFETY: methods stay as long as the VM.
        let selected = vm!(self, class_loader).resolve_virtual_method_ptr(receiver_class.get_name(), name, descriptor).map_or(reflected, |method| unsafe { &*method });
        if selected.is_abstract() {
            let message = format!("'{}'", external_method_name(&receiver_class.external_name(), name, descriptor));
            let thrown = self.alloc_exception_msg("java/lang/AbstractMethodError", &message).into();
            return Err(self.invocation_target_exception(&thrown));
        }
        Ok(selected)
    }

    /// The elements of the array `args`, unboxed and widened to the types of the parameters.
    fn reflected_arguments(&mut self, descriptor: &str, parameters: ju4, args: ju4, values: &mut Vec<Slot>) -> Result<()> {
        let elements = |jt: &Self, array: ju4| -> Result<Vec<Slot>> {
            if array == 0 { Ok(vec![]) } else { Ok(vm!(jt, heap).get_array_view(array)?.iter().collect()) }
        };
        let (types, args) = (elements(self, parameters)?, elements(self, args)?);
        if types.len() != args.len() { return Err(self.alloc_exception_msg(ILLEGAL_ARGUMENT, "wrong number of arguments").into()); }
        for ((mirror, ty), arg) in types.into_iter().zip(parameter_types(descriptor)).zip(args) {
            let value = match ElemType::of_type_char(ty) {
                Some(ElemType::Ref) | None => {
                    let heap = vm!(self, heap);
                    let (class, parameter) = (heap.obj_klass(arg.as_ref()), heap.mirror_klass(mirror.as_ref())?);
                    let fits = arg.is_null() || self.klass_is_subtype_of(class, parameter)?;
                    fits.then_some(arg)
                }
                Some(_) if arg.is_null() => return Err(self.alloc_exception(ILLEGAL_ARGUMENT).into()),
                Some(ty) => match ElemType::of_box(vm!(self, heap).classname_of(arg.as_ref())) {
                    Some(boxed) => widen(self.unbox_if_needed(arg)?, boxed, ty),
                    None => None,
                },
            };
            match value {
                Some(value) => values.push(value),
                None => return Err(self.alloc_exception_msg(ILLEGAL_ARGUMENT, "argument type mismatch").into()),
            }
        }
        Ok(())
    }

    /// What the called method threw, in an InvocationTargetException.
    fn invocation_target_exception(&mut self, thrown: &color_eyre::Report) -> color_eyre::Report {
        const NAME: &str = "java/lang/reflect/InvocationTargetException";
        let _scope = self.scratch_scope();
        let target = self.report_to_exception(thrown).0;
        let target = self.gc_root(target);
        let wrapped = self.new_instance(NAME).and_then(|exception| {
            let exception = self.gc_root(exception);
            self.call_and_resolve_method(NAME, "<init>", "(Ljava/lang/Throwable;)V", &[Slot::obj_ref(exception.get()), Slot::obj_ref(target.get())])?;
            self.check_pending()?;
            Ok(exception.get())
        });
        wrapped.map_or_else(|error| error, |exception| super::errors::PendingException(exception).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widening() {
        use ElemType::*;
        assert_eq!(widen(Slot::int(-3), Byte, Long).map(|v| v.as_long()), Some(-3));
        assert_eq!(widen(Slot::long(1 << 40), Long, Float).map(|v| v.as_float()), Some((1i64 << 40) as f32));
        assert_eq!(widen(Slot::int(65), Char, Int).map(|v| v.as_int()), Some(65));
        for (from, to) in [(Char, Short), (Byte, Char), (Short, Byte), (Int, Short), (Boolean, Int), (Double, Float), (Long, Int)] {
            assert!(widen(Slot::int(1), from, to).is_none(), "{from:?} to {to:?}");
        }
    }
}
