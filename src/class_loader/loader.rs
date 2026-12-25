use dashmap::DashMap;
use fxhash::{FxBuildHasher, FxHashMap as HashMap};
use std::sync::Arc;

/// A DashMap keyed with FxHash instead of the default SipHash. These maps hold
/// internal data (class names, CP-index tuples, interned strings) keyed by
/// trusted in-VM values, so the DoS-resistance of SipHash buys nothing while
/// its per-byte cost shows up directly in the profile (ClassLoader::get + the
/// sip::Hasher frames on the invoke hot path). FxHash is ~5-10x faster on
/// short keys. The shard RwLock is unchanged — this only swaps the hasher.
pub(crate) type FxDashMap<K, V> = DashMap<K, V, FxBuildHasher>;

use color_eyre::eyre::{eyre, Result};
use log::debug;

use super::class_space::ClassBox;
use super::dictionary::{namesake, symbolic_name, Dictionary};
use super::{
    class_file::{ClassFile, MethodHandleResolved},
    fields::FieldInfo,
    methods::MethodInfo,
};
use crate::{
    class_file,
    runtime::{errors, modules::{package_of, Dictionaries, ModuleEntry, JAVA_BASE}, types},
    utils::{dotclass_to_class, ju2},
};

const ACC_PUBLIC: i32 = 0x0001;
const ACC_PRIVATE: i32 = 0x0002;
const ACC_PROTECTED: i32 = 0x0004;
const ACC_FINAL: i32 = 0x0010;
const ACC_ABSTRACT: i32 = 0x0400;
/// Modifiers of primitive/void mirrors and of primitive-element arrays
/// (HotSpot create_basic_type_mirror / TypeArrayKlass): PUBLIC | FINAL | ABSTRACT.
pub const BASIC_TYPE_MIRROR_MODIFIERS: i32 = ACC_PUBLIC | ACC_FINAL | ACC_ABSTRACT;

/// InstanceKlass::print_class_load_logging
pub(crate) fn log_class_load(name: &str, source: &str) {
    use crate::runtime::unified_logging::{log_info, CLASS_LOAD};
    log_info!(CLASS_LOAD, "{} source: {source}", crate::utils::class_to_dotclass(&symbolic_name(name)));
}

/// Class, name, descriptor.
type MethodName = (Arc<str>, Arc<str>, Arc<str>);

/// Holder, max_locals, max_stack, code, is synchronized, is static, holder, method.
type CodeAndHolder = (Arc<str>, u16, u16, Arc<Vec<u8>>, bool, bool, *const ClassFile, *const MethodInfo);

/// The same without the last two.
#[cfg(test)]
type Code = (Arc<str>, u16, u16, Arc<Vec<u8>>, bool, bool);

#[derive(Debug)]
pub struct ClassLoader {
    classes: std::sync::RwLock<Vec<ClassBox>>,
    classes_by_name: FxDashMap<String, u32>,
    /// By name: what the VM calls the other classes of that name, of other loaders.
    pub(crate) namesakes: FxDashMap<String, Vec<String>>,
    pub(crate) boot: &'static Dictionary,
    pub(crate) java_base: &'static ModuleEntry,
    /// Those of the loaders in Java.
    pub(crate) dictionaries: Dictionaries,
    /// Directories and jars of -Xbootclasspath/a, and which of them a package comes from.
    pub(crate) boot_append: Vec<String>,
    append_locations: FxDashMap<String, String>,
    /// By the address of a class and the index in its constant pool.
    pub(crate) resolution_errors: FxDashMap<(usize, u16), crate::runtime::jvm::system_dictionary::ResolutionError>,
    // CP method_ref resolution cache: (class_ptr, cp_index) → (class, name, desc)
    method_ref_cache: FxDashMap<(usize, u16), MethodName>,
    // Method resolution cache: (class, name, desc) → (declaring_class, is_native)
    method_resolve_cache: FxDashMap<MethodName, (Arc<str>, bool)>,
    // Field-by-byte-offset resolution cache: (receiver_class, offset) →
    // (declaring_class, field_name). The Unsafe/VarHandle/record field-access
    // path resolves the same (class, offset) pairs millions of times during
    // worldgen (few density-function classes, many objects); without this each
    // read re-walks the class hierarchy and allocates two Strings. Immutable
    // after class load, so a plain memo is safe.
    // Transitive superinterface sets, memoized per class. The maximally-
    // specific default-method resolution (JVMS §5.4.3.3) needs the full set;
    // recomputing it per resolve (Vec<String> allocs + hierarchy walk) made
    // every interface-default dispatch a hotspot (Minecraft worldgen workers
    // spent their time in collect_all_superinterfaces). Immutable after load.
    superinterfaces_cache: FxDashMap<Arc<str>, Arc<Vec<String>>>,
    // Memoized `resolved_private` probe for exec_invokevirtual: CP-resolved
    // (class, name, desc) → Some(declaring class) if the resolved method is
    // private (statically bound), None otherwise. Uncached, this probe ran a
    // full resolve_method_ptr hierarchy walk on EVERY cold invokevirtual.
    private_probe_cache: FxDashMap<MethodName, Option<Arc<str>>>,
    /// SystemDictionary::_invoke_method_intrinsic_table: by name and basic signature.
    method_handle_intrinsics: FxDashMap<(Arc<str>, Arc<str>), Box<MethodInfo>>,
    // Opened jar/zip classpath entries, keyed by absolute path. A module whose
    // `location` ends in ".jar" is read from the archive here instead of the
    // filesystem — the real-JVM model (each jar is a classpath entry read in
    // place, never unpacked). Lazily populated on first access.
    jar_cache: FxDashMap<String, Arc<super::zip::ZipArchive>>,
    load_lock: crate::runtime::sync::ReentrantMutex,
}

/// The first vtable slot of a name and descriptor, by the addresses of the interned strings.
type VTableSlots = HashMap<(usize, usize), usize>;
fn slot_key(name: &Arc<str>, desc: &Arc<str>) -> (usize, usize) { (name.as_ptr() as usize, desc.as_ptr() as usize) }

impl ClassLoader {
    /// Intern a string: returns a shared Arc<str> for deduplication.
    /// Cloning the result is just an atomic increment (zero allocation).
    pub fn intern(&self, s: &str) -> Arc<str> { super::symbols::intern(s) }

    pub fn new() -> Self {
        let boot = Dictionary::new(true, false);
        ClassLoader {
            // The lock protects the index even when its backing allocation moves.
            // Each boxed ClassFile keeps its address for the lifetime of the loader.
            classes: std::sync::RwLock::new(Vec::with_capacity(16384)),
            classes_by_name: FxDashMap::with_capacity_and_hasher(16384, FxBuildHasher::default()),
            namesakes: FxDashMap::default(),
            boot,
            java_base: boot.modules.add_java_base(),
            dictionaries: Dictionaries::default(),
            boot_append: vec![],
            append_locations: FxDashMap::default(),
            resolution_errors: FxDashMap::default(),
            method_ref_cache: FxDashMap::with_capacity_and_hasher(8192, FxBuildHasher::default()),
            method_resolve_cache: FxDashMap::with_capacity_and_hasher(8192, FxBuildHasher::default()),
            superinterfaces_cache: FxDashMap::with_capacity_and_hasher(8192, FxBuildHasher::default()),
            private_probe_cache: FxDashMap::with_capacity_and_hasher(8192, FxBuildHasher::default()),
            method_handle_intrinsics: FxDashMap::default(),
            jar_cache: FxDashMap::with_capacity_and_hasher(64, FxBuildHasher::default()),
            load_lock: crate::runtime::sync::ReentrantMutex::new(crate::runtime::sync::Rank::Classes),
        }
    }

    /// SystemDictionary::find_method_handle_intrinsic: MethodHandle.invokeBasic, or a
    /// linkTo* method if it `is_static`, for this basic signature.
    pub(crate) fn method_handle_intrinsic(&mut self, name: &str, basic_signature: &str, is_static: bool) -> Result<*const MethodInfo> {
        let holder: *const ClassFile = self.get("java/lang/invoke/MethodHandle")?;
        Ok(self.method_handle_intrinsic_of(holder, name, basic_signature, is_static))
    }

    /// The same with MethodHandle as the `holder`, for who has it.
    pub(crate) fn method_handle_intrinsic_of(&self, holder: *const ClassFile, name: &str, basic_signature: &str, is_static: bool) -> *const MethodInfo {
        let key = (self.intern(name), self.intern(basic_signature));
        &**self.method_handle_intrinsics.entry(key)
            .or_insert_with(|| Box::new(MethodInfo::method_handle_intrinsic(name, basic_signature, is_static, holder)))
    }

    /// Get (opening + caching on first use) the ZipArchive for a jar location.
    fn jar(&self, path: &str) -> Result<Arc<super::zip::ZipArchive>> {
        if let Some(z) = self.jar_cache.get(path) {
            return Ok(z.clone());
        }
        let z = Arc::new(super::zip::ZipArchive::open(path)?);
        self.jar_cache.insert(path.to_owned(), z.clone());
        Ok(z)
    }

    /// A classpath `location` is a jar if it names a .jar file (vs. a dir).
    #[inline]
    fn location_is_jar(location: &str) -> bool {
        location.ends_with(".jar")
    }

    /// Parse `<location>/<name>.class` from either a directory (filesystem) or a
    /// jar entry, whichever the location denotes. Returns None if not present in
    /// that location so the caller can try the next one.
    fn parse_class_at(&self, location: &str, name: &str) -> Result<Option<ClassFile>> {
        if Self::location_is_jar(location) {
            let z = self.jar(location)?;
            let entry = format!("{}.class", name);
            let Some(entry) = z.runtime_entry(&entry) else { return Ok(None) };
            let bytes = z.read(entry)?;
            Ok(Some(class_file::ClassFile::parse_from_bytes(&bytes, Some(name))?))
        } else {
            use std::io::ErrorKind;
            match std::fs::read(format!("{}/{}.class", location, name)) {
                Ok(bytes) => Ok(Some(class_file::ClassFile::parse_from_bytes(&bytes, Some(name))?)),
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
                Err(e) => Err(e.into()),
            }
        }
    }

    /// SystemDictionary::define_instance_class: other threads find the class from now on,
    /// so its methods and fields are complete before.
    fn publish(&self, name: String, mut class: ClassBox) -> u32 {
        class.link_method_holders();
        let dictionary = *class.constant_pool.dictionary.get_or_insert(self.boot);
        if let Some(package) = class.package() {
            // InstanceKlass::set_package: one that no module has is in the unnamed one.
            if dictionary.modules.package(package).is_none() && self.java_base.module() != 0 { dictionary.modules.add_packages(dictionary.modules.unnamed, vec![package.to_owned()]); }
            if let Some(entry) = dictionary.modules.package(package) { entry.has_classes.store(true, std::sync::atomic::Ordering::Release); }
        }
        // Before its field layout is ever computed.
        Self::inject_vm_fields(&mut class);
        let id = {
            let mut classes = self.classes.write().unwrap();
            classes.push(class);
            classes.len() as u32 - 1
        };
        self.classes_by_name.insert(name, id);
        id
    }

    pub fn add(&mut self, classname: String) -> Result<()> {
        let cf = ClassBox::new(class_file::ClassFile::parse(classname.clone() + ".class")?)?;
        self.publish(classname, cf);
        Ok(())
    }

