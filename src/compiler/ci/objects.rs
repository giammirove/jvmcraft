//! Java objects that a compiler knows, and what is in them (ciInstance,
//! ciMethodHandle, ciMemberName). An object is given by the address of a reference that
//! the collector updates and nothing else changes.

use super::signature::BasicType;
use super::Ci;
use crate::class_loader::class_file::{ClassFile, FieldEntry};
use crate::class_loader::methods::MethodInfo;
use crate::compiler::dependencies::Dependency;
use crate::runtime::types::{ElemType, FieldRef, Oop, Slot, CLASS_KLASS};
use crate::utils::ju4;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Keeps an object for a compilation, and then for its code.
#[derive(Clone, Debug)]
pub(crate) struct ObjectConstant(Arc<AtomicU64>);

impl PartialEq for ObjectConstant {
    fn eq(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) }
}

impl ObjectConstant {
    /// The object, while no collection can move it.
    pub(crate) fn oop(&self) -> ju4 { self.0.load(Ordering::Acquire) }
    pub(crate) fn address(&self) -> usize { self.0.as_ptr() as usize }
}

/// The references of all of them: roots for the collector (nmethod::oops_do).
#[derive(Default)]
pub(crate) struct ObjectConstants(Mutex<Vec<Arc<AtomicU64>>>);

impl ObjectConstants {
    pub(crate) fn add(&self, object: ju4) -> ObjectConstant {
        let constant = Arc::new(AtomicU64::new(object));
        self.0.lock().push(Arc::clone(&constant));
        ObjectConstant(constant)
    }
    /// Only the collector frees them, so that it can update all that it has seen here.
    pub(crate) fn oops_do(&self, roots: &mut Vec<*mut ju4>) {
        let mut all = self.0.lock();
        all.retain(|c| Arc::strong_count(c) > 1);
        roots.extend(all.iter().map(|c| c.as_ptr()));
    }
}

/// The value of a constant field.
pub(crate) enum FieldValue { Null, Object(ObjectConstant), Primitive(Slot) }

impl FieldValue {
    /// ciConstant::is_null_or_zero
    pub(crate) fn is_default(&self) -> bool { matches!(self, FieldValue::Null | FieldValue::Primitive(Slot(0))) }
}

/// An object while the collector waits.
#[derive(Copy, Clone)]
struct Object<'a> { oop: ju4, klass: &'a ClassFile }

impl Object<'_> {
    /// None: not a field of this object.
    fn load(self, field: FieldRef) -> Option<Slot> {
        self.klass.field_layout_if_built()?.entries.iter().find(|e| e.field == field)?;
        // SAFETY: the object is alive and has the field.
        Some(unsafe { field.load(self.oop, Ordering::Acquire) })
    }
}

impl Ci {
    /// Look at the heap (VM_ENTRY_MARK): `look` must be short and not wait for anything.
    fn with_object<T>(&self, address: usize, look: impl FnOnce(Object) -> Option<T>) -> Option<T> {
        let _access = self.heap_access();
        // SAFETY: see above. No collection moves the object meanwhile.
        look(unsafe { Self::object((*(address as *const AtomicU64)).load(Ordering::Acquire))? })
    }
    /// # Safety
    /// `oop` is null or an object, and nothing collects.
    unsafe fn object<'a>(oop: ju4) -> Option<Object<'a>> {
        if oop == 0 { return None; }
        // SAFETY: see above; classes stay as long as the VM.
        let klass = unsafe { (*(oop as *const Oop)).klass }.0 as *const ClassFile;
        Some(Object { oop, klass: unsafe { klass.as_ref() }? })
    }

    pub(crate) fn is_instance(&self, address: usize, klass: &ClassFile) -> bool {
        self.with_object(address, |o| {
            if o.klass.is_array_klass || klass.is_array_klass { return None; }
            o.klass.super_depth_if_built()?;
            Some(o.klass.is_subtype_of(klass, klass.super_depth_if_built()?))
        }) == Some(true)
    }

    /// The class of an object, whose place in the hierarchy is known.
    pub(crate) fn klass_of(&self, address: usize) -> Option<&ClassFile> {
        // SAFETY: classes stay as long as the VM.
        let klass = self.with_object(address, |o| Some(o.klass as *const ClassFile)).map(|k| unsafe { &*k })?;
        // An array is only below what its elements tell.
        (klass.is_array_klass || klass.hierarchy.has_joined()).then_some(klass)
    }

    /// The length of an array.
    pub(crate) fn array_length(&self, address: usize) -> Option<usize> {
        // SAFETY: it is an array.
        self.with_object(address, |o| o.klass.is_array_klass.then(|| unsafe { (*(o.oop as *const Oop)).len } as usize))
    }

    /// The class of the first element of an array of boxes, and the number in its only field.
    pub(crate) fn first_boxed(&self, address: usize) -> Option<(*const ClassFile, i64)> {
        self.with_object(address, |o| {
            // SAFETY: it is an array.
            if !o.klass.is_array_klass || o.klass.array_elem != ElemType::Ref || unsafe { (*(o.oop as *const Oop)).len } == 0 { return None; }
            // SAFETY: it has references, and one at least.
            let first = unsafe { Self::object(FieldRef::load_at(o.oop as usize + ElemType::Ref.base_offset(), ElemType::Ref, Ordering::Acquire).as_ref())? };
            let [field] = &first.klass.field_layout_if_built()?.entries[..] else { return None };
            let value = first.load(field.field)?;
            Some((first.klass as *const _, if BasicType::of_field(&field.descriptor) == BasicType::Long { value.0 as i64 } else { value.0 as i32 as i64 }))
        })
    }

