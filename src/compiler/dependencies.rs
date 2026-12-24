//! What compiled code assumes about the loaded classes and about call sites (HotSpot's Dependencies and
//! ClassHierarchyWalker).
//!
//! A class joins the hierarchy before its initializer runs, so before it has
//! instances. Code that it proves wrong isn't entered any more then, and the frames of
//! that code go back to the interpreter.

use super::ci::{objects::ObjectConstant, Ci};
use super::code::nmethod::Nmethod;
use super::runtime::dispatch::Selector;
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use crate::runtime::types::FieldRef;
use crate::utils::ju4;
use parking_lot::{Mutex, MutexGuard};
use fxhash::FxHashMap as HashMap;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

/// The place of a class among those that can have instances (Klass::subklass and
/// next_sibling), and for an interface, who implements it.
#[derive(Debug, Default)]
pub(crate) struct Hierarchy {
    joined: AtomicBool,
    superclass: AtomicPtr<ClassFile>,
    first_subclass: AtomicPtr<ClassFile>,
    next_sibling: AtomicPtr<ClassFile>,
    /// InstanceKlass::implementor: a class whose superclass doesn't implement the interface,
    /// or the interface itself if there are several.
    implementor: AtomicPtr<ClassFile>,
}

impl Hierarchy {
    pub(crate) fn has_joined(&self) -> bool { self.joined.load(Ordering::Acquire) }
}

impl ClassFile {
    /// Whether the collector or the VM have to know its instances (a subclass of
    /// java.lang.ref.Reference or java.lang.Thread).
    pub(crate) fn is_reference_or_thread(&self) -> bool {
        with_superclasses(self).any(|c| matches!(c.get_name(), "java/lang/ref/Reference" | "java/lang/Thread"))
    }
}

/// The class and its superclasses.
fn with_superclasses(class: &ClassFile) -> impl Iterator<Item = &ClassFile> {
    // SAFETY: classes stay as long as the VM.
    std::iter::successors(Some(class), |c| unsafe { c.hierarchy.superclass.load(Ordering::Acquire).as_ref() })
}

/// Of classes that have joined.
pub(crate) fn is_subclass(class: &ClassFile, of: *const ClassFile) -> bool { with_superclasses(class).any(|c| std::ptr::eq(c, of)) }
/// The most special class that is a superclass of both, or one of them (Klass::LCA).
pub(crate) fn common_superclass<'a>(x: &'a ClassFile, y: &ClassFile) -> Option<&'a ClassFile> { with_superclasses(x).find(|c| is_subclass(y, *c)) }