    /// While a class is looked for and defined if it isn't there.
    pub(crate) fn lock(&self) -> crate::runtime::sync::ReentrantGuard<'static> {
        let lock = &raw const self.load_lock;
        // SAFETY: the loader stays as long as the VM.
        unsafe { &*lock }.lock()
    }

    pub fn add_class_file(
        &mut self,
        classname: &str,
        class_file: ClassBox,
    ) -> Result<()> {
        let id = self.publish(classname.to_string(), class_file);
        let _ = self.build_vtable(classname);
        if self.event_subclass_needs_transform(classname) {
            let _ = self.get_by_id_mut(id).apply_jfr_event_clinit_transform();
        }

        Ok(())
    }

    pub fn classes_iter_mut(&mut self) -> impl Iterator<Item = &mut ClassBox> {
        self.classes.get_mut().unwrap().iter_mut()
    }

    /// Collect all ClassFile heap addresses (for GC's Metaspace::contains equivalent).
    pub fn class_count(&self) -> usize { self.classes.read().unwrap().len() }

    /// ClassLoadingService::loaded_class_count: without arrays
    pub(crate) fn instance_class_count(&self) -> usize { self.classes.read().unwrap().iter().filter(|class| !class.is_array_klass).count() }

    pub fn collect_klass_addrs(&self) -> fxhash::FxHashSet<usize> {
        self.classes.read().unwrap().iter().map(|b| &**b as *const ClassFile as usize).collect()
    }

    pub(crate) fn load_class(&mut self, name: &str) -> Result<()> {
        // Pre-lock fast path: the overwhelmingly common caller is get()/get_mut()
        // missing their own cache then calling load_class for an ALREADY-loaded
        // class (e.g. every worldgen method dispatch re-resolves through here).
        // Returning before the load_lock + dotclass_to_class allocation avoids
        // both cross-thread lock contention and a per-call String alloc on the
        // hot path. Only names already in internal form (no '.', not L-wrapped)
        // can short-circuit; anything needing normalization falls through.
        // Skip the fast path for names needing normalization: dotted names, or
        // L-wrapped descriptors ("L...;"). Everything else is already internal
        // form and can be looked up directly.
        let needs_normalize = name.contains('.')
            || (name.as_bytes().first() == Some(&b'L') && name.ends_with(';'));
        if !needs_normalize && self.classes_by_name.contains_key(name) {
            return Ok(());
        }
        let lock_ptr = &self.load_lock as *const crate::runtime::sync::ReentrantMutex;
        let _guard = unsafe { &*lock_ptr }.lock();
        let raw = dotclass_to_class(name);
        // Normalize L-prefixed descriptors (e.g. "Ljava/lang/Object;" → "java/lang/Object")
        let name: &str = if raw.starts_with('L') && raw.ends_with(';') {
            &raw[1..raw.len() - 1]
        } else {
            &raw
        };
        if self.classes_by_name.contains_key(name) {
            return Ok(());
        }
        // Primitive types don't have class files — create minimal entries
        if crate::runtime::types::is_primitive(name) {
            let class = class_file::ClassFile::create_array(name.to_string())?;
            self.publish(name.to_string(), ClassBox::new(class)?);
            return Ok(());
        }

        debug!("Load class {}", name);
        let class = if name.starts_with("[") {
            class_file::ClassFile::create_array(name.to_string())?
        } else {
            let (class, source) = self.read_class(name)?.ok_or_else(|| eyre!("ClassNotFoundException: {}", name))?;
            log_class_load(name, &source);
            class
        };

        self.add_read_class(name, ClassBox::new(class)?)
    }

    /// ClassLoader::load_class: the class file that the boot loader has for this name, and where it is from.
    fn read_class(&self, name: &str) -> Result<Option<(ClassFile, String)>> {
        use crate::runtime::arguments::{arguments, modules};
        // Until java.base is defined, all classes are in it.
        let module = match package_of(name).and_then(|p| self.boot.modules.package(p)) {
            _ if self.java_base.module() == 0 => Some(JAVA_BASE),
            entry => entry.and_then(|p| p.module.name.as_deref()),
        };
        if let Some(module) = module {
            for patch in arguments().patches_of(module) {
                if let Some(class) = self.parse_class_at(patch, name)? { return Ok(Some((class, patch.to_owned()))); }
            }
            if let Some(class) = self.parse_class_at(&format!("{}/{module}", modules()), name)? { return Ok(Some((class, format!("jrt:/{module}")))); }
        }
        // -Xbootclasspath/a
        for location in &self.boot_append {
            if let Some(class) = self.parse_class_at(location, name)? {
                if let Some(package) = package_of(name) { self.append_locations.entry(package.to_owned()).or_insert_with(|| location.clone()); }
                return Ok(Some((class, location.clone())));
            }
        }
        Ok(None)
    }

    /// The class of this name for the boot loader, loaded: what the VM calls it. Another loader's can
    /// have the name already.
    pub(crate) fn load_boot(&mut self, name: &str) -> Result<String> {
        self.find_boot(name)?.ok_or_else(|| eyre!("ClassNotFoundException: {}", name))
    }

    /// JVM_FindClassFromBootLoader
    pub(crate) fn find_boot(&mut self, name: &str) -> Result<Option<String>> {
        if let Some(known) = self.boot.find(name) { return Ok(Some(known)); }
        if self.find_loaded_class(name).is_some_and(|c| !c.is_of_java_loader()) { return Ok(Some(name.to_owned())); }
        let _lock = self.lock();
        if let Some(known) = self.boot.find(name) { return Ok(Some(known)); }
        let is_taken = match self.find_loaded_class(name) {
            Some(class) if !class.is_of_java_loader() => return Ok(Some(name.to_owned())),
            other => other.is_some(),
        };
        let Some((class, source)) = self.read_class(name)? else { return Ok(None) };
        log_class_load(name, &source);
        let mut class = ClassBox::new(class)?;
        if !is_taken {
            self.add_read_class(name, class)?;
            return Ok(Some(name.to_owned()));
        }
        let vm_name = namesake(name, &class);
        class.rename(vm_name.clone())?;
        self.add_read_class(&vm_name, class)?;
        self.namesakes.entry(name.to_owned()).or_default().push(vm_name.clone());
        Ok(Some(self.boot.add(name, &vm_name)))
    }

    /// ClassLoader::get_system_package: where the package comes from, if the boot loader has a class of it.
    pub(crate) fn boot_package_location(&self, package: &str) -> Option<String> {
        let entry = self.boot.modules.package(package)?;
        if !entry.has_classes.load(std::sync::atomic::Ordering::Acquire) { return None; }
        if entry.module.name.is_some() { return entry.module.location(); }
        self.append_locations.get(package).map(|l| l.clone())
    }

    /// The modules of all loaders as roots of the collector.
    pub(crate) fn collect_module_roots(&self, roots: &mut Vec<*mut crate::utils::ju4>) {
        self.boot.modules.collect_gc_roots(roots);
        // SAFETY: the collector has stopped all threads, and a stopped one can hold the lock.
        for dictionary in unsafe { &*self.dictionaries.data_ptr() } { dictionary.modules.collect_gc_roots(roots); }
    }

    /// Adds a class of the boot loader.
    fn add_read_class(&mut self, name: &str, mut class: ClassBox) -> Result<()> {
        // Its supertypes are theirs, too.
        let is_taken = |loader: &Self, name: &str| loader.find_loaded_class(name).is_some_and(ClassFile::is_of_java_loader);
        let interfaces = class.get_interfaces_arc();
        if is_taken(self, class.get_parent_name()) || interfaces.iter().any(|i| is_taken(self, i)) {
            let superclass = self.load_boot(class.get_parent_name())?;
            let interfaces = interfaces.iter().map(|i| self.load_boot(i)).collect::<Result<_>>()?;
            class.set_supers(superclass, interfaces);
        }
        let id = self.publish(name.to_string(), class);

        // build_vtable recursively loads parent classes — must run BEFORE the
        // JFR check so the super-class walk in event_subclass_needs_transform
        // can find every ancestor (Mojang's event classes go through
        // obfuscated intermediate classes like `bph`).
        let _ = self.build_vtable(name);

        // JFR: HotSpot's JfrEventClassTransformer rewrites every concrete
        // subclass of jdk.internal.event.Event at load time, prepending
        // FlightRecorder.register(this.class) to its <clinit>. Without this,
        // user code's `EventType.getEventType(class)` (called from `<clinit>`)
        // races ahead of the configuration write inside register, throwing
        // IllegalStateException. Mirror this transformation 1:1.
        if self.event_subclass_needs_transform(name) {
            let _ = self.get_by_id_mut(id).apply_jfr_event_clinit_transform();
        }

        Ok(())
    }

    /// Walk super_class_name chain. Return true if `name` (concrete) extends
    /// `jdk/internal/event/Event`. Stops at `java/lang/Object`. May trigger
    /// loads of parent classes — tolerated because class loading already
    /// recurses on parents during init/vtable build.
    fn event_subclass_needs_transform(&mut self, name: &str) -> bool {
        // Skip the abstract bases themselves and the Event hierarchy roots.
        if name == "jdk/internal/event/Event"
            || name == "jdk/jfr/Event"
            || name == "jdk/internal/event/RetainedEvent"
        {
            return false;
        }
        let cf = match self.classes_by_name.get(name) {
            Some(id) => self.get_by_id(*id),
            None => return false,
        };
        if cf.is_abstract_class() {
            return false;
        }
        // Transform ONLY subclasses of the PUBLIC `jdk/jfr/Event` — these are
        // the user-defined / jdk.jfr event classes that HotSpot's
        // JfrEventClassTransformer rewrites (prepending FlightRecorder.register
        // to <clinit>).
        //
        // Do NOT transform direct subclasses of `jdk/internal/event/Event`
        // (the "mirror events" like ThreadSleepEvent, FileReadEvent,
        // SecurityProviderServiceEvent). In real HotSpot those stay as
        // lightweight java.base stubs: their `isEnabled()` inherits the base
        // `return false` and their `<clinit>` does NOT bootstrap FlightRecorder.
        // The jdk.jfr module registers a *separate* mirror class for each
        // (see jdk/jfr/internal/MirrorEvents) only when JFR is actually
        // started. Injecting FlightRecorder.register into their <clinit>
        // here meant the FIRST `Thread.sleep()` (which calls
        // ThreadSleepEvent.isTurnedOn → EVENT = new ThreadSleepEvent() →
        // <clinit>) bootstrapped the entire JFR type library — ~365M
        // interpreted bytecodes in debug, blowing the join-timeout test's
        // 5s window. `jdk/jfr/Event` extends `jdk/internal/event/Event`, so
        // genuine JFR events still match below.
        let mut cur = cf.get_parent_name().to_owned();
        let mut depth = 0;
        while !cur.is_empty() && cur != "java/lang/Object" && depth < 32 {
            if cur == "jdk/jfr/Event" {
                return true;
            }
            // Reached the internal base without passing through jdk/jfr/Event
            // → this is a mirror event; leave it untransformed.
            if cur == "jdk/internal/event/Event" {
                return false;
            }
            // Avoid recursion through parents we haven't loaded yet — opportunistic.
            let parent = match self.classes_by_name.get(&cur) {
                Some(id) => self.get_by_id(*id).get_parent_name().to_owned(),
                None => return false,
            };
            cur = parent;
            depth += 1;
        }
        false
    }

    /// Build the subtype-check structures for `classname`, 1:1 with HotSpot's
    /// `Klass::initialize_supers` (oops/klass.cpp). Fills `primary_supers`
    /// (the depth-indexed display of the linear class chain, capped at
    /// PRIMARY_SUPER_LIMIT), `super_depth`, and `secondary_supers` (transitive
    /// interfaces + overflow primaries). Idempotent. Parent must be buildable.
    ///
    /// HotSpot logic mirrored:
    ///   - Object (no super): primary_supers[0]=self, depth 0.
    ///   - class that can_be_primary_super and depth<LIMIT: copy parent's
    ///     primary_supers[0..my_depth], set primary_supers[my_depth]=self.
    ///   - interface / overflow: super_depth=LIMIT (forces secondary path).
    ///   - secondary_supers = all transitive interfaces (+ overflow primaries).
    ///
    /// HotSpot runs initialize_supers exactly once, in the defining thread,
    /// before the klass is published. jvmcraft builds lazily (class init,
    /// checkcast/instanceof cache fill) from any thread, so the same
    /// single-writer guarantee is enforced here: the first thread CASes
    /// super_depth SUPERS_UNBUILT -> SUPERS_BUILDING and builds; others wait
    /// for the final Release-store. Waits only go up the (acyclic) super
    /// chain, so they cannot deadlock. A failed build releases the claim.
    /// Klass::array_klass(): the array klass with `elem` as its element type,
    /// resolved from the name on first use, then read from `elem`.
    pub fn array_klass_of(&mut self, elem: &class_file::ClassFile) -> Result<*const class_file::ClassFile> {
        use std::sync::atomic::Ordering;
        let cached = elem.array_klass.load(Ordering::Acquire);
        if !cached.is_null() {
            return Ok(cached);
        }
        let name = elem.get_name();
        let array_name = if name.starts_with('[') { format!("[{}", name) } else { format!("[L{};", name) };
        let k = self.get(&array_name)? as *const class_file::ClassFile;
        elem.array_klass.store(k as *mut _, Ordering::Release);
        Ok(k)
    }

    /// Element klass of an object-array klass (ObjArrayKlass::element_klass):
    /// resolved from the array's name on first use, then read from the klass.
    pub fn array_element_klass(&mut self, array: &class_file::ClassFile) -> Result<*const class_file::ClassFile> {
        use std::sync::atomic::Ordering;
        let cached = array.element_klass.load(Ordering::Acquire);
        if !cached.is_null() {
            return Ok(cached);
        }
        if !array.is_array_klass || !array.array_element_is_ref {
            return Err(eyre!("array_element_klass: {} is not an object array", array.get_name()));
        }
        let name = array.get_name();
        let elem = &name[1..];
        let elem = if elem.starts_with('L') && elem.ends_with(';') { &elem[1..elem.len() - 1] } else { elem };
        // SAFETY: the name lives in the Box-pinned array ClassFile.
        let elem: &str = unsafe { &*(elem as *const str) };
        let k = self.get(elem)? as *const class_file::ClassFile;
        array.element_klass.store(k as *mut _, Ordering::Release);
        Ok(k)
    }

    pub fn build_supers(&mut self, classname: &str) -> Result<()> {
        use std::sync::atomic::Ordering;
        use crate::class_loader::class_file::{PRIMARY_SUPER_LIMIT, SUPERS_BUILDING, SUPERS_UNBUILT};

        loop {
            let state = &self.get(classname)?.super_depth;
            match state.load(Ordering::Acquire) {
                SUPERS_UNBUILT => {
                    if state.compare_exchange(SUPERS_UNBUILT, SUPERS_BUILDING,
                            Ordering::AcqRel, Ordering::Acquire).is_ok() {
                        break;
                    }
                }
                SUPERS_BUILDING => std::thread::yield_now(),
                d if (d as usize) <= PRIMARY_SUPER_LIMIT => return Ok(()),
                d => return Err(eyre!("build_supers: corrupt super_depth {} for {}", d, classname)),
            }
        }
        let result = self.build_supers_claimed(classname);
        if result.is_err() {
            if let Ok(c) = self.get(classname) {
                c.super_depth.store(SUPERS_UNBUILT, Ordering::Release);
            }
        }
        result
    }

    /// Body of build_supers; caller holds the SUPERS_BUILDING claim.
    fn build_supers_claimed(&mut self, classname: &str) -> Result<()> {
        use std::sync::atomic::Ordering;
        use crate::class_loader::class_file::PRIMARY_SUPER_LIMIT;
        const LIMIT: u8 = PRIMARY_SUPER_LIMIT as u8;

        let is_interface = self.get(classname)?.is_interface();
        let has_parent = self.get(classname)?.has_parent();

        // ── primary_supers display + super_depth ──
        let (display, my_depth): ([*const class_file::ClassFile; PRIMARY_SUPER_LIMIT], u8) =
            if !has_parent {
                // Object: depth 0, display[0] = self.
                let self_ptr = self.get(classname)? as *const _;
                let mut d = [std::ptr::null(); PRIMARY_SUPER_LIMIT];
                if !is_interface { d[0] = self_ptr; }
                (d, if is_interface { LIMIT } else { 0 })
            } else {
                let parent_name = self.get(classname)?.get_parent_name().to_owned();
                self.build_supers(&parent_name)?; // parent first (display inherits)
                let parent = self.get(&parent_name)?;
                let parent_depth = parent.super_depth.load(Ordering::Acquire);
                let parent_display = parent.primary_supers;
                // A class can be a primary super unless it's an interface (or
                // its chain overflows). my_depth = min(parent_depth+1, LIMIT).
                let raw_depth = (parent_depth as u16) + 1;
                if is_interface || raw_depth >= LIMIT as u16 {
                    // Interface or overflow → secondary-only.
                    (parent_display, LIMIT)
                } else {
                    let my_depth = raw_depth as u8;
                    let self_ptr = self.get(classname)? as *const _;
                    let mut d = parent_display; // copy [0..parent_depth]
                    d[my_depth as usize] = self_ptr;
                    (d, my_depth)
                }
            };

        // ── secondary_supers: all transitive interfaces (+ overflow primaries) ──
        let mut secondaries: Vec<*const class_file::ClassFile> = Vec::new();
        let mut seen: std::collections::HashSet<usize> = std::collections::HashSet::new();
        self.collect_transitive_interfaces(classname, &mut secondaries, &mut seen)?;
        // Overflow primaries: super-chain classes that couldn't fit in the
        // depth-8 display (only when chain is deeper than LIMIT). HotSpot adds
        // these to secondary_supers so they remain checkable.
        if has_parent && my_depth == LIMIT {
            let mut cur = self.get(classname)?.get_parent_name().to_owned();
            loop {
                let c = self.get(&cur)?;
                let cptr = c as *const class_file::ClassFile;
                if !c.is_interface() && seen.insert(cptr as usize) {
                    secondaries.push(cptr);
                }
                if !c.has_parent() { break; }
                cur = c.get_parent_name().to_owned();
            }
        }

        // Publish (under the init path; written once before concurrent reads).
        let class_mut = self.get_mut(classname)?;
        class_mut.primary_supers = display;
        class_mut.secondary_supers = secondaries;
        class_mut.super_depth.store(my_depth, Ordering::Release);
        Ok(())
    }

    /// Collect every transitive superinterface of `classname` (its own
    /// interfaces, their superinterfaces, and interfaces of all superclasses)
    /// as `*const ClassFile`, deduped by pointer.
    fn collect_transitive_interfaces(
        &mut self,
        classname: &str,
        out: &mut Vec<*const class_file::ClassFile>,
        seen: &mut std::collections::HashSet<usize>,
    ) -> Result<()> {
        // Walk this class's directly-declared interfaces + recurse, then walk
        // the superclass chain doing the same.
        let mut cur = classname.to_owned();
        loop {
            let (ifaces, parent, has_parent) = {
                let c = self.get(&cur)?;
                (c.get_interfaces().clone(), c.get_parent_name().to_owned(), c.has_parent())
            };
            for iface in &ifaces {
                let iptr = match self.get(iface) {
                    Ok(c) => c as *const class_file::ClassFile,
                    Err(_) => continue,
                };
                if seen.insert(iptr as usize) {
                    out.push(iptr);
                    // recurse into the interface's own superinterfaces
                    self.collect_transitive_interfaces(iface, out, seen)?;
                }
            }
            if !has_parent { break; }
            cur = parent;
        }
        Ok(())
    }

    /// Two-tier subtype check (HotSpot `is_subtype_of`): is `right` a subtype
    /// of `left`? Returns `Some(bool)` when both are normal classes/interfaces
    /// resolvable to a ClassFile; `None` when either is an array/primitive or
    /// can't be loaded (caller falls back to the legacy string walk). Ensures
    /// both klasses' supers are built, then does the lock-free indexed/cached
    /// check on the receiver (`right`).
    pub fn subtype_check(&mut self, left: &str, right: &str) -> Result<Option<bool>> {
        // Arrays/primitives have no ClassFile super-display; let the caller's
        // existing array/primitive logic handle them.
        if left.starts_with('[') || right.starts_with('[')
            || crate::runtime::types::is_primitive(left)
            || crate::runtime::types::is_primitive(right)
        {
            return Ok(None);
        }
        // Resolve + build both. If either isn't loadable, signal fallback.
        if self.get(left).is_err() || self.get(right).is_err() {
            return Ok(None);
        }
        self.build_supers(left)?;
        self.build_supers(right)?;
        let left_ptr = self.get(left)? as *const class_file::ClassFile;
        let left_depth = match self.get(left)?.super_depth_if_built() {
            Some(d) => d,
            None => return Ok(None),
        };
        let right_cf = self.get(right)?;
        Ok(Some(right_cf.is_subtype_of(left_ptr, left_depth)))
    }

    /// Build `classname`'s vtable and itable once (HotSpot: during linking,
    /// under the class's init lock). Any thread may ask — class init, load,
    /// lazy vtable-slot resolution — so the build runs under load_lock, the
    /// tables are assembled completely off to the side, stored once, and
    /// published by `vtable_built` (Release). Readers that find the flag set
    /// see finished tables that never change again.
    pub fn build_vtable(&mut self, classname: &str) -> Result<()> {
        use std::sync::atomic::Ordering;
        if self.get(classname)?.vtable_built.load(Ordering::Acquire) {
            return Ok(());
        }
        let lock_ptr = &self.load_lock as *const crate::runtime::sync::ReentrantMutex;
        let _guard = unsafe { &*lock_ptr }.lock();
        if self.get(classname)?.vtable_built.load(Ordering::Acquire) {
            return Ok(());
        }
        // Interfaces have no vtable (their methods are selected through the
        // implementor's itable).
        let is_interface = (self.get(classname)?.get_access_flags() & 0x0200) != 0;
        if is_interface {
            self.get(classname)?.vtable_built.store(true, Ordering::Release);
            return Ok(());
        }

        // Start with parent's vtable
        let mut parent: Option<&class_file::ClassFile> = None;
        if self.get(classname)?.has_parent() {
            let parent_name = self.get(classname)?.get_parent_name().to_owned();
            if parent_name != classname {
                self.build_vtable(&parent_name)?;
                // SAFETY: Box-pinned ClassFile whose tables never change once built.
                parent = Some(unsafe { &*(self.get(&parent_name)? as *const class_file::ClassFile) });
            }
        }
        let mut vtable: Vec<class_file::VTableEntry> = parent.map_or(Vec::new(), |p| p.vtable.clone());
        let inherited = vtable.len();
        let mut slots = VTableSlots::default();
        for (i, e) in vtable.iter().enumerate() { slots.entry(slot_key(e.name_symbol(), e.descriptor_symbol())).or_insert(i); }
        // By slot: whether this class declares the method itself.
        let mut declared = vec![false; inherited];

        // Add/override with this class's methods
        // Box-pinned ClassFile (address-stable for the loader's lifetime):
        // detach the borrow so the loop can intern names into the pool.
        let class: &class_file::ClassFile = unsafe { &*(self.get(classname)? as *const class_file::ClassFile) };
        for method in class.get_methods() {
            if method.is_static()
                || method.get_name() == "<init>"
                || method.get_name() == "<clinit>"
                || method.has_polymorphic_signature()
                // HotSpot klassVtable.cpp: "private methods should not need a
                // vtable entry" — a private method never overrides (JVMS §5.4.5)
                // and is always selected directly (§5.4.6). Letting it claim the
                // slot would make a subclass's private method shadow a parent's
                // method under virtual/reflective dispatch.
                || method.is_private()
            {
                continue;
            }
            // Interned (HotSpot Symbol*): call-site guards compare by identity.
            let (method_name, method_desc) = (method.name_symbol().clone(), method.descriptor_symbol().clone());
            debug_assert!(Arc::ptr_eq(&method_name, &self.intern(&method_name)) && Arc::ptr_eq(&method_desc, &self.intern(&method_desc)));
            // The existing slot to override, or a new one.
            let slot = *slots.entry(slot_key(&method_name, &method_desc)).or_insert(vtable.len());
            let entry = class_file::VTableEntry(&**method);
            if slot < vtable.len() {
                vtable[slot] = entry;
                declared[slot] = true;
            } else {
                vtable.push(entry);
                declared.push(true);
            }
        }

        // Miranda methods: add vtable slots for interface methods not yet in vtable.
        // Like HotSpot's get_mirandas() — ensures stable slot numbering for interface methods.
        let interfaces = self.get(classname)?.get_interfaces().clone();
        self.add_miranda_methods(&interfaces, &mut vtable, &mut slots)?;
        declared.resize(vtable.len(), false);

        // Select the others. Resolve from THIS class, not the entry's inherited declaring_class: a
        // miranda entry of a parent's vtable has the PARENT's
        // resolution point (e.g. AbstractCollection), from which only
        // Collection.spliterator is visible — but JVMS §5.4.3.3 requires the
        // maximally-specific superinterface default for THIS class (SubList
        // implements List → List.spliterator, ORDERED). HotSpot recomputes
        // default-method targets per class (defaultMethods.cpp overpass
        // methods). Private methods are excluded from both the vtable (above)
        // and this resolution walk (resolve_virtual_method_ptr) — they never
        // override (JVMS §5.4.5), so a subclass private method can't shadow.
        //
        // What the parent has selected stays (klassVtable::initialize_from_super), unless
        // this class overrides it, or has interfaces that could have another default:
        // a method of a class always comes before those.
        let classname_owned = classname.to_string();
        // SAFETY: the holder outlives its method.
        let is_of_class = |m: &MethodInfo| m.is_native() || m.get_code().is_some() && !unsafe { &*m.holder() }.is_interface();
        for (i, entry) in vtable.iter_mut().enumerate() {
            if declared[i] || i < inherited && (interfaces.is_empty() || is_of_class(entry)) { continue; }
            if let Some(selected) = self.select_virtual_method(&classname_owned, entry.name_symbol(), entry.descriptor_symbol()) {
                *entry = class_file::VTableEntry(selected);
            }
        }
        let itable = self.build_itable(&interfaces, parent, &slots);
        #[cfg(jit)]
        let dispatch = {
            let methods = Vec::from_iter(vtable.iter().map(|e| e.0));
            if cfg!(debug_assertions) {
                for (e, &m) in vtable.iter().zip(&methods) {
                    assert_eq!(Some(m), self.resolve_virtual_method_ptr(&classname_owned, e.get_name(), e.get_descriptor()), "{classname_owned}: {e:?}");
                }
            }
            crate::compiler::runtime::dispatch::DispatchTables::new(methods, &itable)
        };
        // Publish once: the tables are never mutated after the flag is set,
        // so concurrent readers never see a vector being reallocated.
        let cf = self.get_mut(&classname_owned)?;
        if !cf.vtable_built.load(Ordering::Acquire) {
            cf.vtable = vtable;
            cf.itable = itable;
            #[cfg(jit)]
            { cf.dispatch = dispatch; }
            cf.vtable_built.store(true, Ordering::Release);
        }
        Ok(())
    }

    /// HotSpot klassItable::initialize_itable: one offset entry per
    /// transitive superinterface, mapping each of the interface's methods to
    /// the vtable slot that implements it in this class. Every interface
    /// method has a vtable slot here (declared, inherited, default or
    /// miranda — see add_miranda_methods), so the itable is an index map
    /// into the vtable, and that of the parent is right here, too. Missing slots
    /// stay -1 (selected by the slow path).
    fn build_itable(&mut self, interfaces: &[String], parent: Option<&class_file::ClassFile>, slots: &VTableSlots) -> Vec<class_file::ItableEntry> {
        let inherited = parent.map_or(&[][..], |p| &p.itable[..]);
        let mut seen: std::collections::HashSet<usize> = inherited.iter().map(|e| e.iface as usize).collect();
        let mut ifaces: Vec<*const class_file::ClassFile> = Vec::new();
        for name in interfaces {
            let Ok(iface) = self.get(name) else { continue };
            let iface = iface as *const class_file::ClassFile;
            if !seen.insert(iface as usize) { continue; }
            ifaces.push(iface);
            if self.collect_transitive_interfaces(name, &mut ifaces, &mut seen).is_err() { return Vec::new(); }
        }
        ifaces.iter().map(|&ip| {
            // SAFETY: Box-pinned ClassFile, never freed while the loader lives.
            let iface = unsafe { &*ip };
            let slots = iface.get_methods().iter().map(|m| {
                if m.is_static() || m.is_private() || m.get_name() == "<clinit>" {
                    return -1;
                }
                slots.get(&slot_key(m.name_symbol(), m.descriptor_symbol())).map_or(-1, |&i| i as i32)
            }).collect();
            class_file::ItableEntry { iface: ip, slots }
        }).chain(inherited.iter().cloned()).collect()
    }

    pub fn resolve_vtable_slot(
        &mut self,
        classname: &str,
        method_name: &str,
        method_desc: &str,
    ) -> Result<i32> {
        self.build_vtable(classname)?;
        let class = self.get(classname)?;
        for (i, entry) in class.vtable.iter().enumerate() {
            if entry.get_name() == method_name && entry.get_descriptor() == method_desc {
                return Ok(i as i32);
            }
        }
        Err(eyre!(
            "vtable slot not found: {}.{}{}",
            classname,
            method_name,
            method_desc
        ))
    }

    /// Fast path: returns (declaring_class, max_locals, max_stack, code_arc,
    /// is_synchronized, is_static) without cloning MethodInfo. Flags are
    /// cached on CachedMethodCode so the cached push site can avoid a
    /// per-call hierarchy walk.
    #[cfg(test)]
    pub fn get_method_code_fast(
        &mut self,
        classname: &str,
        method_name: &str,
        type_str: &str,
    ) -> Result<Code> {
        self.try_get_method_code_fast(classname, method_name, type_str)
            .ok_or_else(|| eyre!(errors::InternalError::CodeNotFound(
                classname.to_string(), method_name.to_string(), type_str.to_string()
            )))
    }

    /// What a call site enters the method with, if that has bytecode.
    pub(crate) fn linked_code(&mut self, classname: &str, method_name: &str, type_str: &str) -> Option<&'static class_file::CachedMethodCode> {
        let method = self.resolve_method_ptr(classname, method_name, type_str, false)?;
        // SAFETY: methods stay as long as the VM.
        unsafe { &*method }.linked_code()
    }

    /// Like `get_method_code_fast` but also returns the declaring ClassFile
    /// pointer (the resolved method's holder). Frame push needs both the code
    /// AND a `*const ClassFile` for `Frame.class_ptr`; this hands back the
    /// holder we already walked to, so the caller skips a second
    /// `get(&method_class)` DashMap lookup. Returns
    /// (holder_name_arc, max_locals, max_stack, code, is_sync, is_static, class_ptr).
    pub fn get_method_code_and_holder(
        &mut self,
        classname: &str,
        method_name: &str,
        type_str: &str,
    ) -> Result<CodeAndHolder> {
        let mptr = self.resolve_method_ptr(classname, method_name, type_str, false)
            .ok_or_else(|| eyre!(errors::InternalError::CodeNotFound(
                classname.to_string(), method_name.to_string(), type_str.to_string())))?;
        // SAFETY: address-stable Box-pinned MethodInfo.
        let method: &MethodInfo = unsafe { &*mptr };
        let holder = method.holder();
        let code = method.get_code().ok_or_else(|| eyre!(errors::InternalError::CodeNotFound(
            classname.to_string(), method_name.to_string(), type_str.to_string())))?;
        let max_locals = code.get_max_locals();
        let max_stack = code.get_max_stack();
        let code_vec = code.get_code_vec().clone();
        let is_sync = method.is_synchronized();
        let is_static = method.is_static();
        let (interned, class_ptr) = if holder.is_null() {
            (self.intern(classname), std::ptr::null())
        } else {
            let cf = unsafe { &*holder };
            (cf.get_name_arc().clone(), holder)
        };
        // Return the resolved Method* too: every interpreter frame must carry it
        // (HotSpot frame::interpreter_frame_method) so the GC's GenerateOopMap can
        // produce a precise oop map — required by the copying collector and 1:1
        // with HotSpot (no method-less frames).
        Ok((interned, max_locals, max_stack, code_vec, is_sync, is_static, class_ptr, mptr))
    }

    /// Zero-alloc variant: returns None instead of allocating error strings.
    /// Returns (declaring_class, max_locals, max_stack, code, is_synchronized, is_static)
    /// — the access-flag bits are needed by the cached push path so it can
    /// avoid a per-call hierarchy walk to learn whether the method is
    /// synchronized (see CachedMethodCode in class_file.rs).
    #[cfg(test)]
    pub fn try_get_method_code_fast(
        &mut self,
        classname: &str,
        method_name: &str,
        type_str: &str,
    ) -> Option<Code> {
        // Resolve to the stable `*const MethodInfo` (our Method*) and borrow it,
        // instead of `_find_method` which deep-CLONES the whole MethodInfo
        // (Attributes incl. the Code bytes + two Strings) on every call. The
        // profiler showed that clone dominating MethodHandle/concat-heavy
        // workloads. Cloning only the `Arc<Vec<u8>>` code (a refcount bump) and
        // interning the holder name matches what HotSpot does — resolve once to
        // a Method*, read its fields, never copy the bytecode.
        let mptr = self.resolve_method_ptr(classname, method_name, type_str, false)?;
        // SAFETY: resolve_method_ptr returns a pointer into the Box-pinned
        // MethodInfo owned by a Box-pinned ClassFile in `self.classes`; both are
        // address-stable for the loader's lifetime.
        let method: &MethodInfo = unsafe { &*mptr };
        let holder = method.holder();
        let code = method.get_code()?;
        let max_locals = code.get_max_locals();
        let max_stack = code.get_max_stack();
        let code_vec = code.get_code_vec().clone();
        let is_sync = method.is_synchronized();
        let is_static = method.is_static();
        // The declaring class name comes from the method's holder (its real
        // declaring class after the hierarchy walk), matching the old
        // `_find_method` return whose first element was the class it resolved in.
        // Clone the holder's cached Arc<str> name (refcount bump) rather than
        // re-interning through the DashMap + SipHash on every frame push.
        let interned = if holder.is_null() {
            self.intern(classname)
        } else {
            unsafe { &*holder }.get_name_arc().clone()
        };
        Some((interned, max_locals, max_stack, code_vec, is_sync, is_static))
    }

    fn add_miranda_methods(
        &mut self,
        interfaces: &[String],
        vtable: &mut Vec<class_file::VTableEntry>,
        slots: &mut VTableSlots,
    ) -> Result<()> {
        for iface_name in interfaces {
            if let Ok(iface) = self.get(iface_name) {
                // SAFETY: Box-pinned ClassFile, never freed while the loader lives.
                let iface = unsafe { &*(iface as *const class_file::ClassFile) };
                let parent_ifaces = iface.get_interfaces().clone();
                for m in iface.get_methods().iter().filter(|m| !m.is_static() && m.get_name() != "<init>" && m.get_name() != "<clinit>") {
                    if let std::collections::hash_map::Entry::Vacant(slot) = slots.entry(slot_key(m.name_symbol(), m.descriptor_symbol())) {
                        slot.insert(vtable.len());
                        vtable.push(class_file::VTableEntry(&**m));
                    }
                }
                self.add_miranda_methods(&parent_ifaces, vtable, slots)?;
            }
        }
        Ok(())
    }

    pub fn get_method_descriptor_by_slot(&mut self, classname: &str, slot: usize) -> Result<String> {
        let class = self.get(classname)?;
        let methods = class.get_methods();
        if slot < methods.len() {
            Ok(methods[slot].get_descriptor().to_string())
        } else {
            Err(eyre!("Method slot {} out of range for {}", slot, classname))
        }
    }

    pub fn get_method_is_native(
        &mut self,
        classname: &str,
        method_name: &str,
        type_str: &str,
    ) -> Result<(Arc<str>, bool)> {
        // LOCK-FREE cache hit first: method_resolve_cache is a concurrent
        // DashMap and intern() is DashMap-backed too. Taking load_lock before
        // the cache check serialized EVERY interface dispatch across all
        // threads — the Minecraft worker pool spent >80% of its time parked on
        // this mutex (profiled: get_method_is_native → lock_slow).
        let cn = self.intern(classname);
        let mn = self.intern(method_name);
        let ts = self.intern(type_str);
        if let Some(cached) = self.method_resolve_cache.get(&(cn.clone(), mn.clone(), ts.clone())) {
            return Ok((cached.0.clone(), cached.1));
        }
        // Miss: resolve under load_lock (resolution can load classes).
        let lock_ptr = &self.load_lock as *const crate::runtime::sync::ReentrantMutex;
        let _guard = unsafe { &*lock_ptr }.lock();
        // Re-check: another thread may have resolved while we waited.
        if let Some(cached) = self.method_resolve_cache.get(&(cn.clone(), mn.clone(), ts.clone())) {
            return Ok((cached.0.clone(), cached.1));
        }
        // Resolve to the Method* (no clone); declaring class via holder().
        let mptr = self.resolve_method_ptr(classname, method_name, type_str, false)
            .ok_or_else(|| eyre!("MethodNotFound: {}.{}{}", classname, method_name, type_str))?;
        let m = unsafe { &*mptr };
        let is_native = m.is_native();
        let method_class: &str = {
            let h = m.holder();
            if h.is_null() { classname } else { unsafe { &*h }.get_name() }
        };
        let mc = self.intern(method_class);
        self.method_resolve_cache.insert((cn, mn, ts), (mc.clone(), is_native));
        Ok((mc, is_native))
    }

    /// Resolve a method to its STABLE `*const MethodInfo` (our Method*),
    /// walking the class → parent → interface hierarchy exactly like
    /// `_find_method`, but returning the pinned pointer instead of a clone.
    /// The declaring ClassFile is recoverable from the returned method's
    /// `holder()` (set in Step A). This is the `vmtarget` resolver. Used only for direct (static/special) dispatch;
    /// returns None if not found (caller falls back to the string path).
    pub fn resolve_method_ptr(
        &mut self,
        classname: &str,
        method_name: &str,
        type_str: &str,
        allow_abstract: bool,
    ) -> Option<*const MethodInfo> {
        // JVMS §5.4.3.3: walk the ENTIRE superclass chain first, THEN search
        // superinterfaces for the maximally-specific method. A naive DFS that
        // recurses into each class's interfaces before the subclass's own
        // interfaces picks Collection.spliterator() over List.spliterator()
        // for an AbstractList subclass (wrong characteristics), and generally
        // resolves a shadowed default method to the LEAST specific declaration.
        let (name, desc) = (self.intern(method_name), self.intern(type_str));
        let found = self.find_in_superclasses(classname, |class, method| {
            (allow_abstract || method.has_code() || method.is_native())
                && Arc::ptr_eq(&name, method.name_symbol())
                && (method.has_polymorphic_signature()
                    || method_name == "invokeBasic"
                    || (method_name == "invoke" && class.get_name().contains("LambdaForm"))
                    || Arc::ptr_eq(&desc, method.descriptor_symbol()))
        }).ok()?;
        if found.is_some() { return found; }
        // Maximally-specific superinterface method (HotSpot
        // LinkResolver::lookup_method_in_interfaces / defaultMethods.cpp).
        self.resolve_maximally_specific_interface_method(classname, &name, &desc, allow_abstract)
    }

    /// Declaring class of the method a symbolic reference `classname.name desc`
    /// resolves to along the superclass chain (JVMS §5.4.3.3 step 2). Natives
    /// bind to the class that DECLARES them (JNI `Java_<declaring class>_...`),
    /// not to the class named in the reference — e.g. `invokestatic
    /// NativeLibraries$NativeLibraryImpl.findEntry0` resolves to the static
    /// native declared in its superclass `NativeLibrary`.
    pub fn resolve_method_holder(
        &mut self,
        classname: &str,
        method_name: &str,
        type_str: &str,
    ) -> Option<String> {
        let mut cn: String = classname.to_string();
        loop {
            let class = self.get(&cn).ok()?;
            if class.get_methods().iter().any(|m| {
                method_name == m.get_name()
                    && (m.has_polymorphic_signature() || type_str == m.get_descriptor())
            }) {
                return Some(cn);
            }
            if !class.has_parent() {
                return None;
            }
            let parent = class.get_parent_name().to_owned();
            if parent == cn {
                return None;
            }
            cn = parent;
        }
    }

    /// VIRTUAL-dispatch resolver (JVMS §5.4.6 method SELECTION): like
    /// resolve_method_ptr but skips private methods during the superclass walk —
    /// a private method never participates in virtual dispatch, so a subclass's
    /// private `who()` must not shadow a parent's `who()` in the vtable.
    /// Used only for vtable/cached_code population.
    pub fn resolve_virtual_method_ptr(
        &mut self,
        classname: &str,
        method_name: &str,
        type_str: &str,
    ) -> Option<*const MethodInfo> {
        let (name, desc) = (self.intern(method_name), self.intern(type_str));
        self.select_virtual_method(classname, &name, &desc)
    }

    /// `resolve_virtual_method_ptr` for interned names.
    fn select_virtual_method(&mut self, classname: &str, name: &Arc<str>, desc: &Arc<str>) -> Option<*const MethodInfo> {
        let found = self.find_in_superclasses(classname, |_, method| {
            !method.is_private()
                && !method.is_static()
                && Arc::ptr_eq(name, method.name_symbol())
                && Arc::ptr_eq(desc, method.descriptor_symbol())
        }).ok()?;
        found.or_else(|| self.resolve_maximally_specific_interface_method(classname, name, desc, true))
    }

    /// The first method that `is_it` takes, of the class and then its superclasses.
    fn find_in_superclasses(&mut self, classname: &str, is_it: impl Fn(&ClassFile, &MethodInfo) -> bool) -> Result<Option<*const MethodInfo>> {
        // SAFETY: Box-pinned ClassFile, never freed while the loader lives.
        let mut class = unsafe { &*(self.get(classname)? as *const ClassFile) };
        loop {
            if let Some(i) = class.get_methods().iter().position(|m| is_it(class, m)) {
                return Ok(Some(class.methods_ref().method_ptr(i)));
            }
            match self.superclass(class)? {
                Some(parent) => class = parent,
                None => return Ok(None),
            }
        }
    }

    /// Klass::super; loads it the first time.
    fn superclass<'a>(&mut self, class: &'a ClassFile) -> Result<Option<&'a ClassFile>> {
        use std::sync::atomic::Ordering;
        if !class.has_parent() || class.get_parent_name() == class.get_name() { return Ok(None); }
        let mut parent = class.super_klass.load(Ordering::Acquire) as *const ClassFile;
        if parent.is_null() {
            parent = self.get(class.get_parent_name())?;
            class.super_klass.store(parent as *mut _, Ordering::Release);
        }
        // SAFETY: Box-pinned ClassFile, never freed while the loader lives.
        Ok(Some(unsafe { &*parent }))
    }

    /// Memoized "is the CP-resolved method private?" probe for invokevirtual
    /// selection (JVMS §5.4.6: private methods are statically bound to the
    /// resolved class, never the receiver's override). Returns the declaring
    /// class if private, None otherwise. Resolution is immutable per
    /// (class, name, desc) so a first-wins cache is safe.
    pub fn resolved_private_probe(
        &mut self,
        classname: &str,
        method_name: &str,
        type_str: &str,
    ) -> Option<Arc<str>> {
        let key = (self.intern(classname), self.intern(method_name), self.intern(type_str));
        if let Some(cached) = self.private_probe_cache.get(&key) {
            return cached.clone();
        }
        let result: Option<Arc<str>> = self
            .resolve_method_ptr(classname, method_name, type_str, true)
            .and_then(|mptr| {
                let m = unsafe { &*mptr };
                if m.is_private() {
                    let h = m.holder();
                    Some(if h.is_null() { Arc::from(classname) }
                         else { Arc::from(unsafe { &*h }.get_name()) as Arc<str> })
                } else {
                    None
                }
            });
        self.private_probe_cache.insert(key, result.clone());
        result
    }

    /// Memoized transitive-superinterface set (immutable once a class is
    /// loaded, so a plain first-wins cache is safe).
    fn superinterfaces_of(&mut self, classname: &str) -> Arc<Vec<String>> {
        let key = self.intern(classname);
        if let Some(cached) = self.superinterfaces_cache.get(&key) {
            return cached.clone();
        }
        let mut out = Vec::new();
        self.collect_all_superinterfaces(classname, &mut out);
        let arc = Arc::new(out);
        self.superinterfaces_cache.insert(key, arc.clone());
        arc
    }

    /// Collect ALL superinterfaces (transitively, across the whole superclass
    /// chain) of `classname` into `out`, preserving first-seen order.
    fn collect_all_superinterfaces(&mut self, classname: &str, out: &mut Vec<String>) {
        let mut cn = classname.to_string();
        loop {
            let Ok(class) = self.get(&cn) else { return };
            let ifaces = class.get_interfaces_arc();
            let has_parent = class.has_parent();
            let parent = if has_parent { class.get_parent_name().to_owned() } else { String::new() };
            for iface in ifaces.iter() {
                if !out.iter().any(|x| x == &**iface) {
                    out.push(iface.to_string());
                    // Recurse into the interface's own superinterfaces.
                    self.collect_all_superinterfaces(iface, out);
                }
            }
            if !has_parent || parent == cn {
                return;
            }
            cn = parent;
        }
    }

    /// JVMS §5.4.3.3 step 3: among all superinterface methods matching
    /// name+descriptor, select the maximally-specific non-abstract one
    /// (the candidate declared in an interface that no other candidate's
    /// interface extends). Falls back to any abstract match if allowed.
    fn resolve_maximally_specific_interface_method(
        &mut self,
        classname: &str,
        method_name: &Arc<str>,
        type_str: &Arc<str>,
        allow_abstract: bool,
    ) -> Option<*const MethodInfo> {
        let ifaces = self.superinterfaces_of(classname);
        // (declaring interface, method ptr, has_code)
        let mut candidates: Vec<(String, *const MethodInfo, bool)> = Vec::new();
        for iface in ifaces.iter() {
            let Ok(class) = self.get(iface) else { continue };
            let methods = class.get_methods();
            for (i, method) in methods.iter().enumerate() {
                if method.is_static() {
                    continue;
                }
                if Arc::ptr_eq(method_name, method.name_symbol()) && Arc::ptr_eq(type_str, method.descriptor_symbol()) {
                    candidates.push((
                        iface.clone(),
                        class.methods_ref().method_ptr(i),
                        method.has_code(),
                    ));
                }
            }
        }
        if candidates.is_empty() {
            return None;
        }
        // FAST PATH — one candidate (the overwhelmingly common case): no
        // specificity comparison needed. The pairwise pruning below re-walks
        // interface hierarchies; doing that on every polymorphic resolve (under
        // load_lock) serialized Minecraft's worker threads to a crawl.
        if candidates.len() == 1 {
            let c = &candidates[0];
            return if c.2 || allow_abstract { Some(c.1) } else { None };
        }
        // Drop any candidate whose interface is a strict superinterface of
        // another candidate's interface — keep only the most-derived ones.
        // Memoized transitive super-sets (superinterfaces_of).
        let names: Vec<String> = candidates.iter().map(|c| c.0.clone()).collect();
        let supers: Vec<Arc<Vec<String>>> = names.iter()
            .map(|n| self.superinterfaces_of(n)).collect();
        let mut keep = vec![true; candidates.len()];
        for (i, name) in names.iter().enumerate() {
            // A superinterface of another one is LESS specific.
            keep[i] = !supers.iter().enumerate().any(|(j, supers)| i != j && supers.contains(name));
        }
        let maximal: Vec<&(String, *const MethodInfo, bool)> = candidates
            .iter().zip(&keep).filter(|(_, k)| **k).map(|(c, _)| c).collect();
        // Prefer a concrete (default) method among the maximally-specific set.
        if let Some(c) = maximal.iter().find(|c| c.2) {
            return Some(c.1);
        }
        if allow_abstract {
            return maximal.first().map(|c| c.1);
        }
        None
    }

    /// Returns the STABLE
    /// `*const MethodInfo` (our Method*) instead of cloning the whole
    /// MethodInfo (Code bytes + attributes). Mirrors HotSpot's
    /// `InstanceKlass::find_method` returning `Method*` — the method object is
    /// pinned in the class and lookups hand back its address, never a copy.
    /// `allow_abstract = true` (matches get_any_method_by_name_with_index).
    /// SAFETY: the returned pointer is valid for the VM lifetime (MethodInfo is
    /// Box-pinned in the Box-pinned ClassFile, never freed/moved).
    pub fn get_any_method_ptr_with_index(
        &mut self,
        classname: &str,
        method_name: &str,
        type_str: &str,
    ) -> Result<(String, *const MethodInfo, i32)> {
        self.find_method_ptr_with_index(classname, method_name, type_str, true)
            .ok_or_else(|| eyre!("MethodNotFound: {}.{}{}", classname, method_name, type_str))
    }

    /// Pointer-returning twin of `_find_method` (no MethodInfo clone). Walks
    /// class → parent → interfaces exactly like `_find_method`, returning
    /// `(declaring_class, *const MethodInfo, vtable_index)`.
    fn find_method_ptr_with_index(
        &mut self,
        classname: &str,
        method_name: &str,
        type_str: &str,
        allow_abstract: bool,
    ) -> Option<(String, *const MethodInfo, i32)> {
        let class = self.get(classname).ok()?;
        let methods = class.methods_ref();
        for (i, method) in class.get_methods().iter().enumerate() {
            if (allow_abstract || method.has_code() || method.is_native())
                && method_name == method.get_name()
                && (method.has_polymorphic_signature()
                    || method_name == "invokeBasic"
                    || (method_name == "invoke" && classname.contains("LambdaForm"))
                    || type_str == method.get_descriptor())
            {
                let idx = if method.is_static() || method_name == "<init>" { -1 } else { i as i32 };
                return Some((classname.to_string(), methods.method_ptr(i), idx));
            }
        }
        let has_parent = class.has_parent();
        if has_parent {
            let parent_name = self.get(classname).ok()?.get_parent_name().to_owned();
            if let Some(found) =
                self.find_method_ptr_with_index(&parent_name, method_name, type_str, allow_abstract)
            {
                return Some(found);
            }
        }
        None
    }

    /// Pointer-returning twin of `get_any_method_by_name_only` (no clone):
    /// match by name + parameter count (ignoring exact types), for polymorphic
    /// Holder classes. Returns the stable `*const MethodInfo` + its index.
    pub fn get_any_method_ptr_only(
        &mut self,
        classname: &str,
        method_name: &str,
        type_str: &str,
    ) -> Result<(String, *const MethodInfo, i32)> {
        use crate::runtime::jvm::JavaThread;
        let class = self.get(classname)?;
        let methods = class.methods_ref();
        let requested_count = JavaThread::parse_argument_count(type_str).unwrap_or(0);
        for (i, method) in class.get_methods().iter().enumerate() {
            if method.get_name() == method_name {
                let mc = JavaThread::parse_argument_count(method.get_descriptor()).unwrap_or(usize::MAX);
                if mc == requested_count {
                    return Ok((classname.to_string(), methods.method_ptr(i), i as i32));
                }
            }
        }
        let class = self.get(classname)?;
        let has_parent = class.has_parent();
        let interfaces: Vec<String> = class.get_interfaces().iter().map(|s| s.to_string()).collect();
        if has_parent {
            let parent = self.get(classname)?.get_parent_name().to_owned();
            if let Ok(r) = self.get_any_method_ptr_only(&parent, method_name, type_str) {
                return Ok(r);
            }
        }
        for iface in interfaces {
            if let Ok(r) = self.get_any_method_ptr_only(&iface, method_name, type_str) {
                return Ok(r);
            }
        }
        Err(eyre!("Method '{}' not found in '{}'", method_name, classname))
    }

    /// Get Field by Name with Index (for vtable)
    ///
    /// # Arguments
    ///
    /// * `classname` - Class of the field
    /// * `field_name` - Name of the field
    /// * `type_str` - Type of the field (e.g. java/lang/Integer)
    /// * `_increment` - Used for recursion
    ///
    /// # Returns
    ///
    /// Triple as (class: String, method: FieldInfo, index: i32)
    /// where `class` is the name of class where the field was found (can be
    /// `classname` or a parent)
    pub fn get_field_by_name_with_index(
        &mut self,
        classname: &str,
        field_name: &str,
        type_str: &str,
        _increment: usize,
    ) -> Result<(String, FieldInfo, i32)> {
        debug!(
            "get field by name {} {} {}",
            classname, field_name, type_str
        );
        let class = self.get(classname)?;

        let num_fields = class.get_fields().len();

        for i in 0..num_fields {
            let field = class.get_fields().get(i).unwrap();
            debug!("{}", field);

            if field_name == field.get_name() && type_str == field.get_descriptor() {
                return Ok((classname.to_string(), field.clone(), i as i32));
            }
        }

        if class.has_parent() {
            let parent_name = self.get(classname)?.get_parent_name().to_owned();

            self.get_field_by_name_with_index(
                &parent_name,
                field_name,
                type_str,
                _increment + num_fields,
            )
        } else {
            // JVM-injected fields for DirectMethodHandle (access form indices).
            match field_name {
                "AF_GETFIELD" | "AF_PUTFIELD" | "AF_GETSTATIC" | "AF_PUTSTATIC"
                | "AF_GETSTATIC_INIT" | "AF_PUTSTATIC_INIT" => {
                    let fi = FieldInfo::synthetic(field_name, type_str, true);
                    return Ok((classname.to_string(), fi, _increment as i32));
                }
                _ => {}
            }
            Err(eyre!(
                "field not found: {:?} {:?} in {:?}",
                field_name,
                type_str,
                classname
            ))
        }
    }

    // get field ref info as strings
    pub fn resolve_field_ref(
        &mut self,
        classname: &str,
        index: ju2,
    ) -> Result<(Arc<str>, Arc<str>, Arc<str>)> {
        let (s1, s2, s3) = {
            let class = self.get(classname)?;
            match class.resolve_field_ref(index) {
                a @ Ok(_) => a,
                _ => {
                    let has_parent = class.has_parent();
                    if has_parent {
                        let parent_name = class.get_parent_name().to_owned();
                        return self.resolve_field_ref(&parent_name, index);
                    } else {
                        Err(eyre!("field not found: {:?} in {:?}", index, classname))
                    }
                }
            }
        }?;
        let interned = (self.intern(&s1), self.intern(&s2), self.intern(&s3));
        Ok(interned)
    }

    /// Like `resolve_method_ref`, but the caller supplies the holder's
    /// `*const ClassFile` it already has (every invoke site reads
    /// `frame.class_ptr`). This is the cache key HotSpot uses — the resolved
    /// method entry is reached by (holder, cp_index), never by re-hashing the
    /// class name. Skips the per-call `self.get(classname)` that the
    /// name-only `resolve_method_ref` must do just to rebuild this same ptr.
    /// `classname` is still passed through for the cold miss path
    /// (`_resolve_method_ref`, which may load classes).
    pub fn resolve_method_ref_cached(
        &mut self,
        caller_class_ptr: usize,
        classname: &str,
        index: ju2,
    ) -> Result<(Arc<str>, Arc<str>, Arc<str>)> {
        // Cache-HIT fast path WITHOUT the load_lock. method_ref_cache is a
        // DashMap (internally synchronized) and entries are immutable once
        // written, so a hit needs no lock — only the uncached resolution
        // (_resolve_method_ref, which can load classes) does. The lock on every
        // call (including hits) showed as ReentrantMutex::lock in the concat
        // profile, since this runs per invoke* that misses the per-class IC.
        //
        // caller_class_ptr is the holder ptr the caller already has (the cache
        // key, like HotSpot's (holder, cp_index)). A 0 ptr (rare synthetic
        // frame) means "unknown" — derive it by name here so callers don't
        // each branch on null (keeps the invoke arms small / layout-stable).
        let class_ptr = if caller_class_ptr != 0 {
            caller_class_ptr
        } else {
            self.get(classname)? as *const _ as usize
        };
        let key = (class_ptr, index);
        if let Some(cached) = self.method_ref_cache.get(&key) {
            return Ok(cached.clone());
        }
        // Miss: take the lock for the resolution (may trigger class loading).
        let lock_ptr = &self.load_lock as *const crate::runtime::sync::ReentrantMutex;
        let _guard = unsafe { &*lock_ptr }.lock();
        // Re-check under the lock (another thread may have resolved it).
        if let Some(cached) = self.method_ref_cache.get(&key) {
            return Ok(cached.clone());
        }
        let (s1, s2, s3) = self._resolve_method_ref(classname, index)?;
        let interned = (self.intern(&s1), self.intern(&s2), self.intern(&s3));
        self.method_ref_cache.insert(key, interned.clone());
        Ok(interned)
    }

    fn _resolve_method_ref(
        &mut self,
        classname: &str,
        index: ju2,
    ) -> Result<(String, String, String)> {
        let class = self.get(classname)?;

        match class.resolve_method_ref(index) {
            a @ Ok(_) => a,
            e => {
                // check interfaces
                let has_parent = class.has_parent();

                if has_parent {
                    let parent_name = self.get(classname)?.get_parent_name().to_owned();

                    self._resolve_method_ref(&parent_name, index)
                } else {
                    Err(eyre!(
                        "method not found: {:?} in {:?} -> {:?}",
                        index,
                        classname,
                        e
                    ))
                }
            }
        }
    }

    pub fn resolve_method_handle(
        &mut self,
        classname: &str,
        index: ju2,
    ) -> Result<MethodHandleResolved> {
        let class = self.get(classname)?;
        class.resolve_method_handle(index)
    }

    pub fn resolve_method_type(&mut self, classname: &str, index: ju2) -> Result<String> {
        let class = self.get(classname)?;

        match class.resolve_method_type(index) {
            a @ Ok(_) => a,
            e => {
                if class.has_parent() {
                    let parent_name = self.get(classname)?.get_parent_name().to_owned();

                    self.resolve_method_type(&parent_name, index)
                } else {
                    Err(eyre!(
                        "methodtype not found: {:?} in {:?} -> {:?}",
                        index,
                        classname,
                        e
                    ))
                }
            }
        }
    }

    pub fn resolve_string(&mut self, classname: &str, index: ju2) -> Result<String> {
        let class = self.get(classname)?;

        match class.resolve_name(index) {
            a @ Ok(_) => a,
            e => {
                if class.has_parent() {
                    let parent_name = self.get(classname)?.get_parent_name().to_owned();

                    self.resolve_string(&parent_name, index)
                } else {
                    Err(eyre!(
                        "string not found: {:?} in {:?} -> {:?}",
                        index,
                        classname,
                        e
                    ))
                }
            }
        }
    }

    pub fn has_class(&self, name: &str) -> bool {
        self.classes_by_name.contains_key(name)
    }

    /// SystemDictionary::find_instance_or_array_klass: a class by its internal
    /// name if it is loaded. For any thread.
    pub(crate) fn find_loaded_class(&self, name: &str) -> Option<&ClassFile> {
        let id = *self.classes_by_name.get(name)?;
        Some(self.get_by_id(id))
    }

    #[inline(always)]
    pub fn get_by_id(&self, id: u32) -> &ClassFile {
        let class = &*self.classes.read().unwrap()[id as usize] as *const ClassFile;
        // The loader owns this box until teardown, independent of index growth.
        unsafe { &*class }
    }

    #[inline(always)]
    pub fn get_by_id_mut(&mut self, id: u32) -> &mut ClassFile {
        let class = &mut *self.classes.write().unwrap()[id as usize] as *mut ClassFile;
        // As with get_by_id, dropping the index lock leaves the box in place.
        unsafe { &mut *class }
    }

    /// `Klass::compute_modifier_flags` for any mirror kind (the value HotSpot
    /// stores in `java.lang.Class.modifiers` and returns from
    /// `JVM_GetClassModifiers`):
    ///   primitive/void            -> ABSTRACT | FINAL | PUBLIC   (create_basic_type_mirror)
    ///   primitive-element array   -> ABSTRACT | FINAL | PUBLIC   (TypeArrayKlass)
    ///   object-element array      -> (bottom element's PUBLIC/PRIVATE/PROTECTED)
    ///                                | ABSTRACT | FINAL          (ObjArrayKlass)
    ///   instance class            -> InstanceKlass::compute_modifier_flags
    pub fn mirror_modifier_flags(&mut self, class_name: &str) -> Result<i32> {
        if crate::runtime::types::is_primitive(class_name) {
            return Ok(BASIC_TYPE_MIRROR_MODIFIERS);
        }
        if let Some(stripped) = class_name.strip_prefix('[') {
            let bottom = stripped.trim_start_matches('[');
            let element_access = match bottom.strip_prefix('L').and_then(|b| b.strip_suffix(';')) {
                Some(elem_name) => self.get(elem_name)?.compute_modifier_flags(),
                None => BASIC_TYPE_MIRROR_MODIFIERS,
            };
            return Ok((element_access & (ACC_PUBLIC | ACC_PRIVATE | ACC_PROTECTED)) | ACC_ABSTRACT | ACC_FINAL);
        }
        Ok(self.get(class_name)?.compute_modifier_flags())
    }

    pub fn get(&mut self, name: &str) -> Result<&ClassFile> {
        // Fast path: direct index lookup
        if let Some(id_ref) = self.classes_by_name.get(name) {
            return Ok(self.get_by_id(*id_ref));
        }

        // Normalize name (strip L...;)
        let raw = dotclass_to_class(name);
        let normalized: &str = if raw.starts_with('L') && raw.ends_with(';') {
            &raw[1..raw.len() - 1]
        } else {
            &raw
        };

        if let Some(id_ref) = self.classes_by_name.get(normalized) {
            return Ok(self.get_by_id(*id_ref));
        }

        self.load_class(normalized)?;

        if let Some(id_ref) = self.classes_by_name.get(normalized) {
            return Ok(self.get_by_id(*id_ref));
        }
        Err(eyre!("class {:?} not found", normalized))
    }

    pub fn get_mut(&mut self, name: &str) -> Result<&mut ClassFile> {
        let name_owned = dotclass_to_class(name);
        if !self.classes_by_name.contains_key(&name_owned) {
            self.load_class(&name_owned)?;
        }

        let id = self.classes_by_name.get(&name_owned).map(|id| *id);
        if let Some(id) = id {
            return Ok(self.get_by_id_mut(id));
        }
        Err(eyre!("class {:?} not found using get_mut", name_owned))
    }

    /// Add a synthetic instance field to a class (for JVM-injected fields like BMH_SPECIES)
    /// Inject JVM-internal instance fields at class load time (like HotSpot's
    /// ClassFileParser::inject_fields). Must be called BEFORE field_layout.
    /// Instance size is fixed at this point and never changes (same as HotSpot).
    fn inject_vm_fields(class: &mut ClassFile) {
        match class.get_name() {
            // HotSpot injects vmindex (intptr_t) for resolved member dispatch.
            // HotSpot's vmtarget lives on the linked ResolvedMethodName; we
            // inject it directly on MemberName as our Method* slot (a long
            // holding a *const MethodInfo).
            "java/lang/invoke/MemberName" => {
                // Both hold RAW non-oop longs (vmindex = a slot/vtable index;
                // vmtarget = a *const MethodInfo). Declare them `J` so they are NOT
                // in oop_offsets — a moving GC must never follow them as oops.
                class.add_synthetic_instance_field_typed("vmindex", "J");
                class.add_synthetic_instance_field_typed("vmtarget", "J");
            }
            // The Method*, raw too.
            "java/lang/invoke/ResolvedMethodName" => class.add_synthetic_instance_field_typed("vmtarget", "J"),
            // HotSpot injects java.lang.Class.klass (the mirror's Klass*, null
            // for primitive mirrors). Raw `J`, not an oop: the GC never follows it.
            "java/lang/Module" => class.add_synthetic_instance_field_typed("module_entry", "J"),
            "java/lang/ClassLoader" => class.add_synthetic_instance_field_typed("loader_data", "J"),
            "java/lang/Class" => {
                class.add_synthetic_instance_field_typed("klass", "J");
            }
            _ => {}
        }
    }

    /// Add a synthetic static field to a class (for JVM-injected static fields like BMH_SPECIES)
    pub fn add_synthetic_static_field(&mut self, classname: &str, field_name: &str) -> Result<()> {
        let class = self.get_mut(&crate::utils::dotclass_to_class(classname))?;
        class.add_synthetic_static_field(field_name);
        Ok(())
    }

    pub fn get_static_field_offset(&mut self, classname: &str, field_name: &str) -> Result<i64> {
        let class = self.get(&dotclass_to_class(classname))?;
        class.get_static_field_offset(field_name)
    }

    pub fn find_static_field_declaring_class(
        &mut self,
        classname: &str,
        field_name: &str,
    ) -> Result<String> {
        let mut search = classname.to_string();
        loop {
            let class = self.get(&search)?;
            let has_field = class
                .get_fields()
                .iter()
                .any(|f| f.is_static() && f.get_name() == field_name);
            if has_field {
                return Ok(search);
            }
            // Search interfaces for the static field
            let interfaces = class.get_interfaces_arc();
            let parent = if class.has_parent() {
                Some(class.get_parent_name().to_owned())
            } else {
                None
            };

            for iface in interfaces.iter() {
                if let Ok(found) = self.find_static_field_declaring_class(iface, field_name) {
                    return Ok(found);
                }
            }

            if let Some(p) = parent {
                search = p;
            } else {
                return Err(eyre!(
                    "static field '{}' not found in hierarchy of '{}'",
                    field_name,
                    classname
                ));
            }
        }
    }

    #[cfg(test)]
    pub fn get_static_field_by_offset(
        &mut self,
        classname: &str,
        offset: i64,
    ) -> Result<FieldInfo> {
        let class = self.get(&dotclass_to_class(classname))?;
        class.get_static_field_by_offset(offset)
    }

    /// The instance field layout of a class, computed on first use and fixed
    /// from then on (ClassFileParser::layout_fields).
    pub fn field_layout(&mut self, classname: &str) -> Result<&class_file::FieldLayout> {
        // SAFETY: the loader owns this box until teardown.
        let class = unsafe { &*(self.get(classname)? as *const ClassFile) };
        if class.field_layout_if_built().is_none() {
            let super_layout = if class.has_parent() { Some(self.field_layout(class.get_parent_name())?) } else { None };
            let fields: Vec<(&str, &str, bool)> = class.get_fields().iter()
                .filter(|f| !f.is_static())
                .map(|f| (f.get_name(), f.get_descriptor(), f.is_volatile()))
                .collect();
            let layout = class_file::FieldLayout::build(super_layout, class.get_name(), &fields);
            let superclass = if class.has_parent() { Some(self.get(class.get_parent_name())?) } else { None };
            class.has_finalizer.store(class.needs_finalizer(superclass), std::sync::atomic::Ordering::Release);
            class.set_field_layout(layout);
        }
        Ok(class.field_layout())
    }

    /// The offset Unsafe uses for the named instance field of a class or of its
    /// superclasses: its place in the object.
    pub fn get_field_offset(&mut self, classname: &str, field_name: &str) -> Result<i64> {
        self.field_layout(&dotclass_to_class(classname))?
            .find_field_by_name(field_name)
            .map(|f| f.offset() as i64)
            .ok_or_else(|| eyre!("get_field_offset: field '{}' not found in '{}'", field_name, classname))
    }

    pub fn is_cloneable(&mut self, classname: &str) -> Result<bool> {
        if classname.starts_with("[") {
            return Ok(true);
        }
        self.has_interface("java/lang/Cloneable", classname)
    }

    // does right implements left ?
    pub fn has_interface(&mut self, left: &str, right: &str) -> Result<bool> {
        if left == right {
            return Ok(true);
        }

        let right_class = self.get(right)?;

        let right_interfaces = right_class.get_interfaces_arc();

        for interface in right_interfaces.iter() {
            if self.has_interface(left, interface)? {
                return Ok(true);
            }
        }

        let right_class = self.get(right)?;

        if right_class.has_parent() {
            let parent_name = self.get(right)?.get_parent_name().to_owned();

            self.has_interface(left, &parent_name)
        } else {
            Ok(false)
        }
    }

    pub fn is_method_native(
        &mut self,
        classname: &str,
        method_name: &str,
        method_type: &str,
    ) -> Result<bool> {
        // Read is_native through the Method* — no MethodInfo clone.
        let mptr = self.resolve_method_ptr(classname, method_name, method_type, false)
            .ok_or_else(|| eyre!("MethodNotFound: {}.{}{}", classname, method_name, method_type))?;
        Ok(unsafe { &*mptr }.is_native())
    }

    pub fn get_static_field(&mut self, classname: &str, field_name: &str) -> Result<types::Slot> {
        let class = self.get(classname)?;

        match class.get_static_field(field_name) {
            Ok(v) => Ok(*v),
            _ => {
                let interfaces = class.get_interfaces_arc();
                let has_parent = class.has_parent();

                // Search interfaces for static fields (JVM spec: interfaces can declare static fields)
                for iface in interfaces.iter() {
                    if let Ok(v) = self.get_static_field(iface, field_name) {
                        return Ok(v);
                    }
                }

                if has_parent {
                    let parent_name = self.get(classname)?.get_parent_name().to_owned();
                    self.get_static_field(&parent_name, field_name)
                } else {
                    Err(eyre!(
                        "static field not found: {:?} in {:?}",
                        field_name,
                        classname
                    ))
                }
            }
        }
    }
}

