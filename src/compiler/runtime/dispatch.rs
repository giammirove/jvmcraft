//! How compiled code selects a method by its receiver: what HotSpot's klassVtable and
//! klassItable are in memory, and VtableStubs::create_itable_stub.

use crate::class_loader::class_file::{ClassFile, ItableEntry};
use crate::class_loader::methods::MethodInfo;
use std::mem::offset_of;

type Method = *const MethodInfo;

/// How a call selects a method by the class of its receiver.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum Selector {
    /// By the vtable of the class or of one below it.
    Virtual { class: *const ClassFile, index: usize },
    /// By the itable: the method of the interface.
    Interface { interface: *const ClassFile, index: usize },
}

type OwnedTables = (Box<[Method]>, Box<[InterfaceMethods]>, Vec<Box<[Method]>>);

/// Of a class, from when its vtable is built. Not for interfaces.
pub(crate) struct DispatchTables {
    /// By vtable index.
    methods: *const Method,
    /// Ends with a null interface.
    interfaces: *const InterfaceMethods,
    /// What those point to.
    owned: OwnedTables,
}

#[repr(C)]
pub(crate) struct InterfaceMethods {
    pub(crate) interface: *const ClassFile,
    /// By index in the interface.
    pub(crate) methods: *const Method,
}

pub(crate) const VTABLE_OFFSET: i32 = (offset_of!(ClassFile, dispatch) + offset_of!(DispatchTables, methods)) as i32;
pub(crate) const ITABLE_OFFSET: i32 = (offset_of!(ClassFile, dispatch) + offset_of!(DispatchTables, interfaces)) as i32;

impl DispatchTables {
    pub(crate) fn new(methods: Vec<Method>, itable: &[ItableEntry]) -> Self {
        let methods = methods.into_boxed_slice();
        let mut of_interfaces = vec![];
        let mut interfaces: Vec<_> = itable.iter().map(|entry| {
            // SAFETY: classes stay as long as the VM.
            let declared = unsafe { &*entry.iface }.get_methods();
            // Without an implementation the interface's own method is as good: it has
            // no code either.
            let selected: Box<[Method]> = entry.slots.iter().zip(declared)
                .map(|(&slot, m)| usize::try_from(slot).map_or(&**m as Method, |slot| methods[slot])).collect();
            let interface = InterfaceMethods { interface: entry.iface, methods: selected.as_ptr() };
            of_interfaces.push(selected);
            interface
        }).collect();
        interfaces.push(InterfaceMethods { interface: std::ptr::null(), methods: std::ptr::null() });
        let interfaces = interfaces.into_boxed_slice();
        DispatchTables { methods: methods.as_ptr(), interfaces: interfaces.as_ptr(), owned: (methods, interfaces, of_interfaces) }
    }
}

impl DispatchTables {
    /// The method by vtable index.
    pub(crate) fn method(&self, index: usize) -> Method { self.owned.0[index] }
    fn interface_method(&self, interface: *const ClassFile, index: usize) -> Option<Method> {
        let i = self.owned.1.iter().position(|i| i.interface == interface)?;
        self.owned.2.get(i).map(|methods| methods[index])
    }
}

impl Selector {
    /// What a receiver of this class calls. For Virtual the class is `Selector::class`, or below it.
    pub(crate) fn method(self, receiver: &ClassFile) -> Option<Method> {
        match self {
            Selector::Virtual { index, .. } => Some(receiver.dispatch.method(index)),
            Selector::Interface { interface, index } => receiver.dispatch.interface_method(interface, index),
        }
    }
}

impl Default for DispatchTables {
    fn default() -> Self { Self::new(vec![], &[]) }
}

impl std::fmt::Debug for DispatchTables {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DispatchTables({} methods, {} interfaces)", self.owned.0.len(), self.owned.2.len())
    }
}
