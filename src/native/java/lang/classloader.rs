use crate::utils::{class_to_dotclass, ju4};
use crate::{
  class_loader::class_file::ClassFile,
  runtime::{
    errors,
    jvm::*,
    types::{self},
  },
  utils::dotclass_to_class,
};
use crate::class_loader::format_check::{Definer, Origin};
use crate::class_loader::class_space::ClassBox;
use crate::class_loader::dictionary::namesake;
use crate::class_loader::loader::log_class_load;
use color_eyre::eyre::{eyre, Result};

/// Defines a class of `loader`.
struct LoaderDefiner<'a> { thread: &'a mut JavaThread, loader: GcRoot }

impl Definer for LoaderDefiner<'_> {
  fn is_identifier(&mut self, code: u32, is_first: bool) -> bool {
    let method = if is_first { "isJavaIdentifierStart" } else { "isJavaIdentifierPart" };
    let answer = self.thread.call_and_resolve_method("java/lang/Character", method, "(I)Z", &[types::Slot::int(code as i32)]);
    self.thread.pending_exception.take().is_none() && answer.is_ok_and(|answer| answer.as_int() != 0)
  }

  fn load_interface(&mut self, class: &str, interface: &str) -> Result<()> {
    self.thread.resolve_interface(class, interface, &self.loader)
  }
}

impl JavaThread {
  /// Link-time native lookup (HotSpot NativeLookup): selects the handler
  /// once per call site; the site caches the returned entry.
  #[allow(unused_variables)]
  pub(crate) fn lookup_java_lang_classloader(_class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::NativeFn {
    match (name, type_str) {
      ("findBootstrapClass", "(Ljava/lang/String;)Ljava/lang/Class;") => Self::nat_classloader_find_bootstrap_class,
      ("defineClass0", "(Ljava/lang/ClassLoader;Ljava/lang/Class;Ljava/lang/String;[BIILjava/security/ProtectionDomain;ZILjava/lang/Object;)Ljava/lang/Class;") => Self::nat_classloader_define_class0,
      ("defineClass2", "(Ljava/lang/ClassLoader;Ljava/lang/String;Ljava/nio/ByteBuffer;IILjava/security/ProtectionDomain;Ljava/lang/String;)Ljava/lang/Class;") => Self::nat_classloader_define_class2,
      ("findLoadedClass0", "(Ljava/lang/String;)Ljava/lang/Class;") => Self::nat_classloader_find_loaded_class0,
      // HotSpot: ClassLoader.c Java_java_lang_ClassLoader_defineClass1
      ("defineClass1", "(Ljava/lang/ClassLoader;Ljava/lang/String;[BIILjava/security/ProtectionDomain;Ljava/lang/String;)Ljava/lang/Class;") => Self::nat_classloader_define_class1,
      ("retrieveDirectives", "()Ljava/lang/AssertionStatusDirectives;") => Self::nat_classloader_retrieve_directives,
      _ => Self::nat_classloader,
    }
  }

  /// `("findBootstrapClass", "(Ljava/lang/String;)Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_classloader_find_bootstrap_class(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_find_bootstrap_class(args)
  }