#[cfg(test)]
mod offset_tests {
    use super::*;

    fn make_loader() -> ClassLoader {
        ClassLoader::new()
    }

    #[test]
    fn test_buffer_field_offsets_consistent() {
        let mut loader = make_loader();
        loader.load_class("java/nio/Buffer").unwrap();

        let mark = loader.get_field_offset("java/nio/Buffer", "mark").unwrap();
        let position = loader
            .get_field_offset("java/nio/Buffer", "position")
            .unwrap();
        let limit = loader.get_field_offset("java/nio/Buffer", "limit").unwrap();
        let capacity = loader
            .get_field_offset("java/nio/Buffer", "capacity")
            .unwrap();
        let address = loader
            .get_field_offset("java/nio/Buffer", "address")
            .unwrap();

        println!(
            "Buffer: mark={} position={} limit={} capacity={} address={}",
            mark, position, limit, capacity, address
        );

        // Verify round-trip: offset -> field name
        let f = loader.field_layout("java/nio/Buffer").unwrap().find_entry_by_offset(mark).unwrap().name.to_string();
        assert_eq!(f, "mark");
        let f = loader.field_layout("java/nio/Buffer").unwrap().find_entry_by_offset(address).unwrap().name.to_string();
        assert_eq!(f, "address");
    }

