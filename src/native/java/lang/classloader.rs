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
use crate::class_loader::class_space::ClassBox;
use crate::class_loader::dictionary::namesake;
use color_eyre::eyre::{eyre, Result};
use log::warn;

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

  /// The class that `loader` has defined. For the built-in ones that is as with a CDS archive,
  /// from which JVM_FindLoadedClass loads a class that isn't loaded yet
  /// (SystemDictionaryShared::find_or_load_shared_class): the VM reads those classes itself.
  pub(crate) fn find_loaded_class(&mut self, loader: ju4, class: &str) -> Result<Option<ju4>> {
    if let Some(known) = self.dictionary_of(loader)?.find(class) {
      return vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), &known).map(Some);
    }
    if let Some(mirror) = self.find_defined_class(loader, class)? { return Ok(Some(mirror)); }
    if class.starts_with('[') || crate::runtime::types::is_primitive(class) || !self.is_built_in_loader(loader)?
      || vm!(self, class_loader).modulemanager.is_boot_class(class) { return Ok(None); }
    let Ok(known) = vm!(self, class_loader).load_built_in(class) else { return Ok(None) };
    vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), &known)?;
    self.find_defined_class(loader, class)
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
    let ret_value = if classname.starts_with('[') || crate::runtime::types::is_primitive(&classname)
      || !vm!(self, class_loader).modulemanager.is_boot_class(&classname) {
      types::Slot::NULL
    } else if let Ok(known) = vm!(self, class_loader).load_built_in(&classname) {
      types::Slot::obj_ref(vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), &known)?)
    } else {
      types::Slot::NULL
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
    warn!("java/lang/ClassLoader.defineClass0 not fully implemented");

    let class_data = args.params[9]; // may be null
    let flags = args.params[8].as_int();
    let initialize = args.params[7].as_int() != 0;

    warn!("java/lang/ClassLoader.defineClass0 not fully implemented");
    let _protection_domain = args.params[6].as_ref(); // may be null
    let len = args.params[5].as_int() as usize;
    let off = args.params[4].as_int() as usize;
    let _byte_array_ref = self.non_null_ref(args.params[3].as_ref())?;
    let name_ref = args.params[2].as_ref();
    let lookup_ref = args.params[1].as_ref(); // lookup (context) class, may be null

    // NESTMATE_CLASS bit (MethodHandleNatives.NESTMATE_CLASS = 0x1): a hidden/
    // lambda proxy class defined with this option becomes a nestmate of its
    // lookup class's nest (HotSpot JVM_LookupDefineClass sets dynamic_nest_host
    // = lookup_k->nest_host()). Capture the lookup class's nest-host NAME so the
    // new class reports the right nest and reflective private access between it
    // and its host works. Without it the proxy is its own nest → lambda invoke
    // fails an access check.
    const NESTMATE_CLASS: i32 = 0x1;
    let dynamic_nest_host: Option<String> = if (flags & NESTMATE_CLASS) != 0 && lookup_ref != 0 {
      vm!(self, heap).mirror_name(lookup_ref).ok()
        .and_then(|lookup_cn| vm!(self, class_loader).get(lookup_cn).ok().map(|c| c.nest_host_name()))
    } else {
      None
    };

    let name = dotclass_to_class(&vm!(self, heap).get_string(name_ref)?);

    let byte_array = vm!(self, heap).get_array_view(_byte_array_ref)?;
    let data = byte_array.bytes();

    let mut new_class_file = ClassBox::new(ClassFile::parse_from_bytes(&data[off..(off + len)])?)?;

    let (lookup, data) = (self.gc_root(lookup_ref), self.gc_root(class_data.as_ref()));
    let class_loader_slot = self.link_to_loader(&mut new_class_file, args.params[0])?;
    let (lookup_ref, class_data) = (lookup.get(), types::Slot::obj_ref(data.get()));

    // HIDDEN_CLASS (MethodHandleNatives / Lookup.ClassOption = 0x2): HotSpot
    // ALWAYS mangles a hidden class's name to a unique "<name>+<suffix>"
    // (external form "<name>/<suffix>", JEP 371) and re-points its this_class
    // CP entry to it. Mangling only on a name clash left the FIRST hidden class
    // under the bare name, so later same-named hidden classes' self-references
    // (this_class) resolved to that first class — JDK 25 StringConcatFactory
    // then ran another concat shape's helpers with mismatched arguments.
    const HIDDEN_CLASS: i32 = 0x2;
    let name = if (flags & HIDDEN_CLASS) != 0 {
      let name = new_class_file.unique_name(&name);
      new_class_file.set_hidden_name(name.clone())?;
      name
    } else {
      new_class_file.set_name(name.clone());
      name
    };

    vm!(self, class_loader).add_class_file(&name, new_class_file)?;

    // Record the dynamic nest host (NESTMATE hidden/lambda class) so nestmate
    // access checks resolve it to the lookup class's nest.
    if let Some(host) = dynamic_nest_host {
      if let Ok(cf) = vm!(self, class_loader).get_mut(&name) {
        cf.dynamic_nest_host = Some(host);
      }
    }

    // Store classLoader as a Type on the class instance
    let class_loader_type = if class_loader_slot.is_null() {
      types::Slot::NULL
    } else {
      types::Slot::obj_ref(class_loader_slot.as_ref())
    };

    let new_class_obj = self.get_class_instance_mut(&name)?;
    new_class_obj.new_field("classLoader", class_loader_type)?;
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

  /// `defineClass2`: only for direct buffers.
  fn exec_native_define_class2(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let buffer = self.non_null_ref(args.params[2].as_ref())?;
    let (off, len) = (args.params[3].as_int() as usize, args.params[4].as_int() as usize);
    let address = vm!(self, heap).get_obj_view(buffer)?.get_field("address")?.as_long() as usize;
    // SAFETY: the memory of the buffer, which the caller keeps.
    let class_file = ClassFile::parse_from_bytes(unsafe { std::slice::from_raw_parts((address + off) as *const u8, len) })?;
    self.define_class(args.params[0], args.params[1].as_ref(), class_file)
  }

  // HotSpot: ClassLoader.c Java_java_lang_ClassLoader_defineClass1
  // static native Class<?> defineClass1(ClassLoader loader, String name,
  //   byte[] b, int off, int len, ProtectionDomain pd, String source)
  pub(crate) fn exec_native_define_class1(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let bytes = self.non_null_ref(args.params[2].as_ref())?;
    let (off, len) = (args.params[3].as_int() as usize, args.params[4].as_int() as usize);
    let class_file = ClassFile::parse_from_bytes(&vm!(self, heap).get_array_view(bytes)?.bytes()[off..off + len])?;
    self.define_class(args.params[0], args.params[1].as_ref(), class_file)
  }

  /// jvm_define_class_common and SystemDictionary::resolve_class_from_stream. `name`: what the
  /// caller expects, if not null.
  fn define_class(&mut self, loader: types::Slot, name: ju4, class_file: ClassFile) -> Result<types::Slot> {
    let mut class_file = ClassBox::new(class_file)?;
    let name_of_file = class_file.get_name().to_owned();
    if name != 0 {
      let name = dotclass_to_class(&vm!(self, heap).get_string(name)?);
      if name != name_of_file {
        return Err(self.alloc_exception_msg("java/lang/NoClassDefFoundError", &format!("{name} (wrong name: {name_of_file})")).into());
      }
    }
    let loader = self.link_to_loader(&mut class_file, loader)?;
    let dictionary = class_file.constant_pool.dictionary;

    // SystemDictionary::check_constraints
    let _lock = vm!(self, class_loader).lock();
    let defined = match dictionary.and_then(|d| d.find(&name_of_file)) {
      Some(known) => Some(vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), &known)?),
      None => self.find_defined_class(loader.as_ref(), &name_of_file)?,
    };
    if let Some(mirror) = defined {
      let message = format!("loader {} attempted duplicate class definition for {}. ({})", self.loader_name_and_id(loader)?,
        class_to_dotclass(&name_of_file), self.class_in_module_of_loader(mirror, "is", true)?);
      return Err(self.alloc_exception_msg("java/lang/LinkageError", &message).into());
    }
    // The VM has one table by name. A pure presence check: `get` would load a class of the
    // boot loader that only has the same name.
    let is_namesake = vm!(self, class_loader).has_class(&name_of_file);
    let vm_name = if is_namesake { namesake(&name_of_file, &class_file) } else { name_of_file.clone() };
    if is_namesake { class_file.rename(vm_name.clone())?; }
    vm!(self, class_loader).add_class_file(&vm_name, class_file)?;
    if is_namesake { vm!(self, class_loader).namesakes.entry(name_of_file.clone()).or_default().push(vm_name.clone()); }
    match dictionary {
      Some(dictionary) => { dictionary.add(&name_of_file, &vm_name); }
      None if is_namesake => { vm!(self, class_loader).built_in.add(&name_of_file, &vm_name); }
      None => {}
    }

    let java_name = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &class_to_dotclass(&name_of_file))?;
    let mirror = self.get_class_instance_mut(&vm_name)?;
    mirror.put_field("name", types::Slot::obj_ref(java_name))?;
    mirror.put_field("classLoader", loader)?;
    if !loader.is_null() {
      // Of its package, if the loader has a named module with that.
      let named = vm!(self, class_loader).modulemanager.get_module_by_class(&name_of_file).map_or(0, |m| m.get_obj_ref());
      let of_loader = named != 0 && vm!(self, heap).get_obj_view(named)?.get_field("loader")? == loader;
      let module = if of_loader { types::Slot::obj_ref(named) } else { vm!(self, heap).get_obj_view(loader.as_ref())?.get_field("unnamedModule")? };
      mirror.put_field("module", module)?;
    }
    Ok(types::Slot::obj_ref(mirror.get_ref()))
  }

  /// The class resolves its names by the loader from now on, and has its supertypes. That runs
  /// Java code: the result is where the loader is afterwards.
  fn link_to_loader(&mut self, class_file: &mut ClassFile, loader: types::Slot) -> Result<types::Slot> {
    if loader.is_null() || self.is_built_in_loader(loader.as_ref())? { return Ok(loader); }
    let dictionary = self.dictionary_of(loader.as_ref())?;
    class_file.constant_pool.dictionary = Some(dictionary);
    let loader = self.gc_root(loader.as_ref());
    self.resolve_supers(class_file, &loader, dictionary)?;
    Ok(types::Slot::obj_ref(loader.get()))
  }

  /// Whether the VM reads the classes of this loader itself.
  fn is_built_in_loader(&mut self, loader: ju4) -> Result<bool> {
    let kind = vm!(self, heap).get_obj_view(loader)?.get_classname().to_owned();
    crate::runtime::types::check_type(vm_mut!(self, class_loader), "jdk/internal/loader/BuiltinClassLoader", &kind)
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
  fn loader_name_and_id(&self, loader: types::Slot) -> Result<String> {
    if loader.is_null() { return Ok("'bootstrap'".to_owned()); }
    vm!(self, heap).get_string(vm!(self, heap).get_obj_view(loader.as_ref())?.get_field("nameAndId")?.as_ref())
  }

  /// Klass::class_in_module_of_loader. `verb`: "is", or "are" after the name of another class.
  fn class_in_module_of_loader(&self, mirror: ju4, verb: &str, with_parent: bool) -> Result<String> {
    let heap = vm!(self, heap);
    let class = heap.get_obj_view(mirror)?;
    let (module, loader) = (heap.get_obj_view(class.get_field("module")?.as_ref())?, class.get_field("classLoader")?);
    let module = match module.get_field("name")?.as_ref() { 0 => "unnamed module".to_owned(), name => format!("module {}", heap.get_string(name)?) };
    let parent = if loader.is_null() || !with_parent { String::new() } else {
      format!(", parent loader {}", self.loader_name_and_id(heap.get_obj_view(loader.as_ref())?.get_field("parent")?)?)
    };
    Ok(format!("{} {verb} in {module} of loader {}{parent}", heap.get_string(class.get_field("name")?.as_ref())?, self.loader_name_and_id(loader)?))
  }

  /// SharedRuntime::generate_class_cast_message, of the mirrors of both classes.
  pub(crate) fn class_cast_message(&self, object: ju4, target: ju4) -> Result<String> {
    let heap = vm!(self, heap);
    let (from, to) = (heap.get_obj_view(object)?, heap.get_obj_view(target)?);
    let (name, target_name) = (heap.get_string(from.get_field("name")?.as_ref())?, heap.get_string(to.get_field("name")?.as_ref())?);
    let places = if from.get_field("module")? == to.get_field("module")? {
      format!("{name} and {}", self.class_in_module_of_loader(target, "are", false)?)
    } else {
      format!("{}; {}", self.class_in_module_of_loader(object, "is", false)?, self.class_in_module_of_loader(target, "is", false)?)
    };
    Ok(format!("class {name} cannot be cast to class {target_name} ({places})"))
  }
}
