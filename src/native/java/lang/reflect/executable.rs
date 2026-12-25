//! Executable.c

use color_eyre::eyre::Result;

use crate::native::native_args::NativeArgs;
use crate::runtime::jvm::{vm, vm_mut, JavaThread};
use crate::runtime::types::Slot;

impl JavaThread {
    /// `getTypeAnnotationBytes0()[B` (JVM_GetMethodTypeAnnotations)
    pub(crate) fn nat_executable_get_type_annotation_bytes0(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        let heap = vm!(self, heap);
        let view = heap.get_obj_view(args.recv().as_ref())?;
        let slot = view.get_field("slot")?.as_int() as usize;
        // SAFETY: a mirror's class isn't unloaded while the mirror is reachable.
        let class = unsafe { &*heap.mirror_klass(view.get_field("clazz")?.as_ref())? };
        self.bytes_or_null(class.get_methods().get(slot).and_then(|method| method.raw_type_annotations()))
    }

    /// `getParameters0()[Ljava/lang/reflect/Parameter;` (JVM_GetMethodParameters)
    pub(crate) fn nat_executable_get_parameters0(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        let [executable] = self.init_class_with("java/lang/reflect/Parameter", [args.recv().as_ref()])?;
        let heap = vm!(self, heap);
        let view = heap.get_obj_view(executable)?;
        let slot = view.get_field("slot")?.as_int() as usize;
        // SAFETY: a mirror's class isn't unloaded while the mirror is reachable.
        let class = unsafe { &*heap.mirror_klass(view.get_field("clazz")?.as_ref())? };
        let Some(parameters) = class.get_methods().get(slot).and_then(|method| method.parameters()) else { return Ok(Slot::NULL) };
        // Checked for all before any is made.
        let mut names = Vec::with_capacity(parameters.len());
        for parameter in parameters {
            names.push(match parameter.name_index() {
                0 => None,
                index if index as usize >= class.constant_pool_size() =>
                    return Err(self.alloc_exception_msg("java/lang/IllegalArgumentException", "Constant pool index out of bounds").into()),
                index => match class.name_at(index) {
                    Ok(name) => Some(name),
                    Err(_) => return Err(self.alloc_exception_msg("java/lang/IllegalArgumentException", "Wrong type at constant pool index").into()),
                },
            });
        }
        let mut elements = Vec::with_capacity(parameters.len());
        for (index, (parameter, name)) in parameters.iter().zip(names).enumerate() {
            let object = heap.alloc_obj(vm_mut!(self, class_loader), "java/lang/reflect/Parameter")?;
            let name = name.map(|name| heap.alloc_string(vm_mut!(self, class_loader), name)).transpose()?;
            let object_view = heap.get_obj_view(object)?;
            object_view.put_field("name", name.map_or(Slot::NULL, Slot::obj_ref))?;
            object_view.put_field("modifiers", Slot::int(parameter.access_flags() as i32))?;
            object_view.put_field("executable", Slot::obj_ref(executable))?;
            object_view.put_field("index", Slot::int(index as i32))?;
            elements.push(Slot::obj_ref(object));
        }
        let count = elements.len();
        Ok(Slot::obj_ref(heap.alloc_array("java/lang/reflect/Parameter", elements, count)?))
    }
}