    #[test]
    fn test_aqs_field_offsets_no_collision() {
        let mut loader = make_loader();
        loader
            .load_class("java/util/concurrent/locks/ReentrantReadWriteLock$Sync")
            .unwrap();

        let state = loader
            .get_field_offset(
                "java/util/concurrent/locks/AbstractQueuedLongSynchronizer",
                "state",
            )
            .unwrap();

        // Resolve from Sync — must still find "state", not a Sync field
        let f = loader.field_layout("java/util/concurrent/locks/ReentrantReadWriteLock$Sync").unwrap().find_entry_by_offset(state).unwrap().name.to_string();
        assert_eq!(
            f,
            "state",
            "offset {} resolved to '{}' not 'state'",
            state,
            f
        );
    }

    #[test]
    fn test_directbytebuffer_field_offsets() {
        let mut loader = make_loader();
        loader.load_class("java/nio/DirectByteBuffer").unwrap();

        let address = loader
            .get_field_offset("java/nio/Buffer", "address")
            .unwrap();

        // Must resolve correctly from DirectByteBuffer
        let f = loader.field_layout("java/nio/DirectByteBuffer").unwrap().find_entry_by_offset(address).unwrap().name.to_string();
        assert_eq!(
            f,
            "address",
            "offset {} resolved to '{}'",
            address,
            f
        );
    }