  /// `("defineClass0", "(Ljava/lang/ClassLoader;Ljava/lang/Class;Ljava/lang/String;[BIILjava/security/ProtectionDomain;ZILjava/lang/Object;)Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_classloader_define_class0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_define_class0(args)
  }

  /// `("defineClass2", "(Ljava/lang/ClassLoader;Ljava/lang/String;Ljava/nio/ByteBuffer;IILjava/security/ProtectionDomain;Ljava/lang/String;)Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_classloader_define_class2(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_define_class2(args)
  }

  /// `("findLoadedClass0", "(Ljava/lang/String;)Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_classloader_find_loaded_class0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // JVM_FindLoadedClass
    if args.params[0].is_null() { return Ok(types::Slot::NULL); }
    let class = crate::utils::dotclass_to_class(&vm!(self, heap).get_string(args.params[0].as_ref())?);
    Ok(types::Slot::obj_ref(self.find_loaded_class(args.recv().as_ref(), &class)?.unwrap_or(0)))
  }

  /// `("retrieveDirectives", "()Ljava/lang/AssertionStatusDirectives;")`: JavaAssertions::createAssertionStatusDirectives
  fn nat_classloader_retrieve_directives(&mut self, _: &crate::native::native_args::NativeArgs, _: &str, _: &str, _: &str) -> Result<types::Slot> {
    const DIRECTIVES: &str = "java/lang/AssertionStatusDirectives";
    self.init_class(DIRECTIVES)?;
    let assertions = &crate::runtime::arguments::arguments().assertions;
    let directives = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), DIRECTIVES)?;
    for (list, names_field, enabled_field) in [(&assertions.packages, "packages", "packageEnabled"), (&assertions.classes, "classes", "classEnabled")] {
      let mut names = vec![];
      for (name, _) in list { names.push(types::Slot::obj_ref(vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &class_to_dotclass(name))?)); }
      let names = vm!(self, heap).alloc_array("java/lang/String", names, list.len())?;
      let enabled = vm!(self, heap).alloc_array("boolean", list.iter().map(|(_, enable)| types::Slot::int(*enable as i32)).collect(), list.len())?;
      let directives = vm!(self, heap).get_obj_view(directives)?;
      directives.put_field(names_field, types::Slot::obj_ref(names))?;
      directives.put_field(enabled_field, types::Slot::obj_ref(enabled))?;
    }
    vm!(self, heap).get_obj_view(directives)?.put_field("deflt", types::Slot::int(assertions.user_default as i32))?;
    Ok(types::Slot::obj_ref(directives))
  }

  /// `("defineClass1", "(Ljava/lang/ClassLoader;Ljava/lang/String;[BIILjava/security/ProtectionDomain;Ljava/lang/String;)Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_classloader_define_class1(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_define_class1(args)
  }

  /// `_`
  #[allow(unused_variables, unreachable_code)]
  fn nat_classloader(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Err(eyre!(errors::InternalError::NativeNotImplemented(
            "java/lang/ClassLoader".to_string(),
            name.to_owned(),
            type_str.to_owned()
          )))
  }

  /// The class that `loader` has found or defined.
  pub(crate) fn find_loaded_class(&mut self, loader: ju4, class: &str) -> Result<Option<ju4>> {
    match self.dictionary_of(loader)?.find(class) {
      Some(known) => vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), &known).map(Some),
      None => self.find_defined_class(loader, class),
    }
  }

  fn exec_native_find_bootstrap_class(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let str_ref = args.params[0].as_ref();
    let classname = dotclass_to_class(&vm!(self, heap).get_string(str_ref)?);

    // HotSpot: Java_java_lang_ClassLoader_findBootstrapClass runs verifyClassname
    // before JVM_FindClassFromBootLoader. Crucially, ClassLoader.loadClass NEVER
    // yields array classes — an array name reaches loadClass only from user code
    // and must surface as ClassNotFoundException (array classes are created solely
    // by Class.forName / anewarray / reflection, never by loadClass). Our
    // load_class() would happily fabricate an array ClassFile for "[I",
    // "[Ljava/lang/String;", etc., making loadClass return a class where the real
    // JVM throws CNFE (Mauve ClassLoader.loadClass checks 13-15). Reject array
    // names here (return null → the Java loadClass path throws CNFE). Non-array
    // malformed names already fall through to a plain "ClassNotFoundException"
    // eyre error, which report_to_exception maps to a catchable CNFE.
    if classname.starts_with('[') || crate::runtime::types::is_primitive(&classname) { return Ok(types::Slot::NULL); }
    let ret_value = match vm!(self, class_loader).find_boot(&classname)? {
      Some(known) => types::Slot::obj_ref(vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), &known)?),
      None => types::Slot::NULL,
    };
    Ok(ret_value)
  }

  //static native Class<?> defineClass0(ClassLoader loader,
  //                                Class<?> lookup,
  //                                String name,
  //                                byte[] b, int off, int len,
  //                                ProtectionDomain pd,
  //                                boolean initialize,
  //                                int flags,
  //                                Object classData);
  //
  fn exec_native_define_class0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {

    let class_data = args.params[9]; // may be null
    let flags = args.params[8].as_int();
    let initialize = args.params[7].as_int() != 0;

    let protection_domain = self.gc_root(args.params[6].as_ref()); // may be null
    let len = args.params[5].as_int() as usize;
    let off = args.params[4].as_int() as usize;
    let _byte_array_ref = self.non_null_ref(args.params[3].as_ref())?;
    let name_ref = args.params[2].as_ref();
    let lookup_ref = args.params[1].as_ref(); // lookup (context) class, may be null

    let options = [args.params[0].as_ref(), lookup_ref, _byte_array_ref, name_ref, class_data.as_ref()].map(|r| self.gc_root(r));
    // JVM_LookupDefineClass: a nestmate is in the nest of the lookup class.
    const NESTMATE_CLASS: i32 = 0x1;
    let dynamic_nest_host = if flags & NESTMATE_CLASS != 0 { Some(self.nest_host_of(lookup_ref)?) } else { None };
    let [loader, lookup_ref, _byte_array_ref, name_ref, class_data] = options.map(|r| r.get());

    let name = dotclass_to_class(&vm!(self, heap).get_string(name_ref)?);

    let data = vm!(self, heap).get_array_view(_byte_array_ref)?.bytes()[off..off + len].to_vec();

    const HIDDEN_CLASS: i32 = 0x2;
    let (lookup, class_data, loader) = (self.gc_root(lookup_ref), self.gc_root(class_data), self.gc_root(loader));
    let mut new_class_file = ClassBox::new(self.parse_class(&data, Some(&name), loader.get(), flags & HIDDEN_CLASS != 0)?)?;
    let data = class_data;
    let class_loader_slot = self.link_to_loader(&mut new_class_file, types::Slot::obj_ref(loader.get()))?;
    let (lookup_ref, class_data) = (lookup.get(), types::Slot::obj_ref(data.get()));

    // HIDDEN_CLASS (MethodHandleNatives / Lookup.ClassOption = 0x2): HotSpot
    // ALWAYS mangles a hidden class's name to a unique "<name>+<suffix>"
    // (external form "<name>/<suffix>", JEP 371) and re-points its this_class
    // CP entry to it. Mangling only on a name clash left the FIRST hidden class
    // under the bare name, so later same-named hidden classes' self-references
    // (this_class) resolved to that first class — JDK 25 StringConcatFactory
    // then ran another concat shape's helpers with mismatched arguments.
    let name = if (flags & HIDDEN_CLASS) != 0 {
      let name = new_class_file.unique_name(&name);
      new_class_file.set_hidden_name(name.clone())?;
      name
    } else {
      new_class_file.set_name(name.clone());
      name
    };

    log_class_load(&name, &dynamic_nest_host.map_or_else(|| "__JVM_LookupDefineClass__".to_owned(), |host| class_to_dotclass(host.get_name())));
    vm!(self, class_loader).add_class_file(&name, new_class_file)?;

    if let Some(host) = dynamic_nest_host {
      vm!(self, class_loader).get(&name)?.nest_host.store(std::ptr::from_ref(host).cast_mut(), std::sync::atomic::Ordering::Release);
    }

    // Store classLoader as a Type on the class instance
    let class_loader_type = if class_loader_slot.is_null() {
      types::Slot::NULL
    } else {
      types::Slot::obj_ref(class_loader_slot.as_ref())
    };

    let new_class_obj = self.get_class_instance_mut(&name)?;
    new_class_obj.new_field("classLoader", class_loader_type)?;
    new_class_obj.put_field("protectionDomain", types::Slot::obj_ref(protection_domain.get()))?;
    // InstanceKlass::set_package: a hidden class is in the package of the lookup class,
    // with its loader, and so in its module.
    if lookup_ref != 0 {
      let module = vm!(self, heap).get_obj_view(lookup_ref)?.get_field("module")?;
      new_class_obj.put_field("module", module)?;
    }
    // Store class data so MethodHandles.classData() can retrieve it
    if !class_data.is_null() {
      new_class_obj.new_field("classData", types::Slot::obj_ref(class_data.as_ref()))?;
    }
    let new_class_ref = new_class_obj.get_ref();

    if initialize {
      // init_class runs the (hidden) class's <clinit> — GC-capable. A moving GC
      // there evacuates the Class mirror; the `new_class_ref` captured above would
      // then dangle (this native runs INSIDE the invokedynamic bootstrap, so the
      // stranded mirror flows into InvokerBytecodeGenerator.loadMethod → MemberName
      // → a null-klass ObjectView under GC stress). Re-fetch the mirror by NAME
      // after init — the class table is the mirror's canonical, GC-updated home.
      self.init_class(&name)?;
      let fresh = vm!(self, heap).get_class_ref(&name).unwrap_or(new_class_ref);
      let ret_value = types::Slot::obj_ref(fresh);
      return Ok(ret_value);
    }

    let ret_value = types::Slot::obj_ref(new_class_ref);
    Ok(ret_value)
  }

  /// The name that a class to be defined should have, if the caller has given it.
  fn expected_name(&self, name: ju4) -> Result<Option<String>> {
    if name == 0 { return Ok(None); }
    Ok(Some(vm!(self, heap).get_string(name)?.replace('.', "/")))
  }

  /// `defineClass2`: only for direct buffers.
  fn exec_native_define_class2(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let buffer = self.non_null_ref(args.params[2].as_ref())?;
    let (off, len) = (args.params[3].as_int() as usize, args.params[4].as_int() as usize);
    let address = vm!(self, heap).get_obj_view(buffer)?.get_field("address")?.as_long() as usize;
    let name = self.expected_name(args.params[1].as_ref())?;
    // SAFETY: the memory of the buffer, which the caller keeps.
    let bytes = unsafe { std::slice::from_raw_parts((address + off) as *const u8, len) };
    self.define_class(args.params[0], name.as_deref(), bytes, args.params[5].as_ref(), args.params[6].as_ref())
  }

  // HotSpot: ClassLoader.c Java_java_lang_ClassLoader_defineClass1
  // static native Class<?> defineClass1(ClassLoader loader, String name,
  //   byte[] b, int off, int len, ProtectionDomain pd, String source)
  pub(crate) fn exec_native_define_class1(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let bytes = self.non_null_ref(args.params[2].as_ref())?;
    let (off, len) = (args.params[3].as_int() as usize, args.params[4].as_int() as usize);
    let name = self.expected_name(args.params[1].as_ref())?;
    let bytes = vm!(self, heap).get_array_view(bytes)?.bytes()[off..off + len].to_vec();
    self.define_class(args.params[0], name.as_deref(), &bytes, args.params[5].as_ref(), args.params[6].as_ref())
  }

  /// ClassFileParser, for a class of `loader`.
  fn parse_class(&mut self, bytes: &[u8], name: Option<&str>, loader: ju4, is_hidden: bool) -> Result<ClassFile> {
    let loader = self.gc_root(loader);
    let needs_verify = loader.get() != 0;
    ClassFile::parse_checked(bytes, Origin { name, is_hidden, needs_verify, definer: &mut LoaderDefiner { thread: self, loader } })
  }

  /// jvm_define_class_common and SystemDictionary::resolve_class_from_stream. `name`: what the
  /// caller expects, if not null. `source`: a string for the log, or null.
  fn define_class(&mut self, loader: types::Slot, name: Option<&str>, bytes: &[u8], protection_domain: ju4, source: ju4) -> Result<types::Slot> {
    use crate::runtime::unified_logging::{is_enabled, Level, CLASS_LOAD};
    let source = match source {
      _ if !is_enabled(Level::Info, CLASS_LOAD) => String::new(),
      0 if !loader.is_null() => class_to_dotclass(vm!(self, heap).get_obj_view(loader.as_ref())?.get_classname()),
      0 => String::new(),
      source => vm!(self, heap).get_string(source)?,
    };
    let (protection_domain, loader) = (self.gc_root(protection_domain), self.gc_root(loader.as_ref()));
    let mut class_file = ClassBox::new(self.parse_class(bytes, name, loader.get(), false)?)?;
    let name_of_file = class_file.get_name().to_owned();
    let loader = self.link_to_loader(&mut class_file, types::Slot::obj_ref(loader.get()))?;
    let dictionary = class_file.constant_pool.dictionary;

    // SystemDictionary::check_constraints
    let _lock = vm!(self, class_loader).lock();
    let defined = match dictionary.and_then(|d| d.find(&name_of_file)) {
      Some(known) => Some(vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), &known)?),
      None => self.find_defined_class(loader.as_ref(), &name_of_file)?,
    };
    if let Some(mirror) = defined {
      let message = format!("loader {} attempted duplicate class definition for {}. ({})", self.loader_name_and_id(loader)?,
        class_to_dotclass(&name_of_file), self.place_of_mirror(mirror)?);
      return Err(self.alloc_exception_msg("java/lang/LinkageError", &message).into());
    }
    // The VM has one table by name. A pure presence check: `get` would load a class of the
    // boot loader that only has the same name.
    let is_namesake = vm!(self, class_loader).has_class(&name_of_file);
    let vm_name = if is_namesake { namesake(&name_of_file, &class_file) } else { name_of_file.clone() };
    if is_namesake { class_file.rename(vm_name.clone())?; }
    log_class_load(&vm_name, &source);
    vm!(self, class_loader).add_class_file(&vm_name, class_file)?;
    if is_namesake { vm!(self, class_loader).namesakes.entry(name_of_file.clone()).or_default().push(vm_name.clone()); }
    match dictionary {
      Some(dictionary) => { dictionary.add(&name_of_file, &vm_name); }
      None if is_namesake => { vm!(self, class_loader).boot.add(&name_of_file, &vm_name); }
      None => {}
    }

    let java_name = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &class_to_dotclass(&name_of_file))?;
    let mirror = self.get_class_instance_mut(&vm_name)?;
    mirror.put_field("name", types::Slot::obj_ref(java_name))?;
    mirror.put_field("classLoader", loader)?;
    mirror.put_field("protectionDomain", types::Slot::obj_ref(protection_domain.get()))?;
    if !loader.is_null() {
      let named = dictionary.map_or(0, |d| d.modules.of_class(&name_of_file).module());
      let module = if named != 0 { types::Slot::obj_ref(named) } else { vm!(self, heap).get_obj_view(loader.as_ref())?.get(&types::LOADER_UNNAMED_MODULE)? };
      mirror.put_field("module", module)?;
    }
    Ok(types::Slot::obj_ref(mirror.get_ref()))
  }

  /// The class resolves its names by the loader from now on, and has its supertypes. That runs
  /// Java code: the result is where the loader is afterwards.
  fn link_to_loader(&mut self, class_file: &mut ClassFile, loader: types::Slot) -> Result<types::Slot> {
    if loader.is_null() { return Ok(loader); }
    let dictionary = self.dictionary_of(loader.as_ref())?;
    class_file.constant_pool.dictionary = Some(dictionary);
    let loader = self.gc_root(loader.as_ref());
    self.resolve_supers(class_file, &loader, dictionary)?;
    Ok(types::Slot::obj_ref(loader.get()))
  }

  /// Dictionary::find_class: the loaded class of this name that `loader` has defined.
  fn find_defined_class(&self, loader: ju4, class: &str) -> Result<Option<ju4>> {
    let heap = vm!(self, heap);
    let others = vm!(self, class_loader).namesakes.get(class).map(|names| names.clone()).unwrap_or_default();
    for name in std::iter::once(class).chain(others.iter().map(String::as_str)) {
      if let Some(mirror) = heap.get_class_ref(name) {
        if heap.get_obj_view(mirror)?.get_field("classLoader")?.as_ref() == loader { return Ok(Some(mirror)); }
      }
    }
    Ok(None)
  }

  /// ClassLoaderData::loader_name_and_id
  pub(crate) fn loader_name_and_id(&self, loader: types::Slot) -> Result<String> {
    if loader.is_null() { return Ok("'bootstrap'".to_owned()); }
    vm!(self, heap).get_string(vm!(self, heap).get_obj_view(loader.as_ref())?.get(&types::LOADER_NAME_AND_ID)?.as_ref())
  }

  /// Klass::class_in_module_of_loader(false, true)
  fn place_of_mirror(&self, mirror: ju4) -> Result<String> {
    let heap = vm!(self, heap);
    let loader = heap.get_obj_view(mirror)?.get_field("classLoader")?.as_ref();
    // SAFETY: a mirror's class isn't unloaded while the mirror is reachable.
    self.class_in_module_of_loader(unsafe { &*heap.mirror_klass(mirror)? }, loader, "is", true)
  }

  /// SharedRuntime::generate_class_cast_message, of the mirrors of both classes.
  pub(crate) fn class_cast_message(&self, object: ju4, target: ju4) -> Result<String> {
    let heap = vm!(self, heap);
    let loaders = [heap.get_obj_view(object)?.get_field("classLoader")?.as_ref(), heap.get_obj_view(target)?.get_field("classLoader")?.as_ref()];
    // SAFETY: a mirror's class isn't unloaded while the mirror is reachable.
    let (from, to) = unsafe { (&*heap.mirror_klass(object)?, &*heap.mirror_klass(target)?) };
    Ok(format!("class {} cannot be cast to class {} ({})", from.external_name(), to.external_name(), self.places_of([from, to], loaders)?))
  }
}