    /// What a java.lang.Class stands for (ciInstance::java_mirror_type), if that is no primitive type.
    pub(crate) fn mirror_klass(&self, address: usize) -> Option<&ClassFile> {
        self.with_object(address, |o| {
            if o.klass.get_name() != "java/lang/Class" { return None; }
            // SAFETY: it is a java.lang.Class. Its field has null, or a class, which stays
            // as long as the VM.
            unsafe { (CLASS_KLASS.read_raw(o.oop)?.0 as *const ClassFile).as_ref() }
        })
    }

    /// The arrays of what a java.lang.Class stands for, if that is a primitive type
    /// (java_lang_Class::primitive_type).
    pub(crate) fn primitive_array(&self, address: usize) -> Option<&ClassFile> {
        const TYPES: [(&str, &str); 8] = [("java/lang/Byte", "[B"), ("java/lang/Character", "[C"), ("java/lang/Integer", "[I"), ("java/lang/Long", "[J"),
            ("java/lang/Boolean", "[Z"), ("java/lang/Short", "[S"), ("java/lang/Float", "[F"), ("java/lang/Double", "[D")];
        let (_, array) = TYPES.iter().find(|(wrapper, _)| {
            let Some(wrapper) = self.loaded_class(wrapper).filter(|w| self.is_initialized(w)) else { return false };
            wrapper.static_field_index("TYPE").is_some_and(|i| self.is_same_object(address, Some(wrapper.static_field_addr(i) as usize)))
        })?;
        self.loaded_class(array)
    }

    /// Whether two references are the same. Null: that one is.
    pub(crate) fn is_same_object(&self, x: usize, y: Option<usize>) -> bool {
        let _access = self.heap_access();
        // SAFETY: addresses of references, see above.
        let load = |address: usize| unsafe { &*(address as *const AtomicU64) }.load(Ordering::Acquire);
        load(x) == y.map_or(0, load)
    }

    /// ciObject::should_be_constant, of an object that isn't null
    fn is_embedded(&self, object: ju4) -> bool {
        if crate::runtime::arguments::flags().ScavengeRootsInCode >= 2 { return true; }
        // SAFETY: the caller has access to the heap, and it is an object there.
        let Some(class) = unsafe { &*(object as *const Oop) }.klass.get() else { return false };
        let is_of = |name| {
            let ancestor = self.loaded_class(name)?;
            Some(!class.is_array_klass && class.super_depth_if_built().is_some() && class.is_subtype_of(ancestor, ancestor.super_depth_if_built()?))
        };
        ["java/lang/String", "java/lang/Class", "java/lang/invoke/MethodHandle", "java/lang/invoke/CallSite"].into_iter().any(|name| is_of(name) == Some(true))
    }

    /// The same for what is in a static field. Null is a constant.
    pub(crate) fn is_embedded_at(&self, address: usize) -> bool {
        self.with_object(address, |o| Some(self.is_embedded(o.oop as ju4))).unwrap_or(true)
    }

    /// ciField::constant_value_of
    pub(crate) fn field_value(&self, address: usize, field: &FieldEntry) -> Option<FieldValue> {
        self.with_object(address, |o| {
            let value = o.load(field.field)?;
            Some(match BasicType::of_field(&field.descriptor) {
                BasicType::Object if value.as_ref() == 0 => FieldValue::Null,
                BasicType::Object if !self.is_embedded(value.as_ref()) => return None,
                BasicType::Object => FieldValue::Object(self.objects.add(value.as_ref())),
                _ => FieldValue::Primitive(value),
            })
        })
    }

    /// ciArray::element_value
    pub(crate) fn array_element(&self, address: usize, index: usize) -> Option<FieldValue> {
        self.with_object(address, |o| {
            // SAFETY: it is an array.
            if !o.klass.is_array_klass || index >= unsafe { (*(o.oop as *const Oop)).len } as usize { return None; }
            let elem = o.klass.array_elem;
            // SAFETY: it has this element.
            let value = unsafe { FieldRef::load_at(o.oop as usize + elem.base_offset() + (index << elem.log2_size()), elem, Ordering::Acquire) };
            Some(match elem {
                ElemType::Ref if value.as_ref() == 0 => FieldValue::Null,
                ElemType::Ref if !self.is_embedded(value.as_ref()) => return None,
                ElemType::Ref => FieldValue::Object(self.objects.add(value.as_ref())),
                _ => FieldValue::Primitive(value),
            })
        })
    }

    pub(crate) fn array_element_type(&self, address: usize) -> Option<ElemType> {
        self.with_object(address, |o| o.klass.is_array_klass.then_some(o.klass.array_elem))
    }

    /// The target of a CallSite, which can change (ciCallSite::get_target).
    pub(crate) fn call_site_target(&self, address: usize, field: FieldRef) -> Option<(ObjectConstant, Dependency)> {
        self.with_object(address, |o| {
            let target = Some(o.load(field)?.as_ref()).filter(|&target| target != 0)?;
            let (site, target) = (self.objects.add(o.oop), self.objects.add(target));
            Some((target.clone(), Dependency::CallSiteTarget { site, field, target }))
        })
    }

    /// The method in the field `vmtarget` of the MemberName that is found by following
    /// `path` (ciMethodHandle::get_vmtarget and ciMemberName::get_vmtarget).
    pub(crate) fn vmtarget(&self, address: usize, path: &[FieldRef], vmtarget: FieldRef) -> Option<&MethodInfo> {
        self.with_object(address, |mut o| {
            // SAFETY: a reference in a live object.
            for &field in path { o = unsafe { Self::object(o.load(field)?.as_ref())? }; }
            // SAFETY: null, or a method, which stays as long as the VM.
            unsafe { (o.load(vmtarget)?.as_long() as *const MethodInfo).as_ref() }
        }).filter(|m| !m.holder().is_null())
    }
}