    #[test]
    fn test_static_field_offset_roundtrip() {
        let mut loader = make_loader();
        loader.load_class("java/lang/Thread").unwrap();

        let offset = loader
            .get_static_field_offset("java/lang/Thread", "MAX_PRIORITY")
            .unwrap();
        let f = loader
            .get_static_field_by_offset("java/lang/Thread", offset)
            .unwrap();
        assert_eq!(f.get_name(), "MAX_PRIORITY");
    }

    #[test]
    fn test_hidden_class_mirror_name_roundtrip() {
        use crate::utils::{class_to_dotclass, dotclass_to_class};
        let hidden = "java/lang/invoke/BoundMethodHandle$Species_L/12345";
        let dot_form = class_to_dotclass(hidden);
        let back = dotclass_to_class(&dot_form);
        assert_eq!(back, hidden);
    }

    #[test]
    fn test_synthetic_field_is_static() {
        let mut loader = make_loader();
        loader.load_class("java/lang/Thread").unwrap();
        loader
            .add_synthetic_static_field("java/lang/Thread", "BMH_SPECIES")
            .unwrap();
        let offset = loader.get_static_field_offset("java/lang/Thread", "BMH_SPECIES");
        assert!(
            offset.is_ok(),
            "synthetic static field should be findable: {:?}",
            offset.err()
        );
    }