/// The class and all below it that have joined.
fn with_subclasses(class: &ClassFile) -> impl Iterator<Item = &ClassFile> {
    let mut work: Vec<&ClassFile> = Vec::from_iter(class.hierarchy.has_joined().then_some(class));
    std::iter::from_fn(move || {
        let c = work.pop()?;
        // SAFETY: as above.
        let first = unsafe { c.hierarchy.first_subclass.load(Ordering::Acquire).as_ref() };
        work.extend(std::iter::successors(first, |c| unsafe { c.hierarchy.next_sibling.load(Ordering::Acquire).as_ref() }));
        Some(c)
    })
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Dependency {
    /// All instances of the class select this method.
    UniqueConcreteMethod { class: *const ClassFile, selector: Selector, method: *const MethodInfo },
    /// Whatever implements the interface is of this class.
    UniqueImplementor { interface: *const ClassFile, class: *const ClassFile },
    /// Neither the class nor one below it has a finalizer.
    NoFinalizableSubclasses { class: *const ClassFile },
    /// `field` of a CallSite has this target.
    CallSiteTarget { site: ObjectConstant, field: FieldRef, target: ObjectConstant },
}

impl Dependency {
    /// ClassHierarchyWalker::find_witness: what a call by vtable index can assume now.
    pub(crate) fn unique_concrete_method(class: &ClassFile, selector: Selector) -> Option<(*const MethodInfo, Self)> {
        if matches!(selector, Selector::Virtual { class: of, .. } if !is_subclass(class, of)) { return None; }
        let mut methods = with_subclasses(class).filter(|c| !c.is_abstract_class()).map(|c| selector.method(c));
        let method = methods.next()??;
        // SAFETY: methods stay as long as the VM.
        (methods.all(|m| m == Some(method)) && !unsafe { &*method }.is_abstract())
            .then_some((method, Dependency::UniqueConcreteMethod { class, selector, method }))
    }

    /// Dependencies::find_finalizable_subclass, if there is none.
    pub(crate) fn no_finalizable_subclasses(class: &ClassFile) -> Option<Self> {
        (!with_subclasses(class).any(ClassFile::has_finalizer)).then_some(Dependency::NoFinalizableSubclasses { class })
    }

    /// ciInstanceKlass::unique_implementor
    pub(crate) fn unique_implementor(interface: &ClassFile) -> Option<(&ClassFile, Self)> {
        // SAFETY: classes stay as long as the VM.
        let class = unsafe { interface.hierarchy.implementor.load(Ordering::Acquire).as_ref() }?;
        (!std::ptr::eq(class, interface)).then_some((class, Dependency::UniqueImplementor { interface, class }))
    }

    /// Whether it holds now, while no collection moves objects.
    fn holds(&self) -> bool {
        match *self {
            // SAFETY: as above.
            Dependency::UniqueConcreteMethod { class, selector, method } =>
                Self::unique_concrete_method(unsafe { &*class }, selector).is_some_and(|(m, _)| m == method),
            // SAFETY: as above.
            Dependency::UniqueImplementor { interface, class } =>
                Self::unique_implementor(unsafe { &*interface }).is_some_and(|(c, _)| std::ptr::eq(c, class)),
            // SAFETY: as above.
            Dependency::NoFinalizableSubclasses { class } => Self::no_finalizable_subclasses(unsafe { &*class }).is_some(),
            // SAFETY: a CallSite, which has the field.
            Dependency::CallSiteTarget { ref site, field, ref target } =>
                unsafe { field.load(site.oop(), Ordering::Acquire) }.as_ref() == target.oop(),
        }
    }
    /// Whether it still holds with a new class below the context.
    fn holds_with(&self, new: &ClassFile) -> bool {
        match *self {
            Dependency::UniqueConcreteMethod { selector, method, .. } => new.is_abstract_class() || selector.method(new) == Some(method),
            Dependency::UniqueImplementor { class, .. } => is_subclass(new, class),
            Dependency::NoFinalizableSubclasses { .. } => !new.has_finalizer(),
            Dependency::CallSiteTarget { .. } => true,
        }
    }
}

type Dependent = (Dependency, *const Nmethod);

/// The code that depends on something (DependencyContext).
#[derive(Default)]
struct Contexts {
    /// By the class or interface that a new class can be below.
    classes: HashMap<*const ClassFile, Vec<Dependent>>,
    /// Objects move, so these aren't by call site.
    call_sites: Vec<Dependent>,
}

impl Contexts {
    fn of(&mut self, dependency: &Dependency) -> &mut Vec<Dependent> {
        match *dependency {
            Dependency::UniqueConcreteMethod { class, .. } | Dependency::UniqueImplementor { interface: class, .. }
            | Dependency::NoFinalizableSubclasses { class } => self.classes.entry(class).or_default(),
            Dependency::CallSiteTarget { .. } => &mut self.call_sites,
        }
    }
}

#[derive(Default)]
pub(crate) struct Dependents(Mutex<Contexts>);

// SAFETY: classes and compiled code stay as long as the VM, and can be shared.
unsafe impl Send for Dependents {}
unsafe impl Sync for Dependents {}

/// While it is held no dependency breaks (Compile_lock).
pub(crate) struct Registration<'a>(MutexGuard<'a, Contexts>);

