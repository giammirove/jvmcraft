//! Field.c

use color_eyre::eyre::Result;

use crate::native::native_args::NativeArgs;
use crate::runtime::jvm::{vm, JavaThread};
use crate::runtime::types::Slot;

impl JavaThread {
    /// `getTypeAnnotationBytes0()[B` (JVM_GetFieldTypeAnnotations)
    pub(crate) fn nat_field_get_type_annotation_bytes0(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        let heap = vm!(self, heap);
        let view = heap.get_obj_view(args.recv().as_ref())?;
        let slot = view.get_field("slot")?.as_int() as usize;
        // SAFETY: a mirror's class isn't unloaded while the mirror is reachable.
        let class = unsafe { &*heap.mirror_klass(view.get_field("clazz")?.as_ref())? };
        self.bytes_or_null(class.get_fields().get(slot).and_then(|field| field.raw_type_annotations()))
    }
}