    #[test]
    fn test_putstatic_getstatic_species_l() {
        // Simulates: BoundMethodHandle.<clinit> does putstatic Species_L.BMH_SPECIES
        // Then later getstatic Species_L.BMH_SPECIES should return the same value
        let mut loader = make_loader();
        loader
            .load_class("java/lang/invoke/BoundMethodHandle$Species_L")
            .unwrap();

        // Verify Species_L has BMH_SPECIES declared as static
        let offset = loader.get_static_field_offset(
            "java/lang/invoke/BoundMethodHandle$Species_L",
            "BMH_SPECIES",
        );
        assert!(
            offset.is_ok(),
            "Species_L should have BMH_SPECIES static field: {:?}",
            offset.err()
        );

        // Simulate putstatic: write a value
        let test_val = types::Slot::int(12345);
        loader
            .get_mut("java/lang/invoke/BoundMethodHandle$Species_L")
            .unwrap()
            .put_static_field("BMH_SPECIES", test_val)
            .unwrap();

        // Simulate getstatic: read it back via loader (searches parent chain)
        let read_val = loader
            .get_static_field(
                "java/lang/invoke/BoundMethodHandle$Species_L",
                "BMH_SPECIES",
            )
            .unwrap();
        assert_eq!(
            read_val, test_val,
            "getstatic should return what putstatic wrote"
        );
    }