/// Take out what doesn't hold any more. Its code can't be entered then.
fn invalidate(dependents: &mut Vec<Dependent>, wrong: &mut Vec<*const Nmethod>, holds: impl Fn(&Dependency) -> bool) {
    dependents.retain(|(dependency, nmethod)| {
        let holds = holds(dependency);
        if !holds && !wrong.contains(nmethod) {
            // SAFETY: compiled code stays as long as the VM.
            unsafe { &**nmethod }.make_not_entrant();
            wrong.push(*nmethod);
        }
        holds
    });
}

impl Dependents {
    /// None: what happened meanwhile proves an assumption wrong.
    pub(crate) fn validate(&self, dependencies: &[Dependency], vm: &Ci) -> Option<Registration<'_>> {
        // In this order: who has the lock doesn't wait for a collection.
        let _access = vm.heap_access();
        let registration = Registration(self.0.lock());
        dependencies.iter().all(Dependency::holds).then_some(registration)
    }

    /// SystemDictionary::add_to_hierarchy: the code that `class` proves wrong. `interfaces`:
    /// all that it implements and its superclass may not.
    pub(crate) fn add_to_hierarchy(&self, class: &ClassFile, interfaces: &[&ClassFile]) -> Vec<*const Nmethod> {
        let mut contexts = self.0.lock();
        let mut wrong = vec![];
        for c in with_superclasses(class).chain(interfaces.iter().copied()) {
            if let Some(dependents) = contexts.classes.get_mut(&(c as *const _)) { invalidate(dependents, &mut wrong, |d| d.holds_with(class)); }
        }
        wrong
    }

    /// MHN_setCallSiteTargetNormal: `store` gives `site` a new target. The code that this
    /// proves wrong.
    pub(crate) fn set_call_site_target<E>(&self, site: ju4, store: impl FnOnce() -> Result<(), E>) -> Result<Vec<*const Nmethod>, E> {
        let mut contexts = self.0.lock();
        store()?;
        let mut wrong = vec![];
        invalidate(&mut contexts.call_sites, &mut wrong, |d| !matches!(d, Dependency::CallSiteTarget { site: s, .. } if s.oop() == site) || d.holds());
        Ok(wrong)
    }
}

impl Registration<'_> {
    pub(crate) fn add(&mut self, dependencies: Vec<Dependency>, nmethod: *const Nmethod) {
        for d in dependencies { self.0.of(&d).push((d, nmethod)); }
    }
}

fn address(c: &ClassFile) -> *mut ClassFile { c as *const ClassFile as *mut ClassFile }

/// InstanceKlass::add_implementor
fn add_implementor(interface: &ClassFile, class: &ClassFile) {
    let several = address(interface);
    // Which class it was before doesn't matter once there are two.
    let _ = interface.hierarchy.implementor.fetch_update(Ordering::AcqRel, Ordering::Acquire, |old| {
        if old.is_null() { Some(address(class)) } else { (!is_subclass(class, old)).then_some(several) }
    });
}

/// Klass::append_to_sibling_list and InstanceKlass::process_interfaces. `superclass` has joined.
pub(crate) fn join_hierarchy(class: &ClassFile, superclass: Option<&ClassFile>, interfaces: &[&ClassFile]) {
    // A class whose initialization failed during startup is initialized again.
    if class.hierarchy.has_joined() { return; }
    if let Some(superclass) = superclass {
        assert!(superclass.hierarchy.has_joined(), "a class before its superclass");
        class.hierarchy.superclass.store(address(superclass), Ordering::Release);
        let first = &superclass.hierarchy.first_subclass;
        let mut next = first.load(Ordering::Acquire);
        loop {
            class.hierarchy.next_sibling.store(next, Ordering::Release);
            match first.compare_exchange(next, address(class), Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => break,
                Err(other) => next = other,
            }
        }
    }
    for interface in interfaces { add_implementor(interface, class); }
    class.hierarchy.joined.store(true, Ordering::Release);
}