    #[test]
    fn test_getstatic_does_not_find_parent_value() {
        // In HotSpot: getstatic Species_L.BMH_SPECIES reads from Species_L only,
        // NOT from BoundMethodHandle (parent). Each class has its own static field.
        let mut loader = make_loader();
        loader
            .load_class("java/lang/invoke/BoundMethodHandle$Species_L")
            .unwrap();

        // Write to Species_L
        loader
            .get_mut("java/lang/invoke/BoundMethodHandle$Species_L")
            .unwrap()
            .put_static_field("BMH_SPECIES", types::Slot::int(111))
            .unwrap();

        // Read from Species_L — should get 111
        let val = loader
            .get_static_field(
                "java/lang/invoke/BoundMethodHandle$Species_L",
                "BMH_SPECIES",
            )
            .unwrap();
        assert_eq!(val, types::Slot::int(111));
    }

    #[test]
    fn test_species_ll_bmh_species_field_resolution() {
        let mut loader = make_loader();
        loader
            .load_class("java/lang/invoke/BoundMethodHandle$Species_LL")
            .unwrap();

        let result = loader.get_field_by_name_with_index(
            "java/lang/invoke/BoundMethodHandle$Species_LL",
            "BMH_SPECIES",
            "Ljava/lang/invoke/BoundMethodHandle$SpeciesData;",
            0,
        );
        assert!(
            result.is_ok(),
            "BMH_SPECIES field resolution failed: {:?}",
            result.err()
        );
        let (class, field, _idx) = result.unwrap();
        assert_eq!(field.get_name(), "BMH_SPECIES");
        assert!(field.is_static(), "BMH_SPECIES must be static");
        println!("BMH_SPECIES found on class: {}", class);
    }

    #[test]
    fn test_find_bootstrap_class_loads_species_ll() {
        // Simulates BootLoader.loadClassOrNull path
        let mut loader = make_loader();
        let dotname = "java.lang.invoke.BoundMethodHandle$Species_LL";
        let slashname = crate::utils::dotclass_to_class(dotname);
        assert_eq!(slashname, "java/lang/invoke/BoundMethodHandle$Species_LL");
        let result = loader.load_class(&slashname);
        assert!(result.is_ok(), "load_class failed: {:?}", result.err());
    }

    #[test]
    fn test_species_ll_static_field_initialized_after_load() {
        // After loading, BMH_SPECIES should be in static_fields (default null)
        let mut loader = make_loader();
        loader
            .load_class("java/lang/invoke/BoundMethodHandle$Species_LL")
            .unwrap();
        let class = loader
            .get("java/lang/invoke/BoundMethodHandle$Species_LL")
            .unwrap();
        let has_field = class.get_static_field("BMH_SPECIES");
        assert!(
            has_field.is_ok(),
            "BMH_SPECIES not in static_fields: {:?}",
            has_field.err()
        );
    }
}

#[cfg(test)]
mod hidden_class_tests {
    use super::*;

    /// Only its own name finds a hidden class.
    #[test]
    fn test_hidden_class_is_not_found_by_its_original_name() {
        let mut loader = ClassLoader::new();
        let mut hidden = ClassBox::new(ClassFile::create_array("a/Shape".to_string()).unwrap()).unwrap();
        hidden.set_name("a/Shape/30671".to_string());
        loader.publish("a/Shape/30671".to_string(), hidden);

        assert_eq!(loader.get("a/Shape/30671").unwrap().get_name(), "a/Shape/30671");
        assert!(loader.get("a/Shape").is_err());
    }
}

#[cfg(test)]
mod intern_tests {
    use super::*;

    #[test]
    fn test_intern_returns_same_arc() {
        let loader = ClassLoader::new();
        let a = loader.intern("java/lang/Object");
        let b = loader.intern("java/lang/Object");
        // Same Arc<str> instance (pointer equality)
        assert!(std::sync::Arc::ptr_eq(&a, &b));
    }

    #[test]
    fn test_intern_different_strings() {
        let loader = ClassLoader::new();
        let a = loader.intern("java/lang/String");
        let b = loader.intern("java/lang/Integer");
        assert!(!std::sync::Arc::ptr_eq(&a, &b));
        assert_eq!(&*a, "java/lang/String");
        assert_eq!(&*b, "java/lang/Integer");
    }

    #[test]
    fn test_get_method_code_fast_caches() {
        let mut loader = ClassLoader::new();
        loader.load_class("java/lang/Object").unwrap();
        // First call resolves
        let result =
            loader.get_method_code_fast("java/lang/Object", "toString", "()Ljava/lang/String;");
        assert!(result.is_ok());
        // Second call uses cache
        let result2 =
            loader.get_method_code_fast("java/lang/Object", "toString", "()Ljava/lang/String;");
        assert!(result2.is_ok());
    }

    #[test]
    fn test_parse_argument_count() {
        assert_eq!(
            crate::runtime::jvm::JavaThread::parse_argument_count("()V").unwrap(),
            0
        );
        assert_eq!(
            crate::runtime::jvm::JavaThread::parse_argument_count("(I)V").unwrap(),
            1
        );
        assert_eq!(
            crate::runtime::jvm::JavaThread::parse_argument_count("(IJ)V").unwrap(),
            2
        );
        assert_eq!(
            crate::runtime::jvm::JavaThread::parse_argument_count("(Ljava/lang/String;I)V").unwrap(),
            2
        );
        assert_eq!(
            crate::runtime::jvm::JavaThread::parse_argument_count("([I[J)V").unwrap(),
            2
        );
    }
}
